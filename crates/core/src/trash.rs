//! Local recycle bin for files and empty directories removed through the drive.
//!
//! Deleting a path records its metadata in the `trash` table and keeps the
//! backing staging file or completed task/chunks intact. Restoring re-inserts
//! the catalogue rows at the original path or a new destination; emptying the
//! bin permanently removes staged backing files and trash rows.

use super::*;
use serde::Serialize;
use std::time::{SystemTime, UNIX_EPOCH};

/// Kind of entry kept in the recycle bin.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TrashKind {
    /// A regular file (staged overlay, completed file, or both).
    File,
    /// An empty directory.
    Directory,
}

impl TrashKind {
    fn parse(value: &str) -> Result<Self> {
        match value {
            "file" => Ok(Self::File),
            "directory" => Ok(Self::Directory),
            _ => Err(Error::Integrity("unknown trash kind".into())),
        }
    }
}

/// A recycle-bin entry visible to the CLI and desktop.
#[derive(Debug, Clone, Serialize)]
pub struct TrashEntry {
    /// Recycle-bin identifier used for restore or permanent deletion.
    pub id: i64,
    /// Path the entry occupied when it was deleted.
    pub original_path: String,
    /// Display file or directory name.
    pub name: String,
    /// File or directory.
    pub kind: TrashKind,
    /// Byte length of the effective content at deletion time.
    pub size: u64,
    /// Whole-file SHA-256 at deletion time, if flushed.
    pub sha256: Option<String>,
    /// Deletion time in Unix seconds.
    pub deleted_at: u64,
}

/// Outcome of restoring one recycle-bin entry.
#[derive(Debug, Clone, Serialize)]
pub struct RestoreOutcome {
    /// Final restored path.
    pub path: String,
    /// Restored file or directory.
    pub kind: TrashKind,
    /// Whether a staging overlay row was restored.
    pub staged: bool,
    /// Whether a completed file row was restored.
    pub completed: bool,
}

struct TrashRow {
    id: i64,
    original_path: String,
    name: String,
    kind: TrashKind,
    staged_id: Option<i64>,
    file_id: Option<i64>,
    size: u64,
    sha256: Option<String>,
    uploaded_sha256: Option<String>,
    deleted_at: u64,
}

pub(super) fn migrate(connection: &mut Connection) -> Result<()> {
    let version: i64 = connection.pragma_query_value(None, "user_version", |row| row.get(0))?;
    if version >= 5 {
        return Ok(());
    }
    let transaction = connection.transaction()?;
    transaction.execute_batch(
        "CREATE TABLE IF NOT EXISTS trash (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            original_path TEXT NOT NULL,
            original_key TEXT NOT NULL,
            name TEXT NOT NULL,
            kind TEXT NOT NULL CHECK(kind IN ('file','directory')),
            staged_id INTEGER,
            file_id INTEGER,
            size INTEGER NOT NULL CHECK(size >= 0),
            sha256 TEXT,
            uploaded_sha256 TEXT,
            deleted_at INTEGER NOT NULL
        );",
    )?;
    transaction.pragma_update(None, "user_version", 5)?;
    transaction.commit()?;
    Ok(())
}

fn trash_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<TrashRow> {
    let kind: String = row.get(3)?;
    let kind = TrashKind::parse(&kind).map_err(|_| {
        rusqlite::Error::FromSqlConversionFailure(
            3,
            rusqlite::types::Type::Text,
            Box::new(Error::Integrity("unknown trash kind".into())),
        )
    })?;
    Ok(TrashRow {
        id: row.get(0)?,
        original_path: row.get(1)?,
        name: row.get(2)?,
        kind,
        staged_id: row.get(4)?,
        file_id: row.get(5)?,
        size: read_u64(row, 6)?,
        sha256: row.get(7)?,
        uploaded_sha256: row.get(8)?,
        deleted_at: read_u64(row, 9)?,
    })
}

impl From<&TrashRow> for TrashEntry {
    fn from(row: &TrashRow) -> Self {
        Self {
            id: row.id,
            original_path: row.original_path.clone(),
            name: row.name.clone(),
            kind: row.kind,
            size: row.size,
            sha256: row.sha256.clone(),
            deleted_at: row.deleted_at,
        }
    }
}

pub(super) fn record_file_trash(
    transaction: &rusqlite::Transaction<'_>,
    path: &str,
    staged: Option<&StagedFile>,
    completed: Option<&FileEntry>,
) -> Result<()> {
    let key = path.to_lowercase();
    let name = path.rsplit('/').next().unwrap_or(path).to_string();
    let size = staged
        .map(|entry| entry.size)
        .or_else(|| completed.map(|entry| entry.size))
        .unwrap_or(0);
    let sha256 = staged
        .and_then(|entry| entry.sha256.clone())
        .or_else(|| completed.map(|entry| entry.sha256.clone()));
    let uploaded_sha256 = staged.and_then(|entry| entry.uploaded_sha256.clone());
    transaction.execute(
        "INSERT INTO trash(original_path,original_key,name,kind,staged_id,file_id,size,sha256,uploaded_sha256,deleted_at) VALUES(?1,?2,?3,'file',?4,?5,?6,?7,?8,?9)",
        params![
            path,
            key,
            name,
            staged.map(|entry| entry.id),
            completed.map(|entry| entry.id),
            size as i64,
            sha256,
            uploaded_sha256,
            now_seconds() as i64
        ],
    )?;
    Ok(())
}

pub(super) fn record_directory_trash(
    transaction: &rusqlite::Transaction<'_>,
    path: &str,
) -> Result<()> {
    let key = path.to_lowercase();
    let name = path.rsplit('/').next().unwrap_or(path).to_string();
    transaction.execute(
        "INSERT INTO trash(original_path,original_key,name,kind,staged_id,file_id,size,sha256,uploaded_sha256,deleted_at) VALUES(?1,?2,?3,'directory',NULL,NULL,0,NULL,NULL,?4)",
        params![path, key, name, now_seconds() as i64],
    )?;
    Ok(())
}

impl Engine {
    fn trash_row_by_id(&self, id: i64) -> Result<TrashRow> {
        self.connection
            .query_row(
                "SELECT id,original_path,name,kind,staged_id,file_id,size,sha256,uploaded_sha256,deleted_at FROM trash WHERE id=?1",
                [id],
                trash_row,
            )
            .optional()?
            .ok_or_else(|| Error::NotFound(format!("trash entry {id}")))
    }

    /// List recycle-bin entries, newest first.
    pub fn trash(&self) -> Result<Vec<TrashEntry>> {
        let mut statement = self.connection.prepare(
            "SELECT id,original_path,name,kind,staged_id,file_id,size,sha256,uploaded_sha256,deleted_at FROM trash ORDER BY deleted_at DESC,id DESC",
        )?;
        Ok(statement
            .query_map([], trash_row)?
            .map(|row| row.map(|row| TrashEntry::from(&row)))
            .collect::<std::result::Result<Vec<_>, _>>()?)
    }

    /// Restore a recycle-bin entry to its original path or a new destination.
    ///
    /// The destination must not conflict with existing files, staging rows,
    /// directories, or active tasks. Restored staged files return to `pending`
    /// (or `uploaded` when the digest was already confirmed remotely).
    pub fn restore_trash(&mut self, id: i64, destination: Option<&str>) -> Result<RestoreOutcome> {
        let row = self.trash_row_by_id(id)?;
        if let Some(staged_id) = row.staged_id
            && !self.staging_path(staged_id).is_file()
        {
            return Err(Error::Integrity(
                "staging backing file is missing; empty this trash entry instead".into(),
            ));
        }
        let destination = normalize_path(destination.unwrap_or(&row.original_path))?;
        let key = destination.to_lowercase();
        let transaction = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if row.kind == TrashKind::Directory {
            let mut statement = transaction.prepare("SELECT path_key FROM directories")?;
            for existing in statement.query_map([], |row| row.get::<_, String>(0))? {
                let existing = existing?;
                if existing == key || existing.starts_with(&(key.clone() + "/")) {
                    return Err(Error::Conflict(destination));
                }
            }
            drop(statement);
            for table in ["files", "staging_files", "imported_files"] {
                let mut statement =
                    transaction.prepare(&format!("SELECT path_key FROM {table}"))?;
                for existing in statement.query_map([], |row| row.get::<_, String>(0))? {
                    let existing = existing?;
                    if existing == key
                        || existing.starts_with(&(key.clone() + "/"))
                        || key.starts_with(&(existing + "/"))
                    {
                        return Err(Error::Conflict(destination));
                    }
                }
            }
            for table in ["remote_versions", "directory_bindings"] {
                let mut statement =
                    transaction.prepare(&format!("SELECT path_key FROM {table}"))?;
                for existing in statement.query_map([], |row| row.get::<_, String>(0))? {
                    let existing = existing?;
                    if existing == key || existing.starts_with(&(key.clone() + "/")) {
                        return Err(Error::Conflict(destination));
                    }
                }
            }
            let mut statement = transaction.prepare(
                "SELECT path_key FROM tasks WHERE state NOT IN ('completed','cancelled')",
            )?;
            for existing in statement.query_map([], |row| row.get::<_, String>(0))? {
                let existing = existing?;
                if existing == key || key.starts_with(&(existing + "/")) {
                    return Err(Error::Conflict(destination));
                }
            }
            drop(statement);
            directories::insert_parents(&transaction, &destination, true)?;
            transaction.execute("DELETE FROM trash WHERE id=?1", [id])?;
            transaction.commit()?;
            return Ok(RestoreOutcome {
                path: destination,
                kind: TrashKind::Directory,
                staged: false,
                completed: false,
            });
        }
        for table in ["files", "staging_files", "imported_files"] {
            let mut statement = transaction.prepare(&format!("SELECT path_key FROM {table}"))?;
            for existing in statement.query_map([], |row| row.get::<_, String>(0))? {
                let existing = existing?;
                if existing == key
                    || key.starts_with(&(existing.clone() + "/"))
                    || existing.starts_with(&(key.clone() + "/"))
                {
                    return Err(Error::Conflict(destination));
                }
            }
        }
        let mut statement = transaction.prepare("SELECT path_key FROM directories")?;
        for existing in statement.query_map([], |row| row.get::<_, String>(0))? {
            let existing = existing?;
            if existing == key || existing.starts_with(&(key.clone() + "/")) {
                return Err(Error::Conflict(destination));
            }
        }
        drop(statement);
        let mut statement = transaction
            .prepare("SELECT path_key FROM tasks WHERE state NOT IN ('completed','cancelled')")?;
        for existing in statement.query_map([], |row| row.get::<_, String>(0))? {
            if existing? == key {
                return Err(Error::Conflict(destination));
            }
        }
        drop(statement);
        directories::ensure_parents(&transaction, &destination)?;
        if let Some(staged_id) = row.staged_id {
            let state = if row.sha256.is_some()
                && row.uploaded_sha256.is_some()
                && row.sha256 == row.uploaded_sha256
            {
                "uploaded"
            } else if row.sha256.is_some() {
                "pending"
            } else {
                "dirty"
            };
            transaction.execute(
                "INSERT INTO staging_files(id,path,path_key,size,sha256,state,last_error,uploaded_sha256,updated_at) VALUES(?1,?2,?3,?4,?5,?6,NULL,?7,?8)",
                params![
                    staged_id,
                    destination,
                    key,
                    row.size as i64,
                    row.sha256,
                    state,
                    row.uploaded_sha256,
                    now_seconds() as i64
                ],
            )?;
        }
        if let Some(file_id) = row.file_id {
            let (size, sha256): (i64, String) = transaction.query_row(
                "SELECT size,sha256 FROM tasks WHERE id=?1",
                [file_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )?;
            transaction.execute(
                "INSERT INTO files(id,path,path_key,size,sha256) VALUES(?1,?2,?3,?4,?5)",
                params![file_id, destination, key, size, sha256],
            )?;
            transaction.execute(
                "UPDATE tasks SET path=?2,path_key=?3 WHERE id=?1",
                params![file_id, destination, key],
            )?;
        }
        transaction.execute("DELETE FROM trash WHERE id=?1", [id])?;
        transaction.commit()?;
        Ok(RestoreOutcome {
            path: destination,
            kind: TrashKind::File,
            staged: row.staged_id.is_some(),
            completed: row.file_id.is_some(),
        })
    }

    /// Permanently remove one trash entry or empty the whole recycle bin.
    ///
    /// Staged backing files are deleted after the database commit. Completed
    /// content blocks are retained for now because no blob garbage collector
    /// exists yet.
    pub fn empty_trash(&mut self, id: Option<i64>) -> Result<u64> {
        let rows = match id {
            Some(id) => vec![self.trash_row_by_id(id)?],
            None => {
                let mut statement = self.connection.prepare(
                    "SELECT id,original_path,name,kind,staged_id,file_id,size,sha256,uploaded_sha256,deleted_at FROM trash",
                )?;
                statement
                    .query_map([], trash_row)?
                    .collect::<std::result::Result<Vec<_>, _>>()?
            }
        };
        let transaction = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        for row in &rows {
            transaction.execute("DELETE FROM trash WHERE id=?1", [row.id])?;
        }
        transaction.commit()?;
        for row in &rows {
            if let Some(staged_id) = row.staged_id {
                let _ = fs::remove_file(self.root.join("staging").join(format!("{staged_id}.bin")));
            }
        }
        Ok(rows.len() as u64)
    }
}

fn now_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}
