//! Repository-level client-side encryption configuration and vault unlock.

use std::{
    error::Error,
    fs,
    io::Write,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tele_drive_core::{MAX_CHUNK_SIZE, crypto::VaultKeyMaterial};

use crate::i18n::message;

const CONFIG_FORMAT: &str = "tele-drive-encryption";
const CONFIG_VERSION: u32 = 1;
const DEFAULT_CHUNK_SIZE: u32 = 1024 * 1024;

/// Unlocked master key and configured encryption chunk size.
pub type UploadEncryption = ([u8; 32], usize);

/// Persisted repository encryption configuration.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub format: String,
    pub version: u32,
    pub enabled: bool,
    pub vault: String,
    #[serde(default = "default_chunk_size")]
    pub chunk_size: u32,
}

fn default_chunk_size() -> u32 {
    DEFAULT_CHUNK_SIZE
}

fn config_path(root: &Path) -> PathBuf {
    root.join("encryption.json")
}

fn validate_config(config: &Config) -> Result<(), Box<dyn Error>> {
    if config.format != CONFIG_FORMAT
        || config.version != CONFIG_VERSION
        || config.vault.trim().is_empty()
        || config.vault.len() > 4096
        || config.chunk_size == 0
        || config.chunk_size > MAX_CHUNK_SIZE
    {
        return Err(message("error.encryption_config").into());
    }
    Ok(())
}

/// Load the repository encryption configuration, if one exists.
pub fn load(root: &Path) -> Result<Option<Config>, Box<dyn Error>> {
    let path = config_path(root);
    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    let config: Config =
        serde_json::from_slice(&bytes).map_err(|_| message("error.encryption_config"))?;
    validate_config(&config)?;
    Ok(Some(config))
}

fn resolve_vault(root: &Path, config: &Config) -> PathBuf {
    let path = PathBuf::from(&config.vault);
    if path.is_absolute() {
        path
    } else {
        root.join(path)
    }
}

/// Report the repository encryption configuration and vault availability.
pub fn status(root: &Path) -> Result<Value, Box<dyn Error>> {
    let config = load(root)?;
    Ok(match config {
        Some(config) => {
            let vault = resolve_vault(root, &config);
            json!({
                "configured": true,
                "enabled": config.enabled,
                "vault_configured": true,
                "vault_present": vault.is_file(),
                "chunk_size": config.chunk_size
            })
        }
        None => json!({
            "configured": false,
            "enabled": false,
            "vault_configured": false,
            "vault_present": false,
            "chunk_size": DEFAULT_CHUNK_SIZE
        }),
    })
}

fn store_config(root: &Path, config: &Config) -> Result<(), Box<dyn Error>> {
    validate_config(config)?;
    fs::create_dir_all(root)?;
    crate::telegram::save_metadata(&config_path(root), &serde_json::to_value(config)?)
}

/// Enable client-side encryption for new uploads using an existing vault file.
pub fn enable(root: &Path, vault: &Path, chunk_size: u32) -> Result<Value, Box<dyn Error>> {
    if chunk_size == 0 || chunk_size > MAX_CHUNK_SIZE {
        return Err(message("error.encryption_config").into());
    }
    let vault = vault.canonicalize()?;
    let text = String::from_utf8(fs::read(&vault)?).map_err(|_| message("error.vault_material"))?;
    VaultKeyMaterial::from_json(&text).map_err(|_| message("error.vault_material"))?;
    fs::create_dir_all(root)?;
    let root_canonical = root.canonicalize()?;
    let stored_vault = vault
        .strip_prefix(&root_canonical)
        .map(|relative| relative.to_string_lossy().into_owned())
        .unwrap_or_else(|_| vault.to_string_lossy().into_owned());
    let config = Config {
        format: CONFIG_FORMAT.into(),
        version: CONFIG_VERSION,
        enabled: true,
        vault: stored_vault,
        chunk_size,
    };
    store_config(root, &config)?;
    status(root)
}

/// Disable encryption for new uploads while preserving the vault configuration.
pub fn disable(root: &Path) -> Result<Value, Box<dyn Error>> {
    let Some(mut config) = load(root)? else {
        return Err(message("error.not_found").into());
    };
    config.enabled = false;
    store_config(root, &config)?;
    status(root)
}

/// Create a new vault inside the repository and enable encryption for uploads.
pub fn create_and_enable(
    root: &Path,
    passphrase: &str,
) -> Result<([u8; 32], Value), Box<dyn Error>> {
    if passphrase.trim().is_empty() {
        return Err(message("error.vault_passphrase").into());
    }
    let vault_path = root.join("vault.json");
    if vault_path.exists() || config_path(root).exists() {
        return Err(message("error.conflict").into());
    }
    fs::create_dir_all(root)?;
    let material = VaultKeyMaterial::create(passphrase)?;
    let json = material.to_json()?;
    let parent = vault_path
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let mut temporary = tempfile::NamedTempFile::new_in(parent)?;
    temporary.write_all(json.as_bytes())?;
    temporary.as_file().sync_all()?;
    match temporary.persist_noclobber(&vault_path) {
        Ok(_) => {}
        Err(error) if error.error.kind() == std::io::ErrorKind::AlreadyExists => {
            return Err(message("error.conflict").into());
        }
        Err(error) => return Err(error.error.into()),
    }
    let config = Config {
        format: CONFIG_FORMAT.into(),
        version: CONFIG_VERSION,
        enabled: true,
        vault: "vault.json".into(),
        chunk_size: DEFAULT_CHUNK_SIZE,
    };
    store_config(root, &config)?;
    let key = material.unlock(passphrase)?;
    Ok((key, status(root)?))
}

/// Unlock the repository vault using a passphrase supplied by a caller.
pub fn unlock_with_passphrase(
    root: &Path,
    passphrase: &str,
) -> Result<Option<[u8; 32]>, Box<dyn Error>> {
    let Some(config) = load(root)? else {
        return Ok(None);
    };
    let vault = resolve_vault(root, &config);
    let text = String::from_utf8(fs::read(&vault)?).map_err(|_| message("error.vault_material"))?;
    let material =
        VaultKeyMaterial::from_json(&text).map_err(|_| message("error.vault_material"))?;
    let key = material
        .unlock(passphrase)
        .map_err(|_| message("error.vault_material"))?;
    Ok(Some(key))
}

/// Unlock the repository vault using `TELE_DRIVE_VAULT_PASSPHRASE`.
/// When encryption is configured but disabled for new uploads, a missing
/// passphrase yields `None` so plaintext operations can still proceed.
pub fn unlock_from_env(root: &Path) -> Result<Option<[u8; 32]>, Box<dyn Error>> {
    let Some(config) = load(root)? else {
        return Ok(None);
    };
    let passphrase = match std::env::var("TELE_DRIVE_VAULT_PASSPHRASE") {
        Ok(value) if !value.is_empty() => value,
        _ if !config.enabled => return Ok(None),
        _ => return Err(message("error.vault_passphrase").into()),
    };
    unlock_with_passphrase(root, &passphrase)
}

/// Resolve upload encryption settings for CLI commands using the environment.
pub fn upload_encryption(root: &Path) -> Result<Option<UploadEncryption>, Box<dyn Error>> {
    let Some(config) = load(root)? else {
        return Ok(None);
    };
    if !config.enabled {
        return Ok(None);
    }
    let key = unlock_from_env(root)?.ok_or_else(|| message("error.vault_material"))?;
    Ok(Some((key, config.chunk_size as usize)))
}

/// Resolve upload encryption settings using an already-unlocked session key.
pub fn upload_encryption_with_key(
    root: &Path,
    key: Option<&[u8; 32]>,
) -> Result<Option<UploadEncryption>, Box<dyn Error>> {
    let Some(config) = load(root)? else {
        return Ok(None);
    };
    if !config.enabled {
        return Ok(None);
    }
    let key = key.copied().ok_or_else(|| message("error.vault_locked"))?;
    Ok(Some((key, config.chunk_size as usize)))
}

/// Resolve the encryption chunk size from configuration, if configured.
pub fn configured_chunk_size(root: &Path) -> Result<Option<usize>, Box<dyn Error>> {
    Ok(load(root)?.map(|config| config.chunk_size as usize))
}
