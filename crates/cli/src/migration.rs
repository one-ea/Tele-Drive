//! CLI account-migration planning, journaling and resumable download/re-upload.
//!
//! Path selection always follows takeover -> server-side copy -> download and
//! re-upload. The fallback executor verifies the independent bundle, restores
//! it into the target repository, uploads each file through the existing
//! verified multipart/catalogue path, and records source/target mappings.

use std::{error::Error, fs, path::Path};

use serde_json::{Value, json};
use tele_drive_core::{
    Engine, MigrationItemInput, MigrationItemStatus, MigrationJob, MigrationJobInput,
    MigrationJobStatus, MigrationPath,
};

use crate::{
    i18n::{Locale, message},
    recovery,
};

fn sha256_file(path: &Path) -> Result<String, Box<dyn Error>> {
    use sha2::{Digest, Sha256};
    use std::io::Read;
    let mut file = fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = [0_u8; 65536];
    loop {
        let count = file.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        hasher.update(&buffer[..count]);
    }
    Ok(hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
}

fn read_receipt(path: &Path) -> Result<Value, Box<dyn Error>> {
    let value: Value = serde_json::from_slice(&fs::read(path)?)?;
    if value["version"] != 1
        || value["kind"] != "tele-drive-space"
        || value["status"] != "ready"
        || value["operation_id"]
            .as_str()
            .is_none_or(|id| id.len() != 64 || !id.bytes().all(|byte| byte.is_ascii_hexdigit()))
        || value["chat_id"]
            .as_str()
            .and_then(|id| id.parse::<i64>().ok())
            .is_none_or(|id| id >= 0)
        || value["account_id"]
            .as_str()
            .and_then(|id| id.parse::<i64>().ok())
            .is_none_or(|id| id <= 0)
    {
        return Err(message("error.receipt").into());
    }
    Ok(value)
}

/// Read a ready space receipt's stable operation and chat identifiers.
pub fn space_identity(path: &Path) -> Result<(String, String), Box<dyn Error>> {
    let receipt = read_receipt(path)?;
    Ok((
        receipt["operation_id"]
            .as_str()
            .ok_or_else(|| message("error.receipt"))?
            .to_string(),
        receipt["chat_id"]
            .as_str()
            .ok_or_else(|| message("error.receipt"))?
            .to_string(),
    ))
}

fn space_account_id(path: &Path) -> Result<String, Box<dyn Error>> {
    Ok(read_receipt(path)?["account_id"]
        .as_str()
        .ok_or_else(|| message("error.receipt"))?
        .to_string())
}

type UploadedMapping = (u64, Option<String>, Option<String>);

struct BundleFile {
    path: String,
    backup_name: String,
    sha256: String,
    size: u64,
}

fn path_json(path: MigrationPath) -> &'static str {
    path.as_str()
}

/// Report whether a migration bundle manifest marks its file payloads as encrypted.
pub fn manifest_encrypted(bundle: &Path) -> Result<bool, Box<dyn Error>> {
    let value: Value = serde_json::from_slice(&fs::read(bundle.join("migration.json"))?)?;
    Ok(value["encrypted"].as_bool().unwrap_or(false))
}

/// Parse the CLI migration path names.
pub fn parse_path(value: &str) -> Result<MigrationPath, Box<dyn Error>> {
    match value {
        "same-group" | "same_group_takeover" => Ok(MigrationPath::SameGroupTakeover),
        "server-copy" | "server_side_copy" => Ok(MigrationPath::ServerSideCopy),
        "download-reupload" | "download_reupload" => Ok(MigrationPath::DownloadReupload),
        _ => Err(message("error.invalid").into()),
    }
}

/// Export a migration bundle whose file payloads are encrypted with the vault
/// master key.
#[expect(
    clippy::too_many_arguments,
    reason = "Encrypted migration export mirrors the CLI bundle metadata"
)]
pub fn export_encrypted(
    root: &Path,
    key: &Path,
    chunk_size: u32,
    output: &Path,
    source_account: &str,
    target_account: &str,
    path: MigrationPath,
    source_space: Option<&Path>,
    target_space: Option<&Path>,
) -> Result<Value, Box<dyn Error>> {
    let master = crate::crypto::master_key(key)?;
    let source_space_id = source_space
        .map(space_identity)
        .transpose()?
        .map(|(operation_id, _)| operation_id);
    let target_space_id = target_space
        .map(space_identity)
        .transpose()?
        .map(|(operation_id, _)| operation_id);
    let mut engine = Engine::open(root)?;
    let report = engine.export_encrypted_migration_bundle_with_options(
        output,
        source_account,
        target_account,
        &tele_drive_core::backup::MigrationBundleOptions {
            path,
            source_space_id,
            target_space_id,
        },
        &master,
        chunk_size as usize,
    )?;
    Ok(serde_json::to_value(report)?)
}

/// Verify, decrypt and import an encrypted migration bundle.
pub fn import_encrypted(
    root: &Path,
    key: &Path,
    directory: &Path,
) -> Result<Value, Box<dyn Error>> {
    let master = crate::crypto::master_key(key)?;
    let mut engine = Engine::open(root)?;
    let report = engine.restore_encrypted_migration_bundle(directory, &master)?;
    Ok(serde_json::to_value(report)?)
}

/// Select the first feasible migration path and persist a planned job.
pub fn plan(
    root: &Path,
    source_account: &str,
    target_account: &str,
    source_space: Option<&Path>,
    target_space: Option<&Path>,
    server_copy_available: bool,
    bundle: Option<&Path>,
) -> Result<Value, Box<dyn Error>> {
    let source = source_space.map(read_receipt).transpose()?;
    let target = target_space.map(read_receipt).transpose()?;
    if let Some(source) = &source
        && source["account_id"] != source_account.trim()
    {
        return Err(message("error.receipt_account").into());
    }
    if let Some(target) = &target
        && target["account_id"] != target_account.trim()
    {
        return Err(message("error.receipt_account").into());
    }
    let takeover_available =
        source
            .as_ref()
            .zip(target.as_ref())
            .is_some_and(|(source, target)| {
                source["chat_id"] == target["chat_id"]
                    && source["operation_id"] == target["operation_id"]
            });
    let path = MigrationPath::select(takeover_available, server_copy_available);
    let input = MigrationJobInput {
        source_account_id: source_account.to_string(),
        target_account_id: target_account.to_string(),
        path,
        source_space_id: source
            .as_ref()
            .and_then(|value| value["operation_id"].as_str())
            .map(str::to_string),
        source_chat_id: source
            .as_ref()
            .and_then(|value| value["chat_id"].as_str())
            .map(str::to_string),
        target_space_id: target
            .as_ref()
            .and_then(|value| value["operation_id"].as_str())
            .map(str::to_string),
        target_chat_id: target
            .as_ref()
            .and_then(|value| value["chat_id"].as_str())
            .map(str::to_string),
        bundle_path: bundle.map(|path| path.display().to_string()),
    };
    let mut engine = Engine::open(root)?;
    let job = engine.create_migration_job(&input)?;
    Ok(json!({
        "status": "planned",
        "job": job,
        "path": path_json(path),
        "capabilities": {
            "same_group_takeover": takeover_available,
            "server_side_copy": server_copy_available,
            "download_reupload": true
        },
        "selection_order": ["same_group_takeover", "server_side_copy", "download_reupload"]
    }))
}

/// List persisted migration jobs with aggregate progress.
pub fn jobs(root: &Path) -> Result<Value, Box<dyn Error>> {
    let engine = Engine::open(root)?;
    let mut result = Vec::new();
    for job in engine.migration_jobs()? {
        let summary = engine.migration_summary(job.id)?;
        result.push(json!({"job": job, "summary": summary}));
    }
    Ok(Value::Array(result))
}

/// Inspect one migration job, its items and progress summary.
pub fn status(root: &Path, job_id: i64) -> Result<Value, Box<dyn Error>> {
    let engine = Engine::open(root)?;
    let job = engine.migration_job(job_id)?;
    let items = engine.migration_items(job_id)?;
    let summary = engine.migration_summary(job_id)?;
    Ok(json!({"job": job, "items": items, "summary": summary}))
}

fn find_or_create_job(
    engine: &mut Engine,
    source_account: &str,
    target_account: &str,
    bundle: &Path,
) -> Result<MigrationJob, Box<dyn Error>> {
    let bundle_text = bundle.display().to_string();
    if let Some(job) = engine.migration_jobs()?.into_iter().find(|job| {
        job.source_account_id == source_account
            && job.target_account_id == target_account
            && job.path == MigrationPath::DownloadReupload
            && job.bundle_path.as_deref() == Some(bundle_text.as_str())
    }) {
        return Ok(job);
    }
    Ok(engine.create_migration_job(&MigrationJobInput {
        source_account_id: source_account.to_string(),
        target_account_id: target_account.to_string(),
        path: MigrationPath::DownloadReupload,
        source_space_id: None,
        source_chat_id: None,
        target_space_id: None,
        target_chat_id: None,
        bundle_path: Some(bundle_text),
    })?)
}

/// Restore a migration bundle into the target repository and upload each
/// verified file to the target space, preserving resumable source/target
/// mappings in the migration journal. The source bundle is never modified.
#[expect(
    clippy::too_many_arguments,
    reason = "Migration executor inputs are explicit and share CLI entry points"
)]
pub fn apply(
    library: &Path,
    root: &Path,
    bundle: &Path,
    space: &Path,
    catalogue: &Path,
    receipts: &Path,
    part_size: u64,
    locale: Locale,
) -> Result<Value, Box<dyn Error>> {
    apply_internal(
        library, root, bundle, space, catalogue, receipts, part_size, locale, None, None,
    )
}

/// Execute a migration bundle with explicit in-memory keys.
///
/// `bundle_key` must be `Some` only for encrypted bundles. `session_key`
/// supplies an unlocked desktop vault key for target upload encryption;
/// CLI callers pass `None` to resolve `TELE_DRIVE_VAULT_PASSPHRASE`.
#[expect(
    clippy::too_many_arguments,
    reason = "Migration executor inputs are explicit and share CLI entry points"
)]
pub fn apply_with_keys(
    library: &Path,
    root: &Path,
    bundle_key: Option<&[u8; 32]>,
    session_key: Option<&[u8; 32]>,
    bundle: &Path,
    space: &Path,
    catalogue: &Path,
    receipts: &Path,
    part_size: u64,
    locale: Locale,
) -> Result<Value, Box<dyn Error>> {
    apply_internal(
        library,
        root,
        bundle,
        space,
        catalogue,
        receipts,
        part_size,
        locale,
        bundle_key,
        session_key,
    )
}

/// Execute an encrypted migration bundle after decrypting and verifying each
/// payload before upload.
#[expect(
    clippy::too_many_arguments,
    reason = "Encrypted migration executor mirrors the plaintext entry point"
)]
pub fn apply_encrypted(
    library: &Path,
    root: &Path,
    key: &Path,
    bundle: &Path,
    space: &Path,
    catalogue: &Path,
    receipts: &Path,
    part_size: u64,
    locale: Locale,
) -> Result<Value, Box<dyn Error>> {
    let master = crate::crypto::master_key(key)?;
    apply_with_keys(
        library,
        root,
        Some(&master),
        Some(&master),
        bundle,
        space,
        catalogue,
        receipts,
        part_size,
        locale,
    )
}

#[expect(
    clippy::too_many_arguments,
    reason = "Migration executor inputs are explicit and share CLI entry points"
)]
fn apply_internal(
    library: &Path,
    root: &Path,
    bundle: &Path,
    space: &Path,
    catalogue: &Path,
    receipts: &Path,
    part_size: u64,
    locale: Locale,
    key: Option<&[u8; 32]>,
    session_key: Option<&[u8; 32]>,
) -> Result<Value, Box<dyn Error>> {
    if part_size == 0 {
        return Err(message("error.multipart_size").into());
    }
    let manifest_path = bundle.join("migration.json");
    let migration: Value = serde_json::from_slice(&fs::read(&manifest_path)?)?;
    let manifest_encrypted = migration["encrypted"].as_bool().unwrap_or(false);
    if migration["format"] != "tele-drive-migration"
        || migration["version"] != 1
        || migration["path"]
            .as_str()
            .is_some_and(|path| path != "download_reupload")
        || manifest_encrypted != key.is_some()
    {
        return Err(message("error.recovery_package").into());
    }
    let files: Vec<BundleFile> = if key.is_some() {
        tele_drive_core::backup::load_encrypted_content_backup_manifest(bundle)?
            .files
            .into_iter()
            .map(|file| BundleFile {
                path: file.path,
                backup_name: file.backup_name,
                sha256: file.sha256,
                size: file.size,
            })
            .collect()
    } else {
        tele_drive_core::backup::load_content_backup_manifest(bundle)?
            .files
            .into_iter()
            .map(|file| BundleFile {
                path: file.path,
                backup_name: file.backup_name,
                sha256: file.sha256,
                size: file.size,
            })
            .collect()
    };
    let source_account = migration["source_account_id"]
        .as_str()
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| message("error.recovery_package"))?;
    let target_account = migration["target_account_id"]
        .as_str()
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| message("error.recovery_package"))?;
    let target_space_account = space_account_id(space)?;
    if target_space_account != target_account {
        return Err(message("error.receipt_account").into());
    }
    if let Some(target_space_id) = migration["target_space_id"].as_str()
        && !target_space_id.is_empty()
        && target_space_id != space_identity(space)?.0
    {
        return Err(message("error.receipt_mismatch").into());
    }
    let mut engine = Engine::open(root)?;
    let restored = if let Some(key) = key {
        engine.restore_encrypted_migration_bundle(bundle, key)?
    } else {
        engine.restore_migration_bundle(bundle)?
    };
    let job = find_or_create_job(&mut engine, source_account, target_account, bundle)?;
    if job.status == MigrationJobStatus::Completed {
        return Ok(json!({
            "status": "completed",
            "job": job,
            "restore": restored.restore,
            "encrypted": manifest_encrypted,
            "summary": engine.migration_summary(job.id)?,
            "items": engine.migration_items(job.id)?
        }));
    }
    engine.set_migration_job_status(job.id, MigrationJobStatus::Running, None)?;
    let job_id = job.id;
    let restored_report = restored.restore;
    drop(engine);
    fs::create_dir_all(receipts)?;
    let mut failed = 0_u64;
    let mut verified = 0_u64;
    let mut last_error = None;
    for (index, file) in files.iter().enumerate() {
        let existing = {
            let engine = Engine::open(root)?;
            engine
                .migration_items(job_id)?
                .into_iter()
                .find(|item| item.source_path == file.path)
        };
        if existing
            .as_ref()
            .is_some_and(|item| item.status == MigrationItemStatus::Verified)
        {
            verified += 1;
            continue;
        }
        let receipt_path = receipts.join(format!("migration-{job_id}-{index:06}.json"));
        let encrypted_source = bundle.join(&file.backup_name);
        let result = (|| -> Result<UploadedMapping, Box<dyn Error>> {
            let temporary;
            let source_path = if let Some(key) = key {
                temporary = tempfile::tempdir_in(receipts)?;
                let plain = temporary.path().join("migration-source.bin");
                tele_drive_core::crypto::decrypt_file(key, &encrypted_source, &plain)?;
                plain
            } else {
                encrypted_source.clone()
            };
            let actual = sha256_file(&source_path)?;
            if actual != file.sha256.to_ascii_lowercase() {
                return Err(message("error.integrity").into());
            }
            let encryption = if let Some(session_key) = session_key {
                crate::encryption::upload_encryption_with_key(root, Some(session_key))?
            } else {
                crate::encryption::upload_encryption(root)?
            };
            let report = recovery::store(
                library,
                root,
                recovery::StoreRequest {
                    space,
                    catalogue,
                    path: &file.path,
                    receipt: &receipt_path,
                    source: &source_path,
                    part_size,
                    encryption: encryption.as_ref().map(|(key, chunk_size)| {
                        recovery::StoreEncryption {
                            key,
                            chunk_size: *chunk_size,
                        }
                    }),
                },
                locale,
            )?;
            let upload = &report["upload"];
            let chat_id = upload["chat_id"].as_str().map(str::to_string);
            let message_id = upload["manifest_message_id"].as_str().map(str::to_string);
            let version = report["registration"]["version"].as_u64();
            let uploaded_sha = if upload["encrypted"] == true {
                upload["plaintext_sha256"].as_str()
            } else {
                upload["manifest"]["file_sha256"].as_str()
            };
            if uploaded_sha != Some(file.sha256.as_str()) {
                return Err(message("error.integrity").into());
            }
            Ok((version.unwrap_or(1), chat_id, message_id))
        })();
        let mut engine = Engine::open(root)?;
        match result {
            Ok((version, chat_id, message_id)) => {
                engine.record_migration_item(
                    job_id,
                    &MigrationItemInput {
                        source_path: file.path.clone(),
                        target_path: file.path.clone(),
                        sha256: file.sha256.clone(),
                        size: file.size,
                        status: MigrationItemStatus::Verified,
                        target_chat_id: chat_id,
                        target_message_id: message_id,
                        target_version: Some(version),
                        receipt_path: Some(receipt_path.display().to_string()),
                        error: None,
                    },
                )?;
                verified += 1;
            }
            Err(error) => {
                failed += 1;
                let description = error.to_string();
                engine.record_migration_item(
                    job_id,
                    &MigrationItemInput {
                        source_path: file.path.clone(),
                        target_path: file.path.clone(),
                        sha256: file.sha256.clone(),
                        size: file.size,
                        status: MigrationItemStatus::Failed,
                        target_chat_id: None,
                        target_message_id: None,
                        target_version: None,
                        receipt_path: Some(receipt_path.display().to_string()),
                        error: Some(description.clone()),
                    },
                )?;
                last_error = Some(description);
            }
        }
    }
    let mut engine = Engine::open(root)?;
    let summary = engine.migration_summary(job_id)?;
    let status = if failed == 0 && summary.pending_items == 0 && summary.failed_items == 0 {
        MigrationJobStatus::Completed
    } else if verified > 0 {
        MigrationJobStatus::Partial
    } else {
        MigrationJobStatus::Failed
    };
    let job = engine.set_migration_job_status(job_id, status, last_error.as_deref())?;
    Ok(json!({
        "status": status.as_str(),
        "job": job,
        "restore": restored_report,
        "encrypted": manifest_encrypted,
        "summary": summary,
        "items": engine.migration_items(job_id)?,
        "error": last_error
    }))
}
