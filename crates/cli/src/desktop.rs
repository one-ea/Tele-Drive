//! Non-terminal service entry points shared with the desktop shell.
//!
//! Each function installs a thread-local session driver and calls the same
//! CLI implementation, so receipts, locks, integrity checks and TDLib
//! handling stay in one place. Credentials are passed in memory only.

use std::{
    error::Error,
    path::Path,
    sync::{Arc, atomic::AtomicBool},
};

use serde_json::Value;

use crate::i18n::{Locale, message};
use crate::recovery;
use crate::telegram::{self, DesktopRuntime, RemoteRange, RemoteRangeRequest, SessionCredentials};

/// In-memory credentials for the encrypted TDLib session.
#[derive(Clone)]
pub struct Credentials {
    pub api_id: i32,
    pub api_hash: String,
    pub passphrase: String,
}

impl Credentials {
    pub fn validate(&self) -> Result<(), Box<dyn Error>> {
        if self.api_id <= 0 {
            return Err(message("error.api_id").into());
        }
        if self.api_hash.len() != 32 || !self.api_hash.bytes().all(|byte| byte.is_ascii_hexdigit())
        {
            return Err(message("error.api_hash").into());
        }
        if self.passphrase.trim().is_empty() {
            return Err(message("error.empty_auth").into());
        }
        Ok(())
    }

    fn session(&self) -> SessionCredentials {
        SessionCredentials {
            api_id: self.api_id,
            api_hash: self.api_hash.clone(),
            passphrase: self.passphrase.clone(),
        }
    }
}

pub type Observer = Arc<dyn Fn(&Value) + Send + Sync>;

fn operation_runtime(
    credentials: &Credentials,
    observer: Option<Observer>,
    cancel: Option<Arc<AtomicBool>>,
) -> DesktopRuntime {
    DesktopRuntime {
        credentials: credentials.session(),
        prompt: Box::new(|_| Err(message("error.authentication_required").into())),
        show_qr: Box::new(|_| Err(message("error.authentication_required").into())),
        observer,
        cancel,
    }
}

/// Run an interactive login without a console. `prompt` receives the stable
/// keys `"phone"`, `"code"` and `"password"`; `show_qr` receives the Telegram
/// login link whenever it changes.
#[expect(
    clippy::too_many_arguments,
    reason = "Desktop login inputs are explicit"
)]
pub fn login(
    library: &Path,
    root: &Path,
    phone: bool,
    locale: Locale,
    credentials: &Credentials,
    prompt: impl FnMut(&str) -> Result<String, Box<dyn Error>> + 'static,
    show_qr: impl FnMut(&str) -> Result<(), Box<dyn Error>> + 'static,
    cancel: Option<Arc<AtomicBool>>,
) -> Result<Value, Box<dyn Error>> {
    credentials.validate()?;
    let runtime = DesktopRuntime {
        credentials: credentials.session(),
        prompt: Box::new(prompt),
        show_qr: Box::new(show_qr),
        observer: None,
        cancel,
    };
    telegram::with_desktop_runtime(runtime, || telegram::login(library, root, phone, locale))
}

pub fn initialize_space(
    library: &Path,
    root: &Path,
    credentials: &Credentials,
    receipt: &Path,
    locale: Locale,
    observer: Option<Observer>,
    cancel: Option<Arc<AtomicBool>>,
) -> Result<Value, Box<dyn Error>> {
    credentials.validate()?;
    let runtime = operation_runtime(credentials, observer, cancel);
    telegram::with_desktop_runtime(runtime, || {
        telegram::initialize_space(library, root, receipt, locale)
    })
}

#[expect(
    clippy::too_many_arguments,
    reason = "Desktop operation inputs are explicit"
)]
pub fn ensure_space_topic(
    library: &Path,
    root: &Path,
    credentials: &Credentials,
    receipt: &Path,
    name: &str,
    locale: Locale,
    observer: Option<Observer>,
    cancel: Option<Arc<AtomicBool>>,
) -> Result<Value, Box<dyn Error>> {
    credentials.validate()?;
    let runtime = operation_runtime(credentials, observer, cancel);
    telegram::with_desktop_runtime(runtime, || {
        telegram::ensure_space_topic(library, root, receipt, name, locale)
    })
}

#[expect(
    clippy::too_many_arguments,
    reason = "Desktop operation inputs are explicit"
)]
pub fn store(
    library: &Path,
    root: &Path,
    credentials: &Credentials,
    space: &Path,
    catalogue: &Path,
    path: &str,
    receipt: &Path,
    source: &Path,
    part_size: u64,
    key: Option<&[u8; 32]>,
    locale: Locale,
    observer: Option<Observer>,
    cancel: Option<Arc<AtomicBool>>,
) -> Result<Value, Box<dyn Error>> {
    credentials.validate()?;
    let upload_encryption = crate::encryption::upload_encryption_with_key(root, key)?;
    let runtime = operation_runtime(credentials, observer, cancel);
    telegram::with_desktop_runtime(runtime, || {
        recovery::store(
            library,
            root,
            recovery::StoreRequest {
                space,
                catalogue,
                path,
                receipt,
                source,
                part_size,
                encryption: upload_encryption.as_ref().map(|(key, chunk_size)| {
                    recovery::StoreEncryption {
                        key,
                        chunk_size: *chunk_size,
                    }
                }),
            },
            locale,
        )
    })
}

#[expect(
    clippy::too_many_arguments,
    reason = "Desktop operation inputs are explicit"
)]
pub fn download_version(
    library: &Path,
    root: &Path,
    credentials: &Credentials,
    chat: i64,
    message: i64,
    sha256: &str,
    content_sha256: &str,
    multipart: bool,
    encrypted: bool,
    key: Option<&[u8; 32]>,
    destination: &Path,
    locale: Locale,
    observer: Option<Observer>,
    cancel: Option<Arc<AtomicBool>>,
) -> Result<Value, Box<dyn Error>> {
    credentials.validate()?;
    let runtime = operation_runtime(credentials, observer, cancel);
    telegram::with_desktop_runtime(runtime, || {
        if encrypted {
            let key = key.ok_or_else(|| crate::i18n::message("error.vault_material"))?;
            if multipart {
                telegram::multipart_download_encrypted(
                    library,
                    root,
                    chat,
                    message,
                    sha256,
                    content_sha256,
                    key,
                    destination,
                    locale,
                )
            } else {
                telegram::download_encrypted(
                    library,
                    root,
                    chat,
                    message,
                    sha256,
                    content_sha256,
                    key,
                    destination,
                    locale,
                )
            }
        } else if multipart {
            telegram::multipart_download(library, root, chat, message, sha256, destination, locale)
        } else {
            telegram::download(library, root, chat, message, sha256, destination, locale)
        }
    })
}

#[expect(
    clippy::too_many_arguments,
    reason = "Desktop operation inputs are explicit"
)]
pub fn discover_catalogue(
    library: &Path,
    root: &Path,
    credentials: &Credentials,
    chat: i64,
    output: &Path,
    max_pages: u32,
    locale: Locale,
    observer: Option<Observer>,
    cancel: Option<Arc<AtomicBool>>,
) -> Result<Value, Box<dyn Error>> {
    credentials.validate()?;
    let runtime = operation_runtime(credentials, observer, cancel);
    telegram::with_desktop_runtime(runtime, || {
        telegram::discover_catalogue(library, root, chat, output, max_pages, locale)
    })
}

#[expect(
    clippy::too_many_arguments,
    reason = "Desktop operation inputs are explicit"
)]
pub fn fetch_catalogue(
    library: &Path,
    root: &Path,
    credentials: &Credentials,
    receipt: &Path,
    output: &Path,
    locale: Locale,
    observer: Option<Observer>,
    cancel: Option<Arc<AtomicBool>>,
) -> Result<Value, Box<dyn Error>> {
    credentials.validate()?;
    let runtime = operation_runtime(credentials, observer, cancel);
    telegram::with_desktop_runtime(runtime, || {
        recovery::catalogue_fetch(library, root, receipt, output, locale)
    })
}

#[expect(
    clippy::too_many_arguments,
    reason = "Desktop operation inputs are explicit"
)]
pub fn restore(
    library: &Path,
    root: &Path,
    credentials: &Credentials,
    package: &Path,
    destination: &Path,
    key: Option<&[u8; 32]>,
    locale: Locale,
    observer: Option<Observer>,
    cancel: Option<Arc<AtomicBool>>,
) -> Result<Value, Box<dyn Error>> {
    credentials.validate()?;
    let runtime = operation_runtime(credentials, observer, cancel);
    telegram::with_desktop_runtime(runtime, || {
        recovery::restore_with_key(library, root, package, destination, key, locale)
    })
}

#[expect(
    clippy::too_many_arguments,
    reason = "Desktop operation inputs are explicit"
)]
pub fn check_admin(
    library: &Path,
    root: &Path,
    credentials: &Credentials,
    chat: i64,
    user_id: i64,
    locale: Locale,
    observer: Option<Observer>,
    cancel: Option<Arc<AtomicBool>>,
) -> Result<Value, Box<dyn Error>> {
    credentials.validate()?;
    let runtime = operation_runtime(credentials, observer, cancel);
    telegram::with_desktop_runtime(runtime, || {
        telegram::check_space_admin(library, root, chat, user_id, locale)
    })
}

pub fn scan_imports(
    library: &Path,
    root: &Path,
    credentials: &Credentials,
    request: &telegram::ImportRequest,
    locale: Locale,
    observer: Option<Observer>,
    cancel: Option<Arc<AtomicBool>>,
) -> Result<Value, Box<dyn Error>> {
    credentials.validate()?;
    let runtime = operation_runtime(credentials, observer, cancel);
    telegram::with_desktop_runtime(runtime, || {
        telegram::scan_imports(library, root, request, locale)
    })
}

#[expect(
    clippy::too_many_arguments,
    reason = "Desktop operation inputs are explicit"
)]
pub fn download_imported(
    library: &Path,
    root: &Path,
    credentials: &Credentials,
    id: i64,
    destination: &Path,
    locale: Locale,
    observer: Option<Observer>,
    cancel: Option<Arc<AtomicBool>>,
) -> Result<Value, Box<dyn Error>> {
    credentials.validate()?;
    let runtime = operation_runtime(credentials, observer, cancel);
    telegram::with_desktop_runtime(runtime, || {
        telegram::download_imported(library, root, id, destination, locale)
    })
}

#[expect(
    clippy::too_many_arguments,
    reason = "Desktop operation inputs are explicit"
)]
pub fn run_sync(
    library: &Path,
    root: &Path,
    credentials: &Credentials,
    profile_id: i64,
    force_mass_delete: bool,
    part_size: u64,
    key: Option<&[u8; 32]>,
    locale: Locale,
    observer: Option<Observer>,
    cancel: Option<Arc<AtomicBool>>,
) -> Result<Value, Box<dyn Error>> {
    credentials.validate()?;
    let runtime = operation_runtime(credentials, observer, cancel);
    telegram::with_desktop_runtime(runtime, || {
        crate::sync::run_profile(
            library,
            root,
            profile_id,
            force_mass_delete,
            part_size,
            key,
            locale,
        )
    })
}

/// Execute a download/re-upload migration bundle (plaintext or encrypted)
/// into the active target space through the shared desktop runtime.
#[expect(
    clippy::too_many_arguments,
    reason = "Desktop operation inputs are explicit"
)]
pub fn run_migration(
    library: &Path,
    root: &Path,
    credentials: &Credentials,
    bundle: &Path,
    part_size: u64,
    key: Option<&[u8; 32]>,
    locale: Locale,
    observer: Option<Observer>,
    cancel: Option<Arc<AtomicBool>>,
) -> Result<Value, Box<dyn Error>> {
    credentials.validate()?;
    let encrypted = crate::migration::manifest_encrypted(bundle)?;
    let bundle_key = if encrypted {
        Some(
            key.copied()
                .ok_or_else(|| crate::i18n::message("error.vault_locked"))?,
        )
    } else {
        None
    };
    let runtime = operation_runtime(credentials, observer, cancel);
    telegram::with_desktop_runtime(runtime, || {
        crate::migration::apply_with_keys(
            library,
            root,
            bundle_key.as_ref(),
            key,
            bundle,
            &root.join("telegram/space.json"),
            &root.join("telegram/catalogue.json"),
            &root.join("telegram/migration/receipts"),
            part_size,
            locale,
        )
    })
}

#[expect(
    clippy::too_many_arguments,
    reason = "Desktop operation inputs are explicit"
)]
pub fn pull_sync_snapshot(
    library: &Path,
    root: &Path,
    credentials: &Credentials,
    chat: i64,
    local_root: Option<&Path>,
    max_pages: u32,
    locale: Locale,
    observer: Option<Observer>,
    cancel: Option<Arc<AtomicBool>>,
) -> Result<Value, Box<dyn Error>> {
    credentials.validate()?;
    let runtime = operation_runtime(credentials, observer, cancel);
    telegram::with_desktop_runtime(runtime, || {
        crate::sync::snapshot_pull(library, root, chat, local_root, max_pages, locale)
    })
}

#[expect(
    clippy::too_many_arguments,
    reason = "Desktop operation inputs are explicit"
)]
pub fn takeover_space(
    library: &Path,
    root: &Path,
    credentials: &Credentials,
    source_space: &Path,
    receipt: &Path,
    locale: Locale,
    observer: Option<Observer>,
    cancel: Option<Arc<AtomicBool>>,
) -> Result<Value, Box<dyn Error>> {
    credentials.validate()?;
    let runtime = operation_runtime(credentials, observer, cancel);
    telegram::with_desktop_runtime(runtime, || {
        telegram::takeover_space(library, root, source_space, receipt, locale)
    })
}

pub fn run_snapshot_watch(
    library: &Path,
    root: &Path,
    credentials: &Credentials,
    watch_id: i64,
    locale: Locale,
    observer: Option<Observer>,
    cancel: Option<Arc<AtomicBool>>,
) -> Result<Value, Box<dyn Error>> {
    credentials.validate()?;
    let runtime = operation_runtime(credentials, observer, cancel);
    telegram::with_desktop_runtime(runtime, || {
        crate::sync::snapshot_watch_run(library, root, watch_id, locale)
    })
}

pub fn run_audit_schedule(
    library: &Path,
    root: &Path,
    credentials: &Credentials,
    schedule_id: i64,
    locale: Locale,
    observer: Option<Observer>,
    cancel: Option<Arc<AtomicBool>>,
) -> Result<Value, Box<dyn Error>> {
    credentials.validate()?;
    let runtime = operation_runtime(credentials, observer, cancel);
    telegram::with_desktop_runtime(runtime, || {
        crate::audit::run_schedule(library, root, schedule_id, locale)
    })
}

pub fn remote_range(
    library: &Path,
    root: &Path,
    credentials: &Credentials,
    request: RemoteRangeRequest<'_>,
    locale: Locale,
    observer: Option<Observer>,
    cancel: Option<Arc<AtomicBool>>,
) -> Result<RemoteRange, Box<dyn Error>> {
    credentials.validate()?;
    let runtime = operation_runtime(credentials, observer, cancel);
    telegram::with_desktop_runtime(runtime, || {
        telegram::remote_range(library, root, request, locale)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn encrypted_migration_bundle_requires_unlocked_vault_key()
    -> Result<(), Box<dyn std::error::Error>> {
        let directory = tempfile::tempdir()?;
        let root = directory.path().join("root");
        let bundle = directory.path().join("bundle");
        fs::create_dir_all(&bundle)?;
        fs::write(
            bundle.join("migration.json"),
            serde_json::json!({
                "format": "tele-drive-migration",
                "version": 1,
                "source_account_id": "111",
                "target_account_id": "222",
                "encrypted": true,
                "path": "download_reupload"
            })
            .to_string(),
        )?;
        let credentials = Credentials {
            api_id: 1,
            api_hash: "a".repeat(32),
            passphrase: "test passphrase".into(),
        };
        let error = match run_migration(
            &root,
            &root,
            &credentials,
            &bundle,
            1024,
            None,
            Locale::En,
            None,
            None,
        ) {
            Err(error) => error,
            Ok(_) => {
                return Err(std::io::Error::other(
                    "encrypted migration bundle must require an unlocked vault key",
                )
                .into());
            }
        };
        assert!(error.to_string().contains("vault is locked"));
        Ok(())
    }
}
