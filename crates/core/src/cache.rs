//! Disposable download-cache inspection and budgeting.
//!
//! The desktop application, CLI and mount adapters share this module so a
//! workspace is pruned with the same lock, name and size rules everywhere.
//! Upload staging, local content blobs and unknown files are never touched.

use std::{
    fs::{self, OpenOptions},
    path::Path,
    time::SystemTime,
};

use serde::Serialize;

use crate::{Error, Result};

/// Point-in-time report of disposable download-cache usage.
#[derive(Debug, Clone, Serialize)]
pub struct CacheReport {
    /// `inspected` when no budget was supplied, `maintained` otherwise.
    pub status: &'static str,
    /// Bytes observed before any removal.
    pub bytes_before: u64,
    /// Bytes observed after removal, or the inspected total.
    pub bytes: u64,
    /// Logical bytes actually removed by this call.
    pub removed_bytes: u64,
    /// Workspaces skipped because another process holds their lock.
    pub busy_workspaces: u64,
    /// Requested budget, when one was supplied.
    pub budget_bytes: Option<u64>,
    /// Whether the observed total fits the requested budget.
    pub budget_met: Option<bool>,
}

/// Inspect or prune the disposable application download cache.
///
/// Workspaces are pruned oldest-first until the observed total fits `budget`.
/// Only `manifest.json` and `part-NNNNNN.bin` files inside 64-character
/// hexadecimal workspace directories are removed; every other file and
/// directory is preserved. A workspace whose `state.lock` is held elsewhere is
/// reported as busy and left untouched.
pub fn maintain(root: &Path, budget: Option<u64>) -> Result<CacheReport> {
    let base = root.join("telegram/downloads");
    if !base.exists() {
        return Ok(report(budget, 0, 0, 0, 0));
    }
    if !fs::symlink_metadata(&base)?.file_type().is_dir() {
        return Err(Error::Integrity(
            "download cache path is not a directory".into(),
        ));
    }
    let mut workspaces = Vec::new();
    let mut total = 0_u64;
    for directory in fs::read_dir(&base)? {
        let directory = directory?;
        let metadata = fs::symlink_metadata(directory.path())?;
        let name = directory.file_name();
        let name = name.to_string_lossy();
        if !metadata.file_type().is_dir()
            || name.len() != 64
            || !name.bytes().all(|byte| byte.is_ascii_hexdigit())
        {
            continue;
        }
        let mut files = Vec::new();
        let mut modified = SystemTime::UNIX_EPOCH;
        for file in fs::read_dir(directory.path())? {
            let file = file?;
            let name = file.file_name();
            let name = name.to_string_lossy();
            let known = name == "manifest.json"
                || (name.len() == "part-000000.bin".len()
                    && name.starts_with("part-")
                    && name.ends_with(".bin")
                    && name[5..name.len() - 4]
                        .bytes()
                        .all(|byte| byte.is_ascii_digit()));
            let metadata = match fs::symlink_metadata(file.path()) {
                Ok(metadata) => metadata,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => return Err(error.into()),
            };
            if !known || !metadata.file_type().is_file() {
                continue;
            }
            total = total
                .checked_add(metadata.len())
                .ok_or_else(|| Error::Integrity("download cache size overflow".into()))?;
            modified = modified.max(metadata.modified()?);
            files.push(file.path());
        }
        workspaces.push((modified, directory.path(), files));
    }
    workspaces.sort_by_key(|(modified, _, _)| *modified);
    let before = total;
    let mut removed = 0_u64;
    let mut busy = 0_u64;
    if let Some(budget) = budget {
        for (_, directory, files) in workspaces {
            if total <= budget {
                break;
            }
            let lock_path = directory.join("state.lock");
            if fs::symlink_metadata(&lock_path)
                .is_ok_and(|metadata| !metadata.file_type().is_file())
            {
                busy += 1;
                continue;
            }
            let lock = OpenOptions::new()
                .create(true)
                .truncate(false)
                .read(true)
                .write(true)
                .open(lock_path)?;
            if lock.try_lock().is_err() {
                busy += 1;
                continue;
            }
            for path in files {
                let metadata = match fs::symlink_metadata(&path) {
                    Ok(metadata) => metadata,
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                    Err(error) => return Err(error.into()),
                };
                if !metadata.file_type().is_file() {
                    continue;
                }
                fs::remove_file(path)?;
                removed = removed.saturating_add(metadata.len());
                total = total.saturating_sub(metadata.len());
            }
        }
    }
    // A downloader can add or remove files while the initial inventory is
    // collected. Re-observe after pruning instead of presenting subtraction as
    // the current cache size. This remains a point-in-time observation.
    if budget.is_some() {
        total = maintain(root, None)?.bytes;
    }
    Ok(report(budget, before, total, removed, busy))
}

fn report(
    budget: Option<u64>,
    bytes_before: u64,
    bytes: u64,
    removed_bytes: u64,
    busy_workspaces: u64,
) -> CacheReport {
    CacheReport {
        status: if budget.is_some() {
            "maintained"
        } else {
            "inspected"
        },
        bytes_before,
        bytes,
        removed_bytes,
        busy_workspaces,
        budget_bytes: budget,
        budget_met: budget.map(|budget| bytes <= budget),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pruning_respects_workspace_locks_and_preserves_unknown_files()
    -> std::result::Result<(), Box<dyn std::error::Error>> {
        let directory = tempfile::tempdir()?;
        let root = directory.path();
        let workspace = root.join("telegram/downloads").join("a".repeat(64));
        fs::create_dir_all(&workspace)?;
        fs::write(workspace.join("part-000000.bin"), b"cached")?;
        fs::write(workspace.join("manifest.json"), b"manifest")?;
        fs::write(workspace.join("unknown.txt"), b"keep")?;
        for name in [
            "part-.bin",
            "part-1.bin",
            "part-1234567.bin",
            "part-中文.bin",
        ] {
            fs::write(workspace.join(name), b"keep")?;
        }
        let staging = root.join("telegram/staging");
        fs::create_dir_all(&staging)?;
        fs::write(staging.join("pending.bin"), b"pending")?;
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(workspace.join("state.lock"))?;
        lock.try_lock()?;
        let busy = maintain(root, Some(0))?;
        assert_eq!(busy.busy_workspaces, 1);
        assert_eq!(busy.removed_bytes, 0);
        assert!(workspace.join("part-000000.bin").exists());
        drop(lock);
        let pruned = maintain(root, Some(0))?;
        assert_eq!(pruned.removed_bytes, 14);
        assert!(pruned.budget_met == Some(true));
        assert!(workspace.join("unknown.txt").exists());
        for name in [
            "part-.bin",
            "part-1.bin",
            "part-1234567.bin",
            "part-中文.bin",
        ] {
            assert_eq!(fs::read(workspace.join(name))?, b"keep");
        }
        assert!(staging.join("pending.bin").exists());
        Ok(())
    }

    #[test]
    fn inspection_reports_usage_without_removing_anything()
    -> std::result::Result<(), Box<dyn std::error::Error>> {
        let directory = tempfile::tempdir()?;
        let root = directory.path();
        let workspace = root.join("telegram/downloads").join("b".repeat(64));
        fs::create_dir_all(&workspace)?;
        fs::write(workspace.join("part-000000.bin"), b"abcdefgh")?;
        let inspected = maintain(root, None)?;
        assert_eq!(inspected.status, "inspected");
        assert_eq!(inspected.bytes, 8);
        assert_eq!(inspected.removed_bytes, 0);
        assert_eq!(inspected.budget_met, None);
        assert!(workspace.join("part-000000.bin").exists());
        Ok(())
    }
}
