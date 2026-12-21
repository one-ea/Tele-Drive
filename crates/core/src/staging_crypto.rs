//! Mutable page-encrypted storage for writable staging files.
//!
//! Writable staging files need random access, truncation and extension, so the
//! immutable chunked file format used for uploads cannot be rewritten as a
//! whole on every write. Instead each staging file has a small authenticated
//! header and fixed-size pages encrypted independently with XChaCha20-Poly1305.
//! Page indexes are bound into both the nonce and associated data, and the
//! header carries a random nonce prefix so pages cannot be swapped between
//! files.

use super::*;
use chacha20poly1305::{
    KeyInit, XChaCha20Poly1305, XNonce,
    aead::{Aead, Payload},
};
use std::io::{Read, Seek, SeekFrom, Write};

const MAGIC: &[u8; 8] = b"TDTSTG01";
const VERSION: u8 = 1;
const HEADER_LEN: usize = 32;
const PAGE_SIZE: usize = 64 * 1024;
const TAG_LEN: usize = 16;
const PAGE_CIPHER_LEN: usize = PAGE_SIZE + TAG_LEN;
const NONCE_PREFIX_LEN: usize = 16;
const XNONCE_LEN: usize = 24;

fn cipher(key: &[u8; 32]) -> Result<XChaCha20Poly1305> {
    XChaCha20Poly1305::new_from_slice(key)
        .map_err(|_| Error::Integrity("staging cipher initialization failed".into()))
}

fn page_nonce(prefix: &[u8; NONCE_PREFIX_LEN], index: u64) -> [u8; XNONCE_LEN] {
    let mut nonce = [0_u8; XNONCE_LEN];
    nonce[..NONCE_PREFIX_LEN].copy_from_slice(prefix);
    nonce[NONCE_PREFIX_LEN..].copy_from_slice(&index.to_be_bytes());
    nonce
}

fn page_aad(header: &[u8; HEADER_LEN], index: u64) -> [u8; HEADER_LEN + 8] {
    let mut aad = [0_u8; HEADER_LEN + 8];
    aad[..HEADER_LEN].copy_from_slice(header);
    aad[HEADER_LEN..].copy_from_slice(&index.to_be_bytes());
    aad
}

fn build_header(prefix: &[u8; NONCE_PREFIX_LEN]) -> [u8; HEADER_LEN] {
    let mut header = [0_u8; HEADER_LEN];
    header[..8].copy_from_slice(MAGIC);
    header[8] = VERSION;
    header[12..16].copy_from_slice(&(PAGE_SIZE as u32).to_le_bytes());
    header[16..32].copy_from_slice(prefix);
    header
}

fn parse_header(bytes: &[u8]) -> Result<[u8; HEADER_LEN]> {
    if bytes.len() != HEADER_LEN || &bytes[..8] != MAGIC || bytes[8] != VERSION {
        return Err(Error::Integrity("invalid encrypted staging header".into()));
    }
    let page_size = u32::from_le_bytes([bytes[12], bytes[13], bytes[14], bytes[15]]);
    if page_size as usize != PAGE_SIZE {
        return Err(Error::Integrity(
            "invalid encrypted staging page size".into(),
        ));
    }
    let mut header = [0_u8; HEADER_LEN];
    header.copy_from_slice(bytes);
    Ok(header)
}

fn read_header(file: &mut File) -> Result<([u8; HEADER_LEN], [u8; NONCE_PREFIX_LEN])> {
    let mut bytes = [0_u8; HEADER_LEN];
    file.read_exact(&mut bytes)?;
    let header = parse_header(&bytes)?;
    let mut prefix = [0_u8; NONCE_PREFIX_LEN];
    prefix.copy_from_slice(&header[16..32]);
    Ok((header, prefix))
}

fn pages_for_size(size: u64) -> u64 {
    if size == 0 {
        0
    } else {
        size.div_ceil(PAGE_SIZE as u64)
    }
}

fn expected_file_len(size: u64) -> Result<u64> {
    pages_for_size(size)
        .checked_mul(PAGE_CIPHER_LEN as u64)
        .and_then(|value| value.checked_add(HEADER_LEN as u64))
        .ok_or_else(|| Error::Integrity("encrypted staging size overflow".into()))
}

fn validate_file_len(file: &mut File, logical_size: u64) -> Result<()> {
    let actual = file.metadata()?.len();
    let expected = expected_file_len(logical_size)?;
    if actual != expected {
        return Err(Error::Integrity(
            "encrypted staging file length mismatch".into(),
        ));
    }
    Ok(())
}

fn seal_page(
    key: &[u8; 32],
    header: &[u8; HEADER_LEN],
    prefix: &[u8; NONCE_PREFIX_LEN],
    index: u64,
    plaintext: &[u8],
) -> Result<Vec<u8>> {
    if plaintext.len() != PAGE_SIZE {
        return Err(Error::Integrity(
            "encrypted staging page length mismatch".into(),
        ));
    }
    let nonce = page_nonce(prefix, index);
    let aad = page_aad(header, index);
    cipher(key)?
        .encrypt(
            XNonce::from_slice(&nonce),
            Payload {
                msg: plaintext,
                aad: &aad,
            },
        )
        .map_err(|_| Error::Integrity("encrypted staging page creation failed".into()))
}

fn open_page(
    key: &[u8; 32],
    header: &[u8; HEADER_LEN],
    prefix: &[u8; NONCE_PREFIX_LEN],
    index: u64,
    ciphertext: &[u8],
) -> Result<Vec<u8>> {
    if ciphertext.len() != PAGE_CIPHER_LEN {
        return Err(Error::Integrity(
            "encrypted staging page length mismatch".into(),
        ));
    }
    let nonce = page_nonce(prefix, index);
    let aad = page_aad(header, index);
    let plaintext = cipher(key)?
        .decrypt(
            XNonce::from_slice(&nonce),
            Payload {
                msg: ciphertext,
                aad: &aad,
            },
        )
        .map_err(|_| Error::Integrity("encrypted staging page authentication failed".into()))?;
    if plaintext.len() != PAGE_SIZE {
        return Err(Error::Integrity(
            "encrypted staging page length mismatch".into(),
        ));
    }
    Ok(plaintext)
}

fn read_page(file: &mut File, index: u64) -> Result<Vec<u8>> {
    let offset = HEADER_LEN as u64 + index * PAGE_CIPHER_LEN as u64;
    file.seek(SeekFrom::Start(offset))?;
    let mut bytes = vec![0_u8; PAGE_CIPHER_LEN];
    file.read_exact(&mut bytes)?;
    Ok(bytes)
}

fn write_page(file: &mut File, index: u64, ciphertext: &[u8]) -> Result<()> {
    let offset = HEADER_LEN as u64 + index * PAGE_CIPHER_LEN as u64;
    file.seek(SeekFrom::Start(offset))?;
    file.write_all(ciphertext)?;
    Ok(())
}

pub(super) fn is_encrypted(path: &Path) -> Result<bool> {
    let mut file = File::open(path)?;
    let mut magic = [0_u8; 8];
    let count = file.read(&mut magic)?;
    Ok(count == 8 && &magic == MAGIC)
}

pub(super) fn create_empty(path: &Path, key: &[u8; 32]) -> Result<()> {
    let mut prefix = [0_u8; NONCE_PREFIX_LEN];
    getrandom::getrandom(&mut prefix)
        .map_err(|_| Error::Integrity("secure random source unavailable".into()))?;
    let header = build_header(&prefix);
    let _ = key;
    let mut file = OpenOptions::new().write(true).create_new(true).open(path)?;
    file.write_all(&header)?;
    file.sync_all()?;
    Ok(())
}

/// Encrypt an existing plaintext staging file in place with a fresh header.
pub(super) fn encrypt_plaintext(key: &[u8; 32], path: &Path, logical_size: u64) -> Result<()> {
    let mut input = File::open(path)?;
    if input.metadata()?.len() != logical_size {
        return Err(Error::Integrity(
            "plaintext staging file length mismatch".into(),
        ));
    }
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let mut prefix = [0_u8; NONCE_PREFIX_LEN];
    getrandom::getrandom(&mut prefix)
        .map_err(|_| Error::Integrity("secure random source unavailable".into()))?;
    let header = build_header(&prefix);
    let mut temporary = tempfile::NamedTempFile::new_in(parent)?;
    temporary.write_all(&header)?;
    for index in 0..pages_for_size(logical_size) {
        let mut page = vec![0_u8; PAGE_SIZE];
        let remaining = logical_size - index * PAGE_SIZE as u64;
        let take = remaining.min(PAGE_SIZE as u64) as usize;
        input.read_exact(&mut page[..take])?;
        let sealed = seal_page(key, &header, &prefix, index, &page)?;
        temporary.write_all(&sealed)?;
    }
    let mut extra = [0_u8; 1];
    if input.read(&mut extra)? != 0 {
        return Err(Error::Integrity(
            "plaintext staging file grew during encryption".into(),
        ));
    }
    drop(input);
    temporary.as_file().sync_all()?;
    temporary
        .persist(path)
        .map_err(|error| Error::Io(error.error))?;
    Ok(())
}

pub(super) fn read_range(
    key: &[u8; 32],
    path: &Path,
    logical_size: u64,
    offset: u64,
    length: usize,
) -> Result<Vec<u8>> {
    if length == 0 || offset >= logical_size {
        return Ok(Vec::new());
    }
    let end = offset
        .checked_add(length as u64)
        .ok_or_else(|| Error::Integrity("encrypted staging range overflow".into()))?
        .min(logical_size);
    let mut file = File::open(path)?;
    let (header, prefix) = read_header(&mut file)?;
    validate_file_len(&mut file, logical_size)?;
    let first_page = offset / PAGE_SIZE as u64;
    let last_page = (end - 1) / PAGE_SIZE as u64;
    let mut result = Vec::with_capacity((end - offset) as usize);
    for index in first_page..=last_page {
        let ciphertext = read_page(&mut file, index)?;
        let plaintext = open_page(key, &header, &prefix, index, &ciphertext)?;
        let page_start = index * PAGE_SIZE as u64;
        let take_start = offset.max(page_start) - page_start;
        let take_end = end.min(page_start + PAGE_SIZE as u64) - page_start;
        result.extend_from_slice(&plaintext[take_start as usize..take_end as usize]);
    }
    Ok(result)
}

pub(super) fn write_range(
    key: &[u8; 32],
    path: &Path,
    current_size: u64,
    offset: u64,
    data: &[u8],
) -> Result<u64> {
    if data.is_empty() {
        return Ok(current_size);
    }
    let end = offset
        .checked_add(data.len() as u64)
        .ok_or_else(|| Error::Invalid("staging write offset overflow".into()))?;
    let new_size = current_size.max(end);
    let existing_pages = pages_for_size(current_size);
    let first_page = offset / PAGE_SIZE as u64;
    let last_page = (end - 1) / PAGE_SIZE as u64;
    let mut file = OpenOptions::new().read(true).write(true).open(path)?;
    let (header, prefix) = read_header(&mut file)?;
    validate_file_len(&mut file, current_size)?;
    // Create any zero pages between the old end and the first written page.
    for index in existing_pages..first_page {
        let page = vec![0_u8; PAGE_SIZE];
        let sealed = seal_page(key, &header, &prefix, index, &page)?;
        write_page(&mut file, index, &sealed)?;
    }
    for index in first_page..=last_page {
        let mut plaintext = if index < existing_pages {
            let ciphertext = read_page(&mut file, index)?;
            open_page(key, &header, &prefix, index, &ciphertext)?
        } else {
            vec![0_u8; PAGE_SIZE]
        };
        let page_start = index * PAGE_SIZE as u64;
        let write_start = offset.max(page_start) - page_start;
        let write_end = end.min(page_start + PAGE_SIZE as u64) - page_start;
        let source_start = (page_start + write_start - offset) as usize;
        let source_end = source_start + (write_end - write_start) as usize;
        plaintext[write_start as usize..write_end as usize]
            .copy_from_slice(&data[source_start..source_end]);
        let sealed = seal_page(key, &header, &prefix, index, &plaintext)?;
        write_page(&mut file, index, &sealed)?;
    }
    let expected = expected_file_len(new_size)?;
    if file.metadata()?.len() != expected {
        file.set_len(expected)?;
    }
    file.sync_all()?;
    Ok(new_size)
}

pub(super) fn truncate(
    key: &[u8; 32],
    path: &Path,
    current_size: u64,
    new_size: u64,
) -> Result<()> {
    if new_size == current_size {
        return Ok(());
    }
    let mut file = OpenOptions::new().read(true).write(true).open(path)?;
    let (header, prefix) = read_header(&mut file)?;
    validate_file_len(&mut file, current_size)?;
    let old_pages = pages_for_size(current_size);
    let new_pages = pages_for_size(new_size);
    if new_size == 0 {
        file.set_len(HEADER_LEN as u64)?;
        file.sync_all()?;
        return Ok(());
    }
    if new_size > current_size {
        for index in old_pages..new_pages {
            let page = vec![0_u8; PAGE_SIZE];
            let sealed = seal_page(key, &header, &prefix, index, &page)?;
            write_page(&mut file, index, &sealed)?;
        }
        file.set_len(expected_file_len(new_size)?)?;
        file.sync_all()?;
        return Ok(());
    }
    if new_pages < old_pages {
        file.set_len(expected_file_len(new_size)?)?;
    }
    let remainder = (new_size % PAGE_SIZE as u64) as usize;
    if remainder != 0 {
        let last_index = new_pages - 1;
        let ciphertext = read_page(&mut file, last_index)?;
        let mut plaintext = open_page(key, &header, &prefix, last_index, &ciphertext)?;
        plaintext[remainder..].fill(0);
        let sealed = seal_page(key, &header, &prefix, last_index, &plaintext)?;
        write_page(&mut file, last_index, &sealed)?;
    }
    file.sync_all()?;
    Ok(())
}

/// Stream plaintext up to `logical_size` through `consume`, returning the
/// logical size and SHA-256 of the consumed plaintext.
pub(super) fn read_plaintext<F>(
    key: &[u8; 32],
    path: &Path,
    logical_size: u64,
    mut consume: F,
) -> Result<(u64, String)>
where
    F: FnMut(&[u8]) -> Result<()>,
{
    let mut file = File::open(path)?;
    let (header, prefix) = read_header(&mut file)?;
    validate_file_len(&mut file, logical_size)?;
    let mut hasher = Sha256::new();
    let mut remaining = logical_size;
    for index in 0..pages_for_size(logical_size) {
        let ciphertext = read_page(&mut file, index)?;
        let plaintext = open_page(key, &header, &prefix, index, &ciphertext)?;
        let take = remaining.min(PAGE_SIZE as u64) as usize;
        consume(&plaintext[..take])?;
        hasher.update(&plaintext[..take]);
        remaining -= take as u64;
    }
    if remaining != 0 {
        return Err(Error::Integrity(
            "encrypted staging plaintext length mismatch".into(),
        ));
    }
    Ok((logical_size, hex(&hasher.finalize())))
}
