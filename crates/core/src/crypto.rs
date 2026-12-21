//! Chunked authenticated encryption and vault key material for M4.
//!
//! Files use a fixed authenticated header and independently authenticated
//! chunks encrypted with XChaCha20-Poly1305. The header binds chunk size,
//! original size, chunk count and a random nonce prefix; each chunk nonce is
//! the prefix followed by the chunk index and the chunk index is included in
//! the associated data, so ciphertext modification, chunk reordering and
//! manifest length changes fail authentication. Range reads seek directly to
//! covering chunks and verify only those chunks plus the header.
//!
//! Vault material encrypts a random 256-bit master key with an Argon2id key
//! derived from a passphrase. Exporting the vault JSON moves unlock capability
//! to another device without exposing the passphrase; changing the passphrase
//! rewraps the same master key so existing encrypted files remain readable.

use super::*;
use argon2::{Algorithm, Argon2, Params, Version};
use chacha20poly1305::{
    KeyInit, XChaCha20Poly1305, XNonce,
    aead::{Aead, Payload},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    io::{Read, Seek, SeekFrom, Write},
    path::Path,
};

const VAULT_FORMAT: &str = "tele-drive-vault";
const VAULT_VERSION: u32 = 1;
const VAULT_AAD: &[u8] = b"tele-drive-vault-v1";
const FILE_MAGIC: &[u8; 6] = b"TDENC1";
const FILE_VERSION: u8 = 1;
const HEADER_LEN: usize = 43;
const TAG_LEN: usize = 16;
const SALT_LEN: usize = 16;
const NONCE_PREFIX_LEN: usize = 16;
const XNONCE_LEN: usize = 24;

/// Encrypted vault key material for cross-device unlock and recovery export.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct VaultKeyMaterial {
    /// Stable format marker.
    pub format: String,
    /// Format version.
    pub version: u32,
    /// Argon2 salt, hexadecimal.
    pub salt: String,
    /// XChaCha20-Poly1305 nonce for the wrapped master key, hexadecimal.
    pub nonce: String,
    /// Wrapped 256-bit master key and authentication tag, hexadecimal.
    pub ciphertext: String,
}

/// Result of encrypting one file.
#[derive(Debug, Clone, Serialize)]
pub struct EncryptionReport {
    /// Original plaintext byte length.
    pub original_size: u64,
    /// Plaintext chunk size in bytes.
    pub chunk_size: u32,
    /// Number of authenticated chunks.
    pub chunk_count: u64,
    /// Complete encrypted file length.
    pub ciphertext_size: u64,
}

/// Summary of one resumable directory-wide key rotation.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReencryptTreeReport {
    /// Total encrypted input files discovered.
    pub files: u64,
    /// Files newly re-encrypted during this invocation.
    pub reencrypted: u64,
    /// Files verified and skipped from a previous invocation.
    pub resumed: u64,
    /// Total plaintext bytes processed.
    pub plaintext_bytes: u64,
    /// Paths relative to the source directory.
    pub paths: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ReencryptTreeManifest {
    format: String,
    version: u32,
    files: BTreeMap<String, ReencryptTreeEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ReencryptTreeEntry {
    source_sha256: String,
    destination_sha256: String,
    plaintext_size: u64,
    plaintext_sha256: String,
}

fn verify_reencrypted_pair(
    old_key: &[u8; 32],
    new_key: &[u8; 32],
    source: &Path,
    destination: &Path,
) -> Result<(u64, String)> {
    let temporary = tempfile::tempdir()?;
    let old_plain = temporary.path().join("old-plaintext");
    let new_plain = temporary.path().join("new-plaintext");
    decrypt_file(old_key, source, &old_plain)?;
    decrypt_file(new_key, destination, &new_plain)?;
    let (old_size, old_sha256) = hash_path(&old_plain)?;
    let (new_size, new_sha256) = hash_path(&new_plain)?;
    if old_size != new_size || !old_sha256.eq_ignore_ascii_case(&new_sha256) {
        return Err(Error::Integrity(
            "key-rotation plaintext verification failed".into(),
        ));
    }
    Ok((new_size, new_sha256))
}

fn hash_path(path: &Path) -> Result<(u64, String)> {
    let mut file = File::open(path)?;
    hash_reader(&mut file)
}

fn walk_encrypted_files(
    root: &Path,
    directory: &Path,
    files: &mut Vec<(String, std::path::PathBuf)>,
) -> Result<()> {
    let mut entries = fs::read_dir(directory)?.collect::<std::result::Result<Vec<_>, _>>()?;
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let metadata = entry.file_type()?;
        if metadata.is_symlink() {
            return Err(Error::Invalid(
                "symlinks are not allowed in key-rotation input".into(),
            ));
        }
        let path = entry.path();
        if metadata.is_dir() {
            walk_encrypted_files(root, &path, files)?;
        } else if metadata.is_file()
            && path
                .extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("enc"))
        {
            let relative = path
                .strip_prefix(root)
                .map_err(|_| Error::Invalid("invalid rotation source path".into()))?
                .to_string_lossy()
                .replace('\\', "/");
            files.push((relative, path));
        }
    }
    Ok(())
}

/// Re-encrypt every `.enc` file into a separate directory, with a durable
/// per-file manifest that permits safe restart after interruption.
pub fn reencrypt_tree(
    old_key: &[u8; 32],
    new_key: &[u8; 32],
    source_root: &Path,
    destination_root: &Path,
) -> Result<ReencryptTreeReport> {
    if !source_root.is_dir() || destination_root.exists() && !destination_root.is_dir() {
        return Err(Error::Invalid(
            "key-rotation source or destination is invalid".into(),
        ));
    }
    let source = source_root.canonicalize()?;
    if destination_root.exists() {
        let destination = destination_root.canonicalize()?;
        if destination.starts_with(&source) || source.starts_with(&destination) {
            return Err(Error::Invalid(
                "key-rotation directories must be separate".into(),
            ));
        }
    }
    fs::create_dir_all(destination_root)?;
    let mut files = Vec::new();
    walk_encrypted_files(&source, &source, &mut files)?;
    let manifest_path = destination_root.join(".tele-drive-rekey.json");
    let mut manifest = if manifest_path.exists() {
        let parsed: ReencryptTreeManifest = serde_json::from_slice(&fs::read(&manifest_path)?)
            .map_err(|_| Error::Integrity("invalid key-rotation manifest".into()))?;
        if parsed.format != "tele-drive-rekey" || parsed.version != 1 {
            return Err(Error::Integrity("unsupported key-rotation manifest".into()));
        }
        parsed
    } else {
        ReencryptTreeManifest {
            format: "tele-drive-rekey".into(),
            version: 1,
            files: BTreeMap::new(),
        }
    };
    let mut reencrypted = 0;
    let mut resumed = 0;
    let mut plaintext_bytes = 0_u64;
    let mut paths = Vec::new();
    for (relative, source_path) in &files {
        let (_source_size, source_sha256) = hash_path(source_path)?;
        let destination_path = destination_root.join(relative);
        let entry = manifest.files.get(relative);
        if destination_path.exists() {
            let (_actual_size, actual_sha256) = hash_path(&destination_path)?;
            let (plain_size, plain_sha256) =
                verify_reencrypted_pair(old_key, new_key, source_path, &destination_path)?;
            match entry {
                Some(entry)
                    if source_sha256.eq_ignore_ascii_case(&entry.source_sha256)
                        && actual_sha256.eq_ignore_ascii_case(&entry.destination_sha256)
                        && plain_size == entry.plaintext_size
                        && plain_sha256.eq_ignore_ascii_case(&entry.plaintext_sha256) => {}
                Some(_) => {
                    return Err(Error::Integrity(format!(
                        "key-rotation checkpoint mismatch for {relative}"
                    )));
                }
                None => {
                    manifest.files.insert(
                        relative.clone(),
                        ReencryptTreeEntry {
                            source_sha256: source_sha256.clone(),
                            destination_sha256: actual_sha256,
                            plaintext_size: plain_size,
                            plaintext_sha256: plain_sha256,
                        },
                    );
                    persist_reencrypt_manifest(destination_root, &manifest_path, &manifest)?;
                }
            }
            plaintext_bytes = plaintext_bytes.saturating_add(plain_size);
            resumed += 1;
            paths.push(relative.clone());
            continue;
        }
        if entry.is_some() {
            return Err(Error::Integrity(format!(
                "key-rotation checkpoint output is missing for {relative}"
            )));
        }
        if let Some(parent) = destination_path.parent() {
            fs::create_dir_all(parent)?;
        }
        let report = reencrypt_file(old_key, new_key, source_path, &destination_path)?;
        let (destination_size, destination_sha256) = hash_path(&destination_path)?;
        if destination_size != report.ciphertext_size {
            return Err(Error::Integrity(format!(
                "key-rotation output size mismatch for {relative}"
            )));
        }
        let (plaintext_size, plaintext_sha256) =
            verify_reencrypted_pair(old_key, new_key, source_path, &destination_path)?;
        if plaintext_size != report.original_size {
            return Err(Error::Integrity(format!(
                "key-rotation plaintext size mismatch for {relative}"
            )));
        }
        manifest.files.insert(
            relative.clone(),
            ReencryptTreeEntry {
                source_sha256,
                destination_sha256,
                plaintext_size,
                plaintext_sha256,
            },
        );
        persist_reencrypt_manifest(destination_root, &manifest_path, &manifest)?;
        plaintext_bytes = plaintext_bytes.saturating_add(report.original_size);
        reencrypted += 1;
        paths.push(relative.clone());
    }
    Ok(ReencryptTreeReport {
        files: files.len() as u64,
        reencrypted,
        resumed,
        plaintext_bytes,
        paths,
    })
}

fn persist_reencrypt_manifest(
    destination_root: &Path,
    manifest_path: &Path,
    manifest: &ReencryptTreeManifest,
) -> Result<()> {
    let bytes = serde_json::to_vec_pretty(manifest)
        .map_err(|_| Error::Integrity("unable to serialize key-rotation manifest".into()))?;
    let mut temporary = tempfile::NamedTempFile::new_in(destination_root)?;
    temporary.write_all(&bytes)?;
    temporary.as_file().sync_all()?;
    temporary
        .persist(manifest_path)
        .map_err(|error| Error::Io(error.error))?;
    Ok(())
}

fn hex_encode(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut result = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        result.push(DIGITS[(byte >> 4) as usize] as char);
        result.push(DIGITS[(byte & 15) as usize] as char);
    }
    result
}

fn hex_decode(value: &str) -> Result<Vec<u8>> {
    if !value.len().is_multiple_of(2) || !value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(Error::Integrity("invalid hexadecimal field".into()));
    }
    let bytes = value.as_bytes();
    let mut result = Vec::with_capacity(bytes.len() / 2);
    let mut index = 0;
    while index < bytes.len() {
        let high = (bytes[index] as char)
            .to_digit(16)
            .ok_or_else(|| Error::Integrity("invalid hexadecimal field".into()))?;
        let low = (bytes[index + 1] as char)
            .to_digit(16)
            .ok_or_else(|| Error::Integrity("invalid hexadecimal field".into()))?;
        result.push(((high << 4) | low) as u8);
        index += 2;
    }
    Ok(result)
}

fn fill_random(bytes: &mut [u8]) -> Result<()> {
    getrandom::getrandom(bytes)
        .map_err(|_| Error::Integrity("secure random source unavailable".into()))
}

fn derive_key(passphrase: &str, salt: &[u8]) -> Result<[u8; 32]> {
    if passphrase.is_empty() {
        return Err(Error::Invalid("vault passphrase is empty".into()));
    }
    let params = Params::new(19_456, 2, 1, Some(32))
        .map_err(|_| Error::Invalid("invalid vault KDF parameters".into()))?;
    let argon2 = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
    let mut key = [0_u8; 32];
    argon2
        .hash_password_into(passphrase.as_bytes(), salt, &mut key)
        .map_err(|_| Error::Integrity("vault key derivation failed".into()))?;
    Ok(key)
}

fn cipher(key: &[u8; 32]) -> Result<XChaCha20Poly1305> {
    XChaCha20Poly1305::new_from_slice(key)
        .map_err(|_| Error::Invalid("invalid encryption key length".into()))
}

impl VaultKeyMaterial {
    fn wrap_master(master: &[u8; 32], passphrase: &str) -> Result<Self> {
        let mut salt = [0_u8; SALT_LEN];
        fill_random(&mut salt)?;
        let mut nonce = [0_u8; XNONCE_LEN];
        fill_random(&mut nonce)?;
        let key = derive_key(passphrase, &salt)?;
        let ciphertext = cipher(&key)?
            .encrypt(
                XNonce::from_slice(&nonce),
                Payload {
                    msg: master,
                    aad: VAULT_AAD,
                },
            )
            .map_err(|_| Error::Integrity("vault key wrapping failed".into()))?;
        Ok(Self {
            format: VAULT_FORMAT.into(),
            version: VAULT_VERSION,
            salt: hex_encode(&salt),
            nonce: hex_encode(&nonce),
            ciphertext: hex_encode(&ciphertext),
        })
    }

    /// Create new vault material with a random master key.
    pub fn create(passphrase: &str) -> Result<Self> {
        let mut master = [0_u8; 32];
        fill_random(&mut master)?;
        Self::wrap_master(&master, passphrase)
    }

    /// Validate structural fields and return decoded binary values.
    fn validate(&self) -> Result<([u8; SALT_LEN], Vec<u8>, [u8; XNONCE_LEN])> {
        if self.format != VAULT_FORMAT || self.version != VAULT_VERSION {
            return Err(Error::Invalid("unsupported vault material".into()));
        }
        let salt = hex_decode(&self.salt)?;
        let nonce = hex_decode(&self.nonce)?;
        let ciphertext = hex_decode(&self.ciphertext)?;
        if salt.len() != SALT_LEN || nonce.len() != XNONCE_LEN || ciphertext.len() != 32 + TAG_LEN {
            return Err(Error::Integrity("invalid vault material length".into()));
        }
        let mut salt_array = [0_u8; SALT_LEN];
        salt_array.copy_from_slice(&salt);
        let mut nonce_array = [0_u8; XNONCE_LEN];
        nonce_array.copy_from_slice(&nonce);
        Ok((salt_array, ciphertext, nonce_array))
    }

    /// Unlock the master key using the passphrase.
    pub fn unlock(&self, passphrase: &str) -> Result<[u8; 32]> {
        let (salt, ciphertext, nonce) = self.validate()?;
        let key = derive_key(passphrase, &salt)?;
        let plaintext = cipher(&key)?
            .decrypt(
                XNonce::from_slice(&nonce),
                Payload {
                    msg: &ciphertext,
                    aad: VAULT_AAD,
                },
            )
            .map_err(|_| {
                Error::Integrity("vault passphrase is incorrect or material is corrupt".into())
            })?;
        if plaintext.len() != 32 {
            return Err(Error::Integrity("invalid master key length".into()));
        }
        let mut master = [0_u8; 32];
        master.copy_from_slice(&plaintext);
        Ok(master)
    }

    /// Rewrap the same master key with a new passphrase and fresh salt/nonce.
    pub fn change_passphrase(&self, old_passphrase: &str, new_passphrase: &str) -> Result<Self> {
        let master = self.unlock(old_passphrase)?;
        Self::wrap_master(&master, new_passphrase)
    }

    /// Serialize the recovery/key material as JSON.
    pub fn to_json(&self) -> Result<String> {
        serde_json::to_string_pretty(self)
            .map_err(|_| Error::Integrity("unable to serialize vault material".into()))
    }

    /// Parse and validate exported recovery/key material.
    pub fn from_json(json: &str) -> Result<Self> {
        let material: Self = serde_json::from_str(json)
            .map_err(|_| Error::Invalid("invalid vault material JSON".into()))?;
        material.validate()?;
        Ok(material)
    }
}

struct FileHeader {
    header: Vec<u8>,
    chunk_size: u32,
    nonce_prefix: [u8; NONCE_PREFIX_LEN],
    original_size: u64,
    chunk_count: u64,
}

fn chunk_plain_len(
    original_size: u64,
    chunk_size: u32,
    chunk_count: u64,
    index: u64,
) -> Result<usize> {
    if chunk_count == 0 || index >= chunk_count {
        return Err(Error::Integrity(
            "encrypted chunk index out of range".into(),
        ));
    }
    if original_size == 0 {
        return Ok(0);
    }
    let size = if index + 1 < chunk_count {
        u64::from(chunk_size)
    } else {
        original_size - (chunk_count - 1) * u64::from(chunk_size)
    };
    usize::try_from(size).map_err(|_| Error::Integrity("encrypted chunk too large".into()))
}

fn build_header(
    chunk_size: u32,
    nonce_prefix: &[u8; NONCE_PREFIX_LEN],
    original_size: u64,
    chunk_count: u64,
) -> Vec<u8> {
    let mut header = Vec::with_capacity(HEADER_LEN);
    header.extend_from_slice(FILE_MAGIC);
    header.push(FILE_VERSION);
    header.extend_from_slice(&chunk_size.to_le_bytes());
    header.extend_from_slice(nonce_prefix);
    header.extend_from_slice(&original_size.to_le_bytes());
    header.extend_from_slice(&chunk_count.to_le_bytes());
    header
}

fn parse_header(header: &[u8]) -> Result<FileHeader> {
    if header.len() != HEADER_LEN || &header[0..6] != FILE_MAGIC || header[6] != FILE_VERSION {
        return Err(Error::Integrity("invalid encrypted file header".into()));
    }
    let chunk_size = u32::from_le_bytes([header[7], header[8], header[9], header[10]]);
    if chunk_size == 0 || chunk_size > MAX_CHUNK_SIZE {
        return Err(Error::Integrity("invalid encrypted chunk size".into()));
    }
    let mut nonce_prefix = [0_u8; NONCE_PREFIX_LEN];
    nonce_prefix.copy_from_slice(&header[11..27]);
    let original_size = u64::from_le_bytes([
        header[27], header[28], header[29], header[30], header[31], header[32], header[33],
        header[34],
    ]);
    let chunk_count = u64::from_le_bytes([
        header[35], header[36], header[37], header[38], header[39], header[40], header[41],
        header[42],
    ]);
    let expected_chunks = if original_size == 0 {
        1
    } else {
        original_size
            .checked_add(u64::from(chunk_size) - 1)
            .ok_or_else(|| Error::Integrity("encrypted file size overflow".into()))?
            / u64::from(chunk_size)
    };
    if chunk_count != expected_chunks {
        return Err(Error::Integrity("encrypted chunk count mismatch".into()));
    }
    Ok(FileHeader {
        header: header.to_vec(),
        chunk_size,
        nonce_prefix,
        original_size,
        chunk_count,
    })
}

fn expected_ciphertext_size(header: &FileHeader) -> Result<u64> {
    let tags = header
        .chunk_count
        .checked_mul(TAG_LEN as u64)
        .ok_or_else(|| Error::Integrity("encrypted file size overflow".into()))?;
    (HEADER_LEN as u64)
        .checked_add(header.original_size)
        .and_then(|value| value.checked_add(tags))
        .ok_or_else(|| Error::Integrity("encrypted file size overflow".into()))
}

fn chunk_nonce(prefix: &[u8; NONCE_PREFIX_LEN], index: u64) -> [u8; XNONCE_LEN] {
    let mut nonce = [0_u8; XNONCE_LEN];
    nonce[..NONCE_PREFIX_LEN].copy_from_slice(prefix);
    nonce[NONCE_PREFIX_LEN..].copy_from_slice(&index.to_be_bytes());
    nonce
}

fn chunk_aad(header: &[u8], index: u64) -> Vec<u8> {
    let mut aad = Vec::with_capacity(header.len() + 8);
    aad.extend_from_slice(header);
    aad.extend_from_slice(&index.to_be_bytes());
    aad
}

fn seal_chunk(
    key: &[u8; 32],
    header: &[u8],
    prefix: &[u8; NONCE_PREFIX_LEN],
    index: u64,
    plaintext: &[u8],
) -> Result<Vec<u8>> {
    let nonce = chunk_nonce(prefix, index);
    let aad = chunk_aad(header, index);
    cipher(key)?
        .encrypt(
            XNonce::from_slice(&nonce),
            Payload {
                msg: plaintext,
                aad: &aad,
            },
        )
        .map_err(|_| Error::Integrity("encrypted chunk creation failed".into()))
}

fn open_chunk(
    key: &[u8; 32],
    header: &[u8],
    prefix: &[u8; NONCE_PREFIX_LEN],
    index: u64,
    ciphertext: &[u8],
) -> Result<Vec<u8>> {
    let nonce = chunk_nonce(prefix, index);
    let aad = chunk_aad(header, index);
    cipher(key)?
        .decrypt(
            XNonce::from_slice(&nonce),
            Payload {
                msg: ciphertext,
                aad: &aad,
            },
        )
        .map_err(|_| Error::Integrity("encrypted chunk authentication failed".into()))
}

/// Encrypt a file with independently authenticated chunks.
pub fn encrypt_file(
    key: &[u8; 32],
    source: &Path,
    destination: &Path,
    chunk_size: usize,
) -> Result<EncryptionReport> {
    let chunk_size = u32::try_from(chunk_size)
        .ok()
        .filter(|size| *size > 0 && *size <= MAX_CHUNK_SIZE)
        .ok_or_else(|| Error::Invalid("invalid encryption chunk size".into()))?;
    if destination.exists() {
        return Err(Error::Conflict(destination.display().to_string()));
    }
    let mut input = File::open(source)?;
    let original_size = input.metadata()?.len();
    let chunk_count = if original_size == 0 {
        1
    } else {
        original_size
            .checked_add(u64::from(chunk_size) - 1)
            .ok_or_else(|| Error::Invalid("source file is too large".into()))?
            / u64::from(chunk_size)
    };
    let mut nonce_prefix = [0_u8; NONCE_PREFIX_LEN];
    fill_random(&mut nonce_prefix)?;
    let header = build_header(chunk_size, &nonce_prefix, original_size, chunk_count);
    let parent = destination
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let mut output = tempfile::NamedTempFile::new_in(parent)?;
    output.write_all(&header)?;
    for index in 0..chunk_count {
        let length = chunk_plain_len(original_size, chunk_size, chunk_count, index)?;
        let mut plaintext = vec![0_u8; length];
        if length > 0 {
            input.read_exact(&mut plaintext)?;
        }
        let encrypted = seal_chunk(key, &header, &nonce_prefix, index, &plaintext)?;
        output.write_all(&encrypted)?;
    }
    let mut extra = [0_u8; 1];
    if input.read(&mut extra)? != 0 {
        return Err(Error::SourceChanged);
    }
    output.as_file().sync_all()?;
    match output.persist_noclobber(destination) {
        Ok(_) => {}
        Err(error) if error.error.kind() == std::io::ErrorKind::AlreadyExists => {
            return Err(Error::Conflict(destination.display().to_string()));
        }
        Err(error) => return Err(error.error.into()),
    }
    Ok(EncryptionReport {
        original_size,
        chunk_size,
        chunk_count,
        ciphertext_size: expected_ciphertext_size(&FileHeader {
            header,
            chunk_size,
            nonce_prefix,
            original_size,
            chunk_count,
        })?,
    })
}

/// Report whether a byte buffer begins with the authenticated-file magic.
pub fn is_encrypted_bytes(bytes: &[u8]) -> bool {
    bytes.starts_with(FILE_MAGIC)
}

/// Encrypt an in-memory buffer using the same authenticated chunk format as
/// [`encrypt_file`]. Used for local content-addressed chunks that are stored
/// and read as whole buffers.
pub fn encrypt_bytes(key: &[u8; 32], plaintext: &[u8], chunk_size: usize) -> Result<Vec<u8>> {
    let chunk_size = u32::try_from(chunk_size)
        .ok()
        .filter(|size| *size > 0 && *size <= MAX_CHUNK_SIZE)
        .ok_or_else(|| Error::Invalid("invalid encryption chunk size".into()))?;
    let original_size = u64::try_from(plaintext.len())
        .map_err(|_| Error::Invalid("plaintext is too large".into()))?;
    let chunk_count = if original_size == 0 {
        1
    } else {
        original_size
            .checked_add(u64::from(chunk_size) - 1)
            .ok_or_else(|| Error::Invalid("plaintext is too large".into()))?
            / u64::from(chunk_size)
    };
    let mut nonce_prefix = [0_u8; NONCE_PREFIX_LEN];
    fill_random(&mut nonce_prefix)?;
    let header = build_header(chunk_size, &nonce_prefix, original_size, chunk_count);
    let expected = expected_ciphertext_size(&FileHeader {
        header: header.clone(),
        chunk_size,
        nonce_prefix,
        original_size,
        chunk_count,
    })?;
    let capacity = usize::try_from(expected)
        .map_err(|_| Error::Invalid("encrypted buffer is too large".into()))?;
    let mut output = Vec::with_capacity(capacity);
    output.extend_from_slice(&header);
    for index in 0..chunk_count {
        let length = chunk_plain_len(original_size, chunk_size, chunk_count, index)?;
        let start = usize::try_from(index * u64::from(chunk_size))
            .map_err(|_| Error::Integrity("encrypted buffer offset overflow".into()))?;
        let end = start
            .checked_add(length)
            .ok_or_else(|| Error::Integrity("encrypted buffer offset overflow".into()))?;
        let slice = plaintext
            .get(start..end)
            .ok_or_else(|| Error::Integrity("encrypted buffer length mismatch".into()))?;
        let encrypted = seal_chunk(key, &header, &nonce_prefix, index, slice)?;
        output.extend_from_slice(&encrypted);
    }
    if output.len() != capacity {
        return Err(Error::Integrity("encrypted buffer length mismatch".into()));
    }
    Ok(output)
}

/// Decrypt an in-memory buffer produced by [`encrypt_bytes`] or
/// [`encrypt_file`].
pub fn decrypt_bytes(key: &[u8; 32], ciphertext: &[u8]) -> Result<Vec<u8>> {
    if ciphertext.len() < HEADER_LEN {
        return Err(Error::Integrity("invalid encrypted file header".into()));
    }
    let header = parse_header(&ciphertext[..HEADER_LEN])?;
    if ciphertext.len() as u64 != expected_ciphertext_size(&header)? {
        return Err(Error::Integrity(
            "encrypted ciphertext length mismatch".into(),
        ));
    }
    let capacity = usize::try_from(header.original_size)
        .map_err(|_| Error::Integrity("encrypted plaintext is too large".into()))?;
    let mut output = Vec::with_capacity(capacity);
    let mut offset = HEADER_LEN;
    for index in 0..header.chunk_count {
        let length = chunk_plain_len(
            header.original_size,
            header.chunk_size,
            header.chunk_count,
            index,
        )?;
        let end = offset
            .checked_add(length)
            .and_then(|value| value.checked_add(TAG_LEN))
            .ok_or_else(|| Error::Integrity("encrypted ciphertext offset overflow".into()))?;
        let chunk = ciphertext
            .get(offset..end)
            .ok_or_else(|| Error::Integrity("encrypted ciphertext length mismatch".into()))?;
        let plaintext = open_chunk(key, &header.header, &header.nonce_prefix, index, chunk)?;
        if plaintext.len() != length {
            return Err(Error::Integrity(
                "encrypted plaintext length mismatch".into(),
            ));
        }
        output.extend_from_slice(&plaintext);
        offset = end;
    }
    if offset != ciphertext.len() || output.len() as u64 != header.original_size {
        return Err(Error::Integrity(
            "encrypted ciphertext length mismatch".into(),
        ));
    }
    Ok(output)
}

fn open_encrypted(path: &Path) -> Result<(File, FileHeader)> {
    let mut file = File::open(path)?;
    let mut header_bytes = [0_u8; HEADER_LEN];
    file.read_exact(&mut header_bytes)?;
    let header = parse_header(&header_bytes)?;
    let actual_size = file.metadata()?.len();
    if actual_size != expected_ciphertext_size(&header)? {
        return Err(Error::Integrity("encrypted file length mismatch".into()));
    }
    Ok((file, header))
}

/// Decrypt a complete file, verifying every chunk and the header layout.
pub fn decrypt_file(key: &[u8; 32], source: &Path, destination: &Path) -> Result<u64> {
    if destination.exists() {
        return Err(Error::Conflict(destination.display().to_string()));
    }
    let (mut input, header) = open_encrypted(source)?;
    let parent = destination
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let mut output = tempfile::NamedTempFile::new_in(parent)?;
    for index in 0..header.chunk_count {
        let length = chunk_plain_len(
            header.original_size,
            header.chunk_size,
            header.chunk_count,
            index,
        )?;
        let mut ciphertext = vec![0_u8; length + TAG_LEN];
        input.read_exact(&mut ciphertext)?;
        let plaintext = open_chunk(
            key,
            &header.header,
            &header.nonce_prefix,
            index,
            &ciphertext,
        )?;
        if plaintext.len() != length {
            return Err(Error::Integrity("encrypted chunk length mismatch".into()));
        }
        output.write_all(&plaintext)?;
    }
    let mut extra = [0_u8; 1];
    if input.read(&mut extra)? != 0 {
        return Err(Error::Integrity("encrypted file has trailing bytes".into()));
    }
    output.as_file().sync_all()?;
    match output.persist_noclobber(destination) {
        Ok(_) => {}
        Err(error) if error.error.kind() == std::io::ErrorKind::AlreadyExists => {
            return Err(Error::Conflict(destination.display().to_string()));
        }
        Err(error) => return Err(error.error.into()),
    }
    Ok(header.original_size)
}

/// Re-encrypt a file from an old master key to a new master key while
/// preserving the chunk size and original size.
pub fn reencrypt_file(
    old_key: &[u8; 32],
    new_key: &[u8; 32],
    source: &Path,
    destination: &Path,
) -> Result<EncryptionReport> {
    if destination.exists() {
        return Err(Error::Conflict(destination.display().to_string()));
    }
    let (mut input, old_header) = open_encrypted(source)?;
    let mut nonce_prefix = [0_u8; NONCE_PREFIX_LEN];
    fill_random(&mut nonce_prefix)?;
    let header = build_header(
        old_header.chunk_size,
        &nonce_prefix,
        old_header.original_size,
        old_header.chunk_count,
    );
    let parent = destination
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let mut output = tempfile::NamedTempFile::new_in(parent)?;
    output.write_all(&header)?;
    for index in 0..old_header.chunk_count {
        let length = chunk_plain_len(
            old_header.original_size,
            old_header.chunk_size,
            old_header.chunk_count,
            index,
        )?;
        let mut ciphertext = vec![0_u8; length + TAG_LEN];
        input.read_exact(&mut ciphertext)?;
        let plaintext = open_chunk(
            old_key,
            &old_header.header,
            &old_header.nonce_prefix,
            index,
            &ciphertext,
        )?;
        if plaintext.len() != length {
            return Err(Error::Integrity("encrypted chunk length mismatch".into()));
        }
        let reencrypted = seal_chunk(new_key, &header, &nonce_prefix, index, &plaintext)?;
        output.write_all(&reencrypted)?;
    }
    output.as_file().sync_all()?;
    match output.persist_noclobber(destination) {
        Ok(_) => {}
        Err(error) if error.error.kind() == std::io::ErrorKind::AlreadyExists => {
            return Err(Error::Conflict(destination.display().to_string()));
        }
        Err(error) => return Err(error.error.into()),
    }
    Ok(EncryptionReport {
        original_size: old_header.original_size,
        chunk_size: old_header.chunk_size,
        chunk_count: old_header.chunk_count,
        ciphertext_size: expected_ciphertext_size(&FileHeader {
            header,
            chunk_size: old_header.chunk_size,
            nonce_prefix,
            original_size: old_header.original_size,
            chunk_count: old_header.chunk_count,
        })?,
    })
}

/// Validate an authenticated-file header and return its plaintext size.
pub fn encrypted_file_size(header: &[u8]) -> Result<u64> {
    Ok(parse_header(header)?.original_size)
}

/// Decrypt a byte range using caller-provided ciphertext reads. The callback
/// receives absolute ciphertext offsets and byte lengths, allowing remote
/// part caches or other random-access sources to serve only covering chunks.
pub fn decrypt_range_with<F>(
    key: &[u8; 32],
    offset: u64,
    length: u64,
    mut read_at: F,
) -> Result<Vec<u8>>
where
    F: FnMut(u64, usize) -> Result<Vec<u8>>,
{
    let header_bytes = read_at(0, HEADER_LEN)?;
    if header_bytes.len() != HEADER_LEN {
        return Err(Error::Integrity("invalid encrypted file header".into()));
    }
    let header = parse_header(&header_bytes)?;
    if length == 0 || offset >= header.original_size {
        return Ok(Vec::new());
    }
    let end = offset
        .checked_add(length)
        .ok_or_else(|| Error::Invalid("encrypted range overflow".into()))?
        .min(header.original_size);
    let chunk_size = u64::from(header.chunk_size);
    let first_chunk = offset / chunk_size;
    let last_chunk = (end - 1) / chunk_size;
    let mut result = Vec::with_capacity((end - offset) as usize);
    for index in first_chunk..=last_chunk {
        let plain_length = chunk_plain_len(
            header.original_size,
            header.chunk_size,
            header.chunk_count,
            index,
        )?;
        let ciphertext_offset = (HEADER_LEN as u64)
            .checked_add(
                index
                    .checked_mul(chunk_size + TAG_LEN as u64)
                    .ok_or_else(|| Error::Integrity("encrypted offset overflow".into()))?,
            )
            .ok_or_else(|| Error::Integrity("encrypted offset overflow".into()))?;
        let ciphertext = read_at(ciphertext_offset, plain_length + TAG_LEN)?;
        if ciphertext.len() != plain_length + TAG_LEN {
            return Err(Error::Integrity("encrypted chunk length mismatch".into()));
        }
        let plaintext = open_chunk(
            key,
            &header.header,
            &header.nonce_prefix,
            index,
            &ciphertext,
        )?;
        if plaintext.len() != plain_length {
            return Err(Error::Integrity("encrypted chunk length mismatch".into()));
        }
        let chunk_start = index * chunk_size;
        let take_start = offset.max(chunk_start) - chunk_start;
        let take_end = end.min(chunk_start + plain_length as u64) - chunk_start;
        result.extend_from_slice(&plaintext[take_start as usize..take_end as usize]);
    }
    Ok(result)
}

/// Decrypt a byte range by reading only the chunks covering that range.
pub fn decrypt_range(key: &[u8; 32], source: &Path, offset: u64, length: u64) -> Result<Vec<u8>> {
    let (mut input, header) = open_encrypted(source)?;
    if length == 0 || offset >= header.original_size {
        return Ok(Vec::new());
    }
    let end = offset
        .checked_add(length)
        .ok_or_else(|| Error::Invalid("encrypted range overflow".into()))?
        .min(header.original_size);
    let chunk_size = u64::from(header.chunk_size);
    let first_chunk = offset / chunk_size;
    let last_chunk = (end - 1) / chunk_size;
    let mut result = Vec::with_capacity((end - offset) as usize);
    for index in first_chunk..=last_chunk {
        let plain_length = chunk_plain_len(
            header.original_size,
            header.chunk_size,
            header.chunk_count,
            index,
        )?;
        let ciphertext_offset = (HEADER_LEN as u64)
            .checked_add(
                index
                    .checked_mul(chunk_size + TAG_LEN as u64)
                    .ok_or_else(|| Error::Integrity("encrypted offset overflow".into()))?,
            )
            .ok_or_else(|| Error::Integrity("encrypted offset overflow".into()))?;
        input.seek(SeekFrom::Start(ciphertext_offset))?;
        let mut ciphertext = vec![0_u8; plain_length + TAG_LEN];
        input.read_exact(&mut ciphertext)?;
        let plaintext = open_chunk(
            key,
            &header.header,
            &header.nonce_prefix,
            index,
            &ciphertext,
        )?;
        if plaintext.len() != plain_length {
            return Err(Error::Integrity("encrypted chunk length mismatch".into()));
        }
        let chunk_start = index * chunk_size;
        let take_start = offset.max(chunk_start) - chunk_start;
        let take_end = end.min(chunk_start + plain_length as u64) - chunk_start;
        result.extend_from_slice(&plaintext[take_start as usize..take_end as usize]);
    }
    Ok(result)
}
