//! Cache policy persistence and completed-upload staging cleanup.
//!
//! Disposable download-cache pruning itself lives in `tele_drive_core::cache`
//! so the CLI, desktop shell and mount adapter share one implementation.

use crate::i18n::message;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    error::Error,
    fs::{self, OpenOptions},
    path::Path,
    time::SystemTime,
};

/// How single-file uploads obtain the bytes sent to Telegram.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, clap::ValueEnum)]
#[serde(rename_all = "snake_case")]
pub enum UploadMode {
    /// Copy the source into an immutable staging file before uploading.
    #[default]
    Staged,
    /// Read the source directly, verifying its digest before and after upload.
    Direct,
}

impl UploadMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Staged => "staged",
            Self::Direct => "direct",
        }
    }
}

#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Policy {
    pub download_budget_bytes: Option<u64>,
    pub tdlib_budget_bytes: Option<u64>,
    pub upload_staging_max_age_seconds: Option<u64>,
    pub upload_staging_budget_bytes: Option<u64>,
    pub trash_max_age_seconds: Option<u64>,
    pub trash_max_bytes: Option<u64>,
    pub history_keep_versions: Option<u64>,
    #[serde(default)]
    pub refresh_recovery_package: bool,
    #[serde(default)]
    pub upload_mode: UploadMode,
}

const MAX_BUDGET_BYTES: u64 = 9_007_199_254_740_991;
const MAX_AGE_SECONDS: u64 = 31_536_000;

fn valid(policy: &Policy) -> bool {
    !policy
        .download_budget_bytes
        .is_some_and(|bytes| bytes > MAX_BUDGET_BYTES)
        && !policy
            .tdlib_budget_bytes
            .is_some_and(|bytes| bytes > MAX_BUDGET_BYTES)
        && !policy
            .upload_staging_budget_bytes
            .is_some_and(|bytes| bytes > MAX_BUDGET_BYTES)
        && !policy
            .trash_max_bytes
            .is_some_and(|bytes| bytes > MAX_BUDGET_BYTES)
        && !policy
            .upload_staging_max_age_seconds
            .is_some_and(|seconds| seconds > MAX_AGE_SECONDS)
        && !policy
            .trash_max_age_seconds
            .is_some_and(|seconds| seconds > MAX_AGE_SECONDS)
        && !policy
            .history_keep_versions
            .is_some_and(|keep| keep == 0 || keep > 100_000)
}

pub fn policy(root: &Path) -> Result<Policy, Box<dyn Error>> {
    match fs::read(root.join("cache-policy.json")) {
        Ok(bytes) => {
            let policy: Policy = serde_json::from_slice(&bytes)?;
            if !valid(&policy) {
                return Err(message("error.invalid").into());
            }
            Ok(policy)
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Policy::default()),
        Err(error) => Err(error.into()),
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "Cache policy CLI flags are explicit and persisted together"
)]
pub fn configure(
    root: &Path,
    downloads: Option<u64>,
    tdlib: Option<u64>,
    staging_age: Option<u64>,
    staging_budget: Option<u64>,
    trash_age: Option<u64>,
    trash_bytes: Option<u64>,
    history_keep_versions: Option<u64>,
    refresh_recovery_package: bool,
    upload_mode: Option<UploadMode>,
) -> Result<Value, Box<dyn Error>> {
    let previous_upload_mode = policy(root)
        .map(|policy| policy.upload_mode)
        .unwrap_or_default();
    let policy = Policy {
        download_budget_bytes: downloads,
        tdlib_budget_bytes: tdlib,
        upload_staging_max_age_seconds: staging_age,
        upload_staging_budget_bytes: staging_budget,
        trash_max_age_seconds: trash_age,
        trash_max_bytes: trash_bytes,
        history_keep_versions,
        refresh_recovery_package,
        upload_mode: upload_mode.unwrap_or(previous_upload_mode),
    };
    if !valid(&policy) {
        return Err(message("error.invalid").into());
    }
    fs::create_dir_all(root)?;
    let value = serde_json::to_value(policy)?;
    crate::telegram::save_metadata(&root.join("cache-policy.json"), &value)?;
    Ok(value)
}

/// Update only the upload mode while preserving every other cache policy field.
pub fn set_upload_mode(root: &Path, mode: UploadMode) -> Result<Value, Box<dyn Error>> {
    let mut current = policy(root)?;
    current.upload_mode = mode;
    fs::create_dir_all(root)?;
    let value = serde_json::to_value(current)?;
    crate::telegram::save_metadata(&root.join("cache-policy.json"), &value)?;
    Ok(value)
}

/// Apply all configured maintenance policies to a repository and its caches.
pub fn maintain_all(
    root: &Path,
    engine: &mut tele_drive_core::Engine,
) -> Result<Value, Box<dyn Error>> {
    let policy = policy(root)?;
    let repository = engine.maintain(&tele_drive_core::MaintenancePolicy {
        upload_staging_max_age_seconds: policy.upload_staging_max_age_seconds,
        upload_staging_budget_bytes: policy.upload_staging_budget_bytes,
        trash_max_age_seconds: policy.trash_max_age_seconds,
        trash_max_bytes: policy.trash_max_bytes,
    })?;
    let history = match policy.history_keep_versions {
        Some(keep) => Some(json!({
            "keep_versions": keep,
            "removed_versions": engine.prune_remote_history(keep)?
        })),
        None => None,
    };
    let recovery_package = if policy.refresh_recovery_package {
        Some(crate::recovery::export_local_recovery_package(
            engine,
            &root.join("telegram/recovery-package.json"),
            true,
        )?)
    } else {
        None
    };
    let downloads = maintain(root, policy.download_budget_bytes)?;
    let multipart = match policy.upload_staging_max_age_seconds {
        Some(age) => prune_staging(root, age)?,
        None => Value::Null,
    };
    Ok(json!({
        "status": "maintained",
        "repository": repository,
        "history": history,
        "recovery_package": recovery_package,
        "downloads": downloads,
        "multipart_staging": multipart
    }))
}

pub fn maintain(root: &Path, budget: Option<u64>) -> Result<Value, Box<dyn Error>> {
    Ok(serde_json::to_value(tele_drive_core::cache::maintain(
        root, budget,
    )?)?)
}

pub fn prune_staging(root: &Path, max_age_seconds: u64) -> Result<Value, Box<dyn Error>> {
    let base = root.join("telegram/staging/multipart");
    if !base.exists() {
        return Ok(
            json!({"status":"pruned","removed_workspaces":0,"busy_workspaces":0,"removed_bytes":0}),
        );
    }
    if !fs::symlink_metadata(&base)?.file_type().is_dir() {
        return Err(message("error.integrity").into());
    }
    let cutoff = SystemTime::now()
        .checked_sub(std::time::Duration::from_secs(max_age_seconds))
        .unwrap_or(SystemTime::UNIX_EPOCH);
    let (mut removed_workspaces, mut busy_workspaces, mut removed_bytes) = (0, 0, 0_u64);
    for entry in fs::read_dir(&base)? {
        let entry = entry?;
        let workspace = entry.path();
        let metadata = fs::symlink_metadata(&workspace)?;
        if !metadata.file_type().is_dir() || metadata.modified()? > cutoff {
            continue;
        }
        let operation = entry.file_name().to_string_lossy().to_string();
        if operation.len() != 64 || !operation.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            continue;
        }
        let marker = workspace.join(".tele-drive-complete");
        let marker_value: Value = match fs::symlink_metadata(&marker) {
            Ok(metadata) if metadata.file_type().is_file() => {
                serde_json::from_slice(&fs::read(&marker)?)?
            }
            _ => continue,
        };
        if marker_value["version"] != 1
            || marker_value["operation_id"] != operation
            || marker_value["manifest_message_id"]
                .as_str()
                .is_none_or(str::is_empty)
            || marker_value["manifest_sha256"].as_str().is_none_or(|hash| {
                hash.len() != 64 || !hash.bytes().all(|byte| byte.is_ascii_hexdigit())
            })
        {
            continue;
        }
        let lock_path = base.join(format!("{operation}.lock"));
        if fs::symlink_metadata(&lock_path).is_ok_and(|metadata| !metadata.file_type().is_file()) {
            busy_workspaces += 1;
            continue;
        }
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(lock_path)?;
        if lock.try_lock().is_err() {
            busy_workspaces += 1;
            continue;
        }
        let mut bytes = 0_u64;
        let mut valid = true;
        for file in fs::read_dir(&workspace)? {
            let file = file?;
            let file_name = file.file_name().to_string_lossy().to_string();
            let metadata = fs::symlink_metadata(file.path())?;
            let known = file_name == ".tele-drive-complete"
                || file_name == "manifest.json"
                || (file_name.len() == "part-000000.bin".len()
                    && file_name.starts_with("part-")
                    && file_name.ends_with(".bin")
                    && file_name[5..file_name.len() - 4]
                        .bytes()
                        .all(|byte| byte.is_ascii_digit()));
            if !known || !metadata.file_type().is_file() {
                valid = false;
                break;
            }
            bytes = bytes.saturating_add(metadata.len());
        }
        if !valid {
            drop(lock);
            continue;
        }
        fs::remove_dir_all(&workspace)?;
        removed_workspaces += 1;
        removed_bytes = removed_bytes.saturating_add(bytes);
    }
    Ok(
        json!({"status":"pruned","removed_workspaces":removed_workspaces,"busy_workspaces":busy_workspaces,"removed_bytes":removed_bytes}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn upload_mode_defaults_to_staged_and_can_switch_without_losing_policy()
    -> Result<(), Box<dyn Error>> {
        let directory = tempfile::tempdir()?;
        let root = directory.path();
        assert_eq!(policy(root)?.upload_mode, UploadMode::Staged);
        configure(
            root,
            Some(1024),
            None,
            None,
            None,
            None,
            None,
            Some(3),
            false,
            None,
        )?;
        let switched = set_upload_mode(root, UploadMode::Direct)?;
        assert_eq!(switched["upload_mode"], "direct");
        let loaded = policy(root)?;
        assert_eq!(loaded.upload_mode, UploadMode::Direct);
        assert_eq!(loaded.download_budget_bytes, Some(1024));
        assert_eq!(loaded.history_keep_versions, Some(3));
        configure(
            root,
            Some(2048),
            None,
            None,
            None,
            None,
            None,
            None,
            false,
            None,
        )?;
        assert_eq!(policy(root)?.upload_mode, UploadMode::Direct);
        configure(
            root,
            Some(2048),
            None,
            None,
            None,
            None,
            None,
            None,
            false,
            Some(UploadMode::Staged),
        )?;
        assert_eq!(policy(root)?.upload_mode, UploadMode::Staged);
        Ok(())
    }

    #[test]
    fn staging_prune_requires_completion_marker_and_respects_active_lock()
    -> Result<(), Box<dyn Error>> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let base = root.join("telegram/staging/multipart");
        let pending = base.join("pending");
        let operation = "a".repeat(64);
        let complete = base.join(&operation);
        let busy_operation = "b".repeat(64);
        let busy = base.join(&busy_operation);
        fs::create_dir_all(&pending)?;
        fs::write(pending.join("part.bin"), b"staged")?;
        for path in [&complete, &busy] {
            fs::create_dir_all(path)?;
            fs::write(path.join("part-000000.bin"), b"staged")?;
        }
        let marker = json!({"version":1,"operation_id":operation,"manifest_message_id":"123","manifest_sha256":"a".repeat(64)});
        fs::write(
            complete.join(".tele-drive-complete"),
            serde_json::to_vec(&marker)?,
        )?;
        let mut busy_marker = marker.clone();
        busy_marker["operation_id"] = busy_operation.clone().into();
        fs::write(
            busy.join(".tele-drive-complete"),
            serde_json::to_vec(&busy_marker)?,
        )?;
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(base.join(format!("{busy_operation}.lock")))?;
        lock.try_lock()?;
        let report = prune_staging(root, 0)?;
        assert_eq!(report["removed_workspaces"], 1);
        assert_eq!(report["busy_workspaces"], 1);
        assert!(pending.exists());
        assert!(busy.exists());
        assert!(!complete.exists());
        Ok(())
    }
}
