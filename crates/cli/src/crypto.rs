//! CLI wrappers for M4 vault key material and chunked encryption.

use std::{error::Error, fs, io::Write, path::Path};

use serde_json::{Value, json};
use tele_drive_core::crypto::{
    VaultKeyMaterial, decrypt_file, decrypt_range, encrypt_file, reencrypt_file, reencrypt_tree,
};

use crate::i18n::message;

fn passphrase(variable: &str) -> Result<String, Box<dyn Error>> {
    match std::env::var(variable) {
        Ok(value) if !value.is_empty() => Ok(value),
        _ => Err(message("error.vault_passphrase").into()),
    }
}

fn load_material(path: &Path) -> Result<VaultKeyMaterial, Box<dyn Error>> {
    let bytes = fs::read(path)?;
    let text = String::from_utf8(bytes).map_err(|_| message("error.vault_material"))?;
    Ok(VaultKeyMaterial::from_json(&text).map_err(|_| message("error.vault_material"))?)
}

fn write_new(path: &Path, contents: &str) -> Result<(), Box<dyn Error>> {
    if path.exists() {
        return Err(message("error.conflict").into());
    }
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let mut temporary = tempfile::NamedTempFile::new_in(parent)?;
    temporary.write_all(contents.as_bytes())?;
    temporary.as_file().sync_all()?;
    match temporary.persist_noclobber(path) {
        Ok(_) => Ok(()),
        Err(error) if error.error.kind() == std::io::ErrorKind::AlreadyExists => {
            Err(message("error.conflict").into())
        }
        Err(error) => Err(error.error.into()),
    }
}

fn replace_file(path: &Path, contents: &str) -> Result<(), Box<dyn Error>> {
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let mut temporary = tempfile::NamedTempFile::new_in(parent)?;
    temporary.write_all(contents.as_bytes())?;
    temporary.as_file().sync_all()?;
    temporary
        .persist(path)
        .map_err(|error| -> Box<dyn Error> { error.error.into() })?;
    Ok(())
}

pub fn init(output: &Path) -> Result<Value, Box<dyn Error>> {
    let passphrase = passphrase("TELE_DRIVE_VAULT_PASSPHRASE")?;
    let material = VaultKeyMaterial::create(&passphrase)?;
    let json = material.to_json()?;
    write_new(output, &json)?;
    Ok(json!({
        "status": "created",
        "format": material.format,
        "version": material.version,
        "output": output
    }))
}

pub fn export(key: &Path, output: &Path) -> Result<Value, Box<dyn Error>> {
    let material = load_material(key)?;
    let json = material.to_json()?;
    write_new(output, &json)?;
    Ok(json!({
        "status": "exported",
        "format": material.format,
        "version": material.version,
        "output": output
    }))
}

pub fn change_passphrase(key: &Path) -> Result<Value, Box<dyn Error>> {
    let old = passphrase("TELE_DRIVE_VAULT_PASSPHRASE")?;
    let new = passphrase("TELE_DRIVE_NEW_VAULT_PASSPHRASE")?;
    let material = load_material(key)?;
    let rotated = material
        .change_passphrase(&old, &new)
        .map_err(|_| message("error.vault_material"))?;
    let json = rotated.to_json()?;
    replace_file(key, &json)?;
    Ok(json!({
        "status": "passphrase_changed",
        "format": rotated.format,
        "version": rotated.version,
        "key": key
    }))
}

/// Unlock a vault key file using `TELE_DRIVE_VAULT_PASSPHRASE`.
pub fn master_key(key: &Path) -> Result<[u8; 32], Box<dyn Error>> {
    let material = load_material(key)?;
    let passphrase = passphrase("TELE_DRIVE_VAULT_PASSPHRASE")?;
    material
        .unlock(&passphrase)
        .map_err(|_| message("error.vault_material").into())
}

/// Export an independent content backup encrypted with a vault master key.
pub fn backup_export_encrypted(
    root: &Path,
    key: &Path,
    chunk_size: u32,
    output: &Path,
) -> Result<Value, Box<dyn Error>> {
    let master = master_key(key)?;
    let mut engine = tele_drive_core::Engine::open(root)?;
    let report = engine.export_encrypted_content_backup(output, &master, chunk_size as usize)?;
    Ok(serde_json::to_value(report)?)
}

/// Verify an encrypted independent content backup without opening a repository.
pub fn backup_verify_encrypted(key: &Path, directory: &Path) -> Result<Value, Box<dyn Error>> {
    let master = master_key(key)?;
    let report = tele_drive_core::backup::verify_encrypted_content_backup(directory, &master)?;
    Ok(serde_json::to_value(report)?)
}

/// Restore an encrypted independent content backup into a repository.
pub fn backup_restore_encrypted(
    root: &Path,
    key: &Path,
    directory: &Path,
) -> Result<Value, Box<dyn Error>> {
    let master = master_key(key)?;
    let mut engine = tele_drive_core::Engine::open(root)?;
    let report = engine.restore_encrypted_content_backup(directory, &master)?;
    Ok(serde_json::to_value(report)?)
}

pub fn encrypt(
    key: &Path,
    chunk_size: u32,
    source: &Path,
    destination: &Path,
) -> Result<Value, Box<dyn Error>> {
    let material = load_material(key)?;
    let passphrase = passphrase("TELE_DRIVE_VAULT_PASSPHRASE")?;
    let master = material
        .unlock(&passphrase)
        .map_err(|_| message("error.vault_material"))?;
    let report = encrypt_file(&master, source, destination, chunk_size as usize)?;
    Ok(serde_json::to_value(report)?)
}

pub fn decrypt(key: &Path, source: &Path, destination: &Path) -> Result<Value, Box<dyn Error>> {
    let material = load_material(key)?;
    let passphrase = passphrase("TELE_DRIVE_VAULT_PASSPHRASE")?;
    let master = material
        .unlock(&passphrase)
        .map_err(|_| message("error.vault_material"))?;
    let size = decrypt_file(&master, source, destination)?;
    Ok(json!({
        "status": "decrypted",
        "size": size,
        "destination": destination
    }))
}

pub fn reencrypt(
    old_key: &Path,
    new_key: &Path,
    source: &Path,
    destination: &Path,
) -> Result<Value, Box<dyn Error>> {
    let old_material = load_material(old_key)?;
    let new_material = load_material(new_key)?;
    let old_passphrase = passphrase("TELE_DRIVE_VAULT_PASSPHRASE")?;
    let new_passphrase = passphrase("TELE_DRIVE_NEW_VAULT_PASSPHRASE")?;
    let old_master = old_material
        .unlock(&old_passphrase)
        .map_err(|_| message("error.vault_material"))?;
    let new_master = new_material
        .unlock(&new_passphrase)
        .map_err(|_| message("error.vault_material"))?;
    let report = reencrypt_file(&old_master, &new_master, source, destination)?;
    Ok(serde_json::to_value(report)?)
}

pub fn reencrypt_directory(
    old_key: &Path,
    new_key: &Path,
    source: &Path,
    destination: &Path,
) -> Result<Value, Box<dyn Error>> {
    let old_material = load_material(old_key)?;
    let new_material = load_material(new_key)?;
    let old_passphrase = passphrase("TELE_DRIVE_VAULT_PASSPHRASE")?;
    let new_passphrase = passphrase("TELE_DRIVE_NEW_VAULT_PASSPHRASE")?;
    let old_master = old_material
        .unlock(&old_passphrase)
        .map_err(|_| message("error.vault_material"))?;
    let new_master = new_material
        .unlock(&new_passphrase)
        .map_err(|_| message("error.vault_material"))?;
    Ok(serde_json::to_value(reencrypt_tree(
        &old_master,
        &new_master,
        source,
        destination,
    )?)?)
}

pub fn range(
    key: &Path,
    source: &Path,
    offset: u64,
    length: u64,
) -> Result<Vec<u8>, Box<dyn Error>> {
    let material = load_material(key)?;
    let passphrase = passphrase("TELE_DRIVE_VAULT_PASSPHRASE")?;
    let master = material
        .unlock(&passphrase)
        .map_err(|_| message("error.vault_material"))?;
    Ok(decrypt_range(&master, source, offset, length)?)
}
