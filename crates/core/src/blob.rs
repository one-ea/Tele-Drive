use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
};

use sha2::{Digest, Sha256};

use crate::{Error, Result};

pub(crate) fn digest(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut result = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        result.push(DIGITS[(byte >> 4) as usize] as char);
        result.push(DIGITS[(byte & 15) as usize] as char);
    }
    result
}

pub(crate) fn hash_reader(reader: &mut impl Read) -> Result<(u64, String)> {
    let mut hasher = Sha256::new();
    let mut buffer = vec![0; 1024 * 1024];
    let mut size = 0_u64;
    loop {
        let count = reader.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        hasher.update(&buffer[..count]);
        size += count as u64;
    }
    Ok((size, hex(&hasher.finalize())))
}

pub(crate) struct LocalBlobs {
    root: PathBuf,
    key: Option<[u8; 32]>,
    encrypt: bool,
}

impl LocalBlobs {
    pub(crate) fn open(root: PathBuf, key: Option<[u8; 32]>, encrypt: bool) -> Result<Self> {
        fs::create_dir_all(&root)?;
        Ok(Self { root, key, encrypt })
    }

    fn path(&self, hash: &str) -> Result<PathBuf> {
        if hash.len() != 64 || !hash.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err(Error::Integrity("invalid chunk digest".into()));
        }
        Ok(self.root.join(hash))
    }

    pub(crate) fn read(&self, hash: &str, size: usize) -> Result<Vec<u8>> {
        let stored = fs::read(self.path(hash)?)?;
        let bytes = if crate::crypto::is_encrypted_bytes(&stored) {
            let key = self.key.as_ref().ok_or_else(|| {
                Error::Invalid("encrypted local chunk requires unlocked vault".into())
            })?;
            crate::crypto::decrypt_bytes(key, &stored)?
        } else {
            stored
        };
        if bytes.len() != size {
            return Err(Error::Integrity(format!("chunk {hash} length mismatch")));
        }
        if digest(&bytes) != hash {
            return Err(Error::Integrity(format!("chunk {hash} digest mismatch")));
        }
        Ok(bytes)
    }

    /// Encrypt existing plaintext content chunks in place after local storage
    /// encryption is enabled. Chunks already using the encrypted format are
    /// skipped and plaintext content must still match its digest before rewrite.
    pub(crate) fn encrypt_plaintext(&self) -> Result<(u64, u64)> {
        if !self.encrypt {
            return Err(Error::Invalid(
                "local storage encryption is not enabled".into(),
            ));
        }
        let key = self.key.as_ref().ok_or_else(|| {
            Error::Invalid("encrypted local chunk requires unlocked vault".into())
        })?;
        let mut entries = fs::read_dir(&self.root)?.collect::<std::result::Result<Vec<_>, _>>()?;
        entries.sort_by_key(|entry| entry.file_name());
        let mut encrypted_count = 0_u64;
        let mut encrypted_bytes = 0_u64;
        for entry in entries {
            if !entry.file_type()?.is_file() {
                continue;
            }
            let name = entry.file_name();
            let Some(hash) = name.to_str() else {
                continue;
            };
            if hash.len() != 64 || !hash.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                continue;
            }
            let path = entry.path();
            let stored = fs::read(&path)?;
            if crate::crypto::is_encrypted_bytes(&stored) {
                continue;
            }
            if digest(&stored) != hash.to_ascii_lowercase() {
                return Err(Error::Integrity(format!("chunk {hash} digest mismatch")));
            }
            let encrypted = crate::crypto::encrypt_bytes(key, &stored, 64 * 1024)?;
            let mut temporary = tempfile::NamedTempFile::new_in(&self.root)?;
            temporary.write_all(&encrypted)?;
            temporary.as_file().sync_all()?;
            temporary
                .persist(&path)
                .map_err(|error| Error::Io(error.error))?;
            encrypted_count += 1;
            encrypted_bytes += stored.len() as u64;
        }
        if encrypted_count > 0 {
            sync_directory(&self.root)?;
        }
        Ok((encrypted_count, encrypted_bytes))
    }

    pub(crate) fn put(&self, hash: &str, bytes: &[u8]) -> Result<bool> {
        if self.read(hash, bytes.len()).is_ok() {
            return Ok(false);
        }
        let stored = if self.encrypt {
            let key = self.key.as_ref().ok_or_else(|| {
                Error::Invalid("encrypted local chunk requires unlocked vault".into())
            })?;
            crate::crypto::encrypt_bytes(key, bytes, 64 * 1024)?
        } else {
            bytes.to_vec()
        };
        let mut temporary = tempfile::NamedTempFile::new_in(&self.root)?;
        temporary.write_all(&stored)?;
        temporary.as_file().sync_all()?;
        // The repository lock serializes writers. Persist replaces a corrupt blob
        // only after its verified replacement has been fully written.
        temporary
            .persist(self.path(hash)?)
            .map_err(|error| Error::Io(error.error))?;
        sync_directory(&self.root)?;
        Ok(true)
    }
}

pub(crate) fn sync_directory(path: &Path) -> Result<()> {
    #[cfg(unix)]
    File::open(path)?.sync_all()?;
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}
