//! Resolve the local at-rest encryption key from the repository encryption
//! configuration and the CLI passphrase environment variable.

use super::*;
use crate::crypto::VaultKeyMaterial;
use serde::Deserialize;
use std::{
    collections::HashMap,
    sync::{OnceLock, RwLock},
};

fn registered_key_map() -> &'static RwLock<HashMap<PathBuf, [u8; 32]>> {
    static REGISTRY: OnceLock<RwLock<HashMap<PathBuf, [u8; 32]>>> = OnceLock::new();
    REGISTRY.get_or_init(|| RwLock::new(HashMap::new()))
}

fn registry_key(root: &Path) -> PathBuf {
    fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf())
}

pub(crate) fn register_key(root: &Path, key: [u8; 32]) {
    if let Ok(mut registry) = registered_key_map().write() {
        registry.insert(registry_key(root), key);
    }
}

pub(crate) fn unregister_key(root: &Path) {
    if let Ok(mut registry) = registered_key_map().write() {
        registry.remove(&registry_key(root));
    }
}

pub(crate) fn has_registered_key(root: &Path) -> bool {
    registered_key_map()
        .read()
        .ok()
        .is_some_and(|registry| registry.contains_key(&registry_key(root)))
}

fn registered_key(root: &Path) -> Option<[u8; 32]> {
    registered_key_map()
        .read()
        .ok()
        .and_then(|registry| registry.get(&registry_key(root)).copied())
}

#[derive(Deserialize)]
struct EncryptionConfig {
    format: String,
    version: u32,
    enabled: bool,
    vault: String,
}

fn read_config(root: &Path) -> Result<Option<EncryptionConfig>> {
    let path = root.join("encryption.json");
    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    let config: EncryptionConfig = serde_json::from_slice(&bytes)
        .map_err(|_| Error::Integrity("invalid encryption configuration".into()))?;
    if config.format != "tele-drive-encryption"
        || config.version != 1
        || config.vault.trim().is_empty()
    {
        return Err(Error::Integrity("invalid encryption configuration".into()));
    }
    Ok(Some(config))
}

pub(super) fn config_enabled(root: &Path) -> Result<bool> {
    Ok(read_config(root)?.is_some_and(|config| config.enabled))
}

fn unlock_from_env(root: &Path, config: &EncryptionConfig) -> Result<Option<[u8; 32]>> {
    let passphrase = std::env::var("TELE_DRIVE_VAULT_PASSPHRASE")
        .ok()
        .filter(|value| !value.is_empty());
    let Some(passphrase) = passphrase else {
        return Ok(None);
    };
    let vault = PathBuf::from(&config.vault);
    let vault = if vault.is_absolute() {
        vault
    } else {
        root.join(vault)
    };
    let text = fs::read_to_string(&vault)
        .map_err(|_| Error::Integrity("encryption vault is missing".into()))?;
    let material = VaultKeyMaterial::from_json(&text)?;
    let key = material
        .unlock(&passphrase)
        .map_err(|_| Error::Integrity("vault passphrase rejected".into()))?;
    Ok(Some(key))
}

pub(super) fn resolve(root: &Path) -> Result<(Option<[u8; 32]>, bool)> {
    let Some(config) = read_config(root)? else {
        return Ok((None, false));
    };
    // A key unlocked in this process (for example by the desktop vault UI)
    // takes precedence over the CLI/automation environment override, so every
    // direct Engine::open(root) path shares the same unlocked context.
    let key = match registered_key(root) {
        Some(key) => Some(key),
        None => unlock_from_env(root, &config)?,
    };
    Ok((key, config.enabled))
}
