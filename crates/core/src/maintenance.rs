//! Repository maintenance: trash and staging retention plus orphan cleanup.
//!
//! Pending, dirty, uploading and failed staging entries are never removed by
//! automatic maintenance because they may hold the only copy of local edits.
//! Uploaded staging entries are pruned by age or budget only when they are not
//! referenced by a recycle-bin entry and do not overlay an immutable completed
//! file. Trash retention removes old or over-budget recycle-bin entries and
//! their staging backing files. Orphan task rows, chunk rows, staging files and
//! content-addressed blobs are removed after trash cleanup.

use super::*;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    time::{SystemTime, UNIX_EPOCH},
};

/// Retention and budget policy applied by [`Engine::maintain`].
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MaintenancePolicy {
    /// Remove uploaded staging entries older than this age in seconds.
    pub upload_staging_max_age_seconds: Option<u64>,
    /// Keep uploaded staging entries within this logical byte budget.
    pub upload_staging_budget_bytes: Option<u64>,
    /// Permanently remove recycle-bin entries older than this age in seconds.
    pub trash_max_age_seconds: Option<u64>,
    /// Keep recycle-bin entries within this logical byte budget.
    pub trash_max_bytes: Option<u64>,
}

/// Result of one repository maintenance pass.
#[derive(Debug, Clone, Serialize)]
pub struct MaintenanceReport {
    /// Always `maintained` for a completed pass.
    pub status: &'static str,
    /// Recycle-bin entries permanently removed by age or capacity limits.
    pub removed_trash_entries: u64,
    /// Staging backing-file bytes deleted with removed recycle-bin entries.
    pub removed_trash_staging_bytes: u64,
    /// Uploaded staging rows removed by age or capacity limits.
    pub removed_staging_entries: u64,
    /// Staging backing-file bytes deleted with removed staging rows.
    pub removed_staging_bytes: u64,
    /// Uploaded staging entries kept because they overlay completed files or
    /// are referenced by the recycle bin.
    pub skipped_staging_entries: u64,
    /// Orphan completed or cancelled task rows removed.
    pub garbage_collected_tasks: u64,
    /// Chunk rows removed with orphan tasks.
    pub garbage_collected_chunks: u64,
    /// Unreferenced content-addressed blobs removed.
    pub garbage_collected_blobs: u64,
    /// Bytes removed from the blob directory.
    pub garbage_collected_bytes: u64,
    /// Unreferenced files removed from the staging directory.
    pub orphan_staging_files: u64,
    /// Bytes removed from the staging directory as orphans.
    pub orphan_staging_bytes: u64,
    /// Unreferenced synchronization baseline content objects removed.
    pub garbage_collected_sync_bases: u64,
    /// Bytes removed from the synchronization baseline directory.
    pub garbage_collected_sync_base_bytes: u64,
}

fn now_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

fn is_hex_digest(name: &str) -> bool {
    name.len() == 64 && name.bytes().all(|byte| byte.is_ascii_hexdigit())
}

struct TrashCandidate {
    id: i64,
    staged_id: Option<i64>,
    size: u64,
    deleted_at: u64,
}

struct StagingCandidate {
    id: i64,
    size: u64,
    updated_at: u64,
    overlay: bool,
    in_trash: bool,
}

impl Engine {
    /// Apply retention, budget and orphan-cleanup rules to this repository.
    ///
    /// The repository lock must already be held by this engine. The operation
    /// is idempotent and never removes active, pending, dirty, uploading or
    /// failed staging entries.
    pub fn maintain(&mut self, policy: &MaintenancePolicy) -> Result<MaintenanceReport> {
        let now = now_seconds();
        let mut report = MaintenanceReport {
            status: "maintained",
            removed_trash_entries: 0,
            removed_trash_staging_bytes: 0,
            removed_staging_entries: 0,
            removed_staging_bytes: 0,
            skipped_staging_entries: 0,
            garbage_collected_tasks: 0,
            garbage_collected_chunks: 0,
            garbage_collected_blobs: 0,
            garbage_collected_bytes: 0,
            orphan_staging_files: 0,
            orphan_staging_bytes: 0,
            garbage_collected_sync_bases: 0,
            garbage_collected_sync_base_bytes: 0,
        };

        // 1. Trash retention by age and logical capacity (oldest first).
        let mut statement = self.connection.prepare(
            "SELECT id,staged_id,size,deleted_at FROM trash ORDER BY deleted_at ASC,id ASC",
        )?;
        let trash_candidates = statement
            .query_map([], |row| {
                Ok(TrashCandidate {
                    id: row.get(0)?,
                    staged_id: row.get(1)?,
                    size: read_u64(row, 2)?,
                    deleted_at: read_u64(row, 3)?,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        drop(statement);
        let trash_cutoff = policy
            .trash_max_age_seconds
            .map(|age| now.saturating_sub(age));
        let mut removed_trash_ids = HashSet::new();
        let mut remaining_trash = Vec::new();
        for candidate in &trash_candidates {
            if trash_cutoff.is_some_and(|cutoff| candidate.deleted_at <= cutoff) {
                removed_trash_ids.insert(candidate.id);
            } else {
                remaining_trash.push(candidate);
            }
        }
        if let Some(budget) = policy.trash_max_bytes {
            let mut total = remaining_trash
                .iter()
                .try_fold(0_u64, |sum, entry| sum.checked_add(entry.size))
                .ok_or_else(|| Error::Integrity("trash size overflow".into()))?;
            for candidate in &remaining_trash {
                if total <= budget {
                    break;
                }
                removed_trash_ids.insert(candidate.id);
                total = total.saturating_sub(candidate.size);
            }
        }
        if !removed_trash_ids.is_empty() {
            let transaction = self
                .connection
                .transaction_with_behavior(TransactionBehavior::Immediate)?;
            for candidate in &trash_candidates {
                if removed_trash_ids.contains(&candidate.id) {
                    transaction.execute("DELETE FROM trash WHERE id=?1", [candidate.id])?;
                }
            }
            transaction.commit()?;
            for candidate in &trash_candidates {
                if !removed_trash_ids.contains(&candidate.id) {
                    continue;
                }
                report.removed_trash_entries += 1;
                if let Some(staged_id) = candidate.staged_id {
                    let path = self.staging_path(staged_id);
                    let metadata = match fs::symlink_metadata(&path) {
                        Ok(metadata) => metadata,
                        Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                        Err(error) => return Err(error.into()),
                    };
                    if metadata.file_type().is_file() {
                        fs::remove_file(&path)?;
                        report.removed_trash_staging_bytes = report
                            .removed_trash_staging_bytes
                            .saturating_add(metadata.len());
                    }
                }
            }
        }

        // 2. Uploaded staging retention. Pending and failed entries stay put.
        let mut statement = self.connection.prepare(
            "SELECT s.id,s.size,s.updated_at,
                EXISTS(SELECT 1 FROM files f WHERE f.path_key=s.path_key) AS overlay,
                EXISTS(SELECT 1 FROM trash t WHERE t.staged_id=s.id) AS in_trash
             FROM staging_files s
             WHERE s.state='uploaded' AND s.sha256 IS NOT NULL
               AND s.uploaded_sha256=s.sha256
             ORDER BY s.updated_at ASC,s.id ASC",
        )?;
        let staging_candidates = statement
            .query_map([], |row| {
                Ok(StagingCandidate {
                    id: row.get(0)?,
                    size: read_u64(row, 1)?,
                    updated_at: read_u64(row, 2)?,
                    overlay: row.get(3)?,
                    in_trash: row.get(4)?,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        drop(statement);
        let staging_cutoff = policy
            .upload_staging_max_age_seconds
            .map(|age| now.saturating_sub(age));
        let mut removed_staging_ids = HashSet::new();
        let mut remaining_staging = Vec::new();
        for candidate in &staging_candidates {
            if candidate.overlay || candidate.in_trash {
                report.skipped_staging_entries += 1;
                continue;
            }
            if staging_cutoff.is_some_and(|cutoff| candidate.updated_at <= cutoff) {
                removed_staging_ids.insert(candidate.id);
            } else {
                remaining_staging.push(candidate);
            }
        }
        if let Some(budget) = policy.upload_staging_budget_bytes {
            let mut total = remaining_staging
                .iter()
                .try_fold(0_u64, |sum, entry| sum.checked_add(entry.size))
                .ok_or_else(|| Error::Integrity("upload staging size overflow".into()))?;
            for candidate in &remaining_staging {
                if total <= budget {
                    break;
                }
                removed_staging_ids.insert(candidate.id);
                total = total.saturating_sub(candidate.size);
            }
        }
        if !removed_staging_ids.is_empty() {
            let transaction = self
                .connection
                .transaction_with_behavior(TransactionBehavior::Immediate)?;
            for id in &removed_staging_ids {
                transaction.execute("DELETE FROM staging_files WHERE id=?1", [id])?;
            }
            transaction.commit()?;
            for id in &removed_staging_ids {
                report.removed_staging_entries += 1;
                let path = self.staging_path(*id);
                let metadata = match fs::symlink_metadata(&path) {
                    Ok(metadata) => metadata,
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                    Err(error) => return Err(error.into()),
                };
                if metadata.file_type().is_file() {
                    fs::remove_file(&path)?;
                    report.removed_staging_bytes =
                        report.removed_staging_bytes.saturating_add(metadata.len());
                }
            }
        }

        // 3. Remove orphan completed/cancelled tasks and their chunk rows.
        let orphan_tasks = {
            let mut statement = self.connection.prepare(
                "SELECT id FROM tasks
                 WHERE state='cancelled'
                    OR (state='completed'
                        AND id NOT IN (SELECT id FROM files)
                        AND id NOT IN (SELECT file_id FROM trash WHERE file_id IS NOT NULL))
                 ORDER BY id",
            )?;
            statement
                .query_map([], |row| row.get::<_, i64>(0))?
                .collect::<std::result::Result<Vec<_>, _>>()?
        };
        if !orphan_tasks.is_empty() {
            let transaction = self
                .connection
                .transaction_with_behavior(TransactionBehavior::Immediate)?;
            for id in &orphan_tasks {
                let chunks = transaction.execute("DELETE FROM chunks WHERE task_id=?1", [id])?;
                report.garbage_collected_chunks += chunks as u64;
                transaction.execute("DELETE FROM tasks WHERE id=?1", [id])?;
                report.garbage_collected_tasks += 1;
            }
            transaction.commit()?;
        }

        // 4. Remove staging files with no staging row and no trash reference.
        let live_staging_ids: HashSet<i64> = {
            let mut ids = HashSet::new();
            let mut statement = self.connection.prepare(
                "SELECT id FROM staging_files UNION SELECT staged_id FROM trash WHERE staged_id IS NOT NULL",
            )?;
            for id in statement.query_map([], |row| row.get::<_, i64>(0))? {
                ids.insert(id?);
            }
            ids
        };
        let staging_dir = self.root.join("staging");
        if staging_dir.is_dir() {
            for entry in fs::read_dir(&staging_dir)? {
                let entry = entry?;
                let name = entry.file_name();
                let name = name.to_string_lossy();
                let Some(stem) = name.strip_suffix(".bin") else {
                    continue;
                };
                let Ok(id) = stem.parse::<i64>() else {
                    continue;
                };
                if live_staging_ids.contains(&id) {
                    continue;
                }
                let metadata = match fs::symlink_metadata(entry.path()) {
                    Ok(metadata) => metadata,
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                    Err(error) => return Err(error.into()),
                };
                if !metadata.file_type().is_file() {
                    continue;
                }
                fs::remove_file(entry.path())?;
                report.orphan_staging_files += 1;
                report.orphan_staging_bytes =
                    report.orphan_staging_bytes.saturating_add(metadata.len());
            }
        }

        // 5. Remove content-addressed blobs not referenced by any chunk row.
        let referenced: HashSet<String> = {
            let mut statement = self
                .connection
                .prepare("SELECT DISTINCT sha256 FROM chunks")?;
            statement
                .query_map([], |row| row.get::<_, String>(0))?
                .collect::<std::result::Result<HashSet<_>, _>>()?
        };
        let blobs_dir = self.root.join("blobs");
        if blobs_dir.is_dir() {
            for entry in fs::read_dir(&blobs_dir)? {
                let entry = entry?;
                let name = entry.file_name();
                let name = name.to_string_lossy();
                if !is_hex_digest(&name) || referenced.contains(name.as_ref()) {
                    continue;
                }
                let metadata = match fs::symlink_metadata(entry.path()) {
                    Ok(metadata) => metadata,
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                    Err(error) => return Err(error.into()),
                };
                if !metadata.file_type().is_file() {
                    continue;
                }
                fs::remove_file(entry.path())?;
                report.garbage_collected_blobs += 1;
                report.garbage_collected_bytes = report
                    .garbage_collected_bytes
                    .saturating_add(metadata.len());
            }
        }

        // 6. Remove synchronization baseline content no longer referenced by
        // any baseline state; unknown files stay untouched.
        let referenced_bases: HashSet<String> = {
            let mut statement = self.connection.prepare(
                "SELECT local_sha256 FROM sync_state UNION SELECT remote_sha256 FROM sync_state",
            )?;
            statement
                .query_map([], |row| row.get::<_, String>(0))?
                .collect::<std::result::Result<HashSet<_>, _>>()?
        };
        let sync_bases_dir = self.root.join("sync-bases");
        if sync_bases_dir.is_dir() {
            for entry in fs::read_dir(&sync_bases_dir)? {
                let entry = entry?;
                let name = entry.file_name();
                let name = name.to_string_lossy();
                if !is_hex_digest(&name)
                    || referenced_bases
                        .iter()
                        .any(|hash| hash.eq_ignore_ascii_case(&name))
                {
                    continue;
                }
                let metadata = match fs::symlink_metadata(entry.path()) {
                    Ok(metadata) => metadata,
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                    Err(error) => return Err(error.into()),
                };
                if !metadata.file_type().is_file() {
                    continue;
                }
                fs::remove_file(entry.path())?;
                report.garbage_collected_sync_bases += 1;
                report.garbage_collected_sync_base_bytes = report
                    .garbage_collected_sync_base_bytes
                    .saturating_add(metadata.len());
            }
        }

        Ok(report)
    }
}
