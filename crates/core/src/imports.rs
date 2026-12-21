//! Imported Telegram file references from Saved Messages, groups and channels.
//!
//! Imports are references, not downloaded copies: the source chat, message and
//! document identifiers stay recorded so the file can be opened while the
//! source remains accessible. Each import keeps the original remote name and a
//! traceable Windows-safe mapped path. Later checks update the status to
//! `missing` when the source message was deleted or `inaccessible` when access
//! to the chat or message was lost.

use super::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::time::{SystemTime, UNIX_EPOCH};

/// Where an imported reference came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImportSourceKind {
    /// The account's Saved Messages chat.
    Saved,
    /// A group or supergroup chat.
    Group,
    /// A broadcast channel.
    Channel,
}

impl ImportSourceKind {
    fn parse(value: &str) -> Result<Self> {
        match value {
            "saved" => Ok(Self::Saved),
            "group" => Ok(Self::Group),
            "channel" => Ok(Self::Channel),
            _ => Err(Error::Integrity("unknown import source kind".into())),
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Saved => "saved",
            Self::Group => "group",
            Self::Channel => "channel",
        }
    }
}

/// Current availability of an imported reference.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImportStatus {
    /// The source message and document are present and accessible.
    Available,
    /// The source message was deleted or no longer contains a document.
    Missing,
    /// The chat, message history or document reference cannot be accessed.
    Inaccessible,
}

impl ImportStatus {
    fn parse(value: &str) -> Result<Self> {
        match value {
            "available" => Ok(Self::Available),
            "missing" => Ok(Self::Missing),
            "inaccessible" => Ok(Self::Inaccessible),
            _ => Err(Error::Integrity("unknown import status".into())),
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Available => "available",
            Self::Missing => "missing",
            Self::Inaccessible => "inaccessible",
        }
    }
}

/// A persisted imported file reference with its mapped path and status.
#[derive(Debug, Clone, Serialize)]
pub struct ImportedFile {
    /// Repository-local import identifier.
    pub id: i64,
    /// Source category.
    pub source_kind: ImportSourceKind,
    /// Display title of the source chat at import time.
    pub source_title: String,
    /// Telegram chat identifier.
    pub chat_id: i64,
    /// Telegram message identifier containing the document.
    pub message_id: i64,
    /// TDLib document file identifier.
    pub file_id: i64,
    /// Original remote file name, preserved verbatim.
    pub original_name: String,
    /// Canonical Windows-safe virtual path used by the import index.
    pub mapped_path: String,
    /// Document byte length.
    pub size: u64,
    /// Message timestamp in Unix seconds, when provided by TDLib.
    pub source_date: Option<u64>,
    /// Current availability status.
    pub status: ImportStatus,
    /// Last status-check failure description, if any.
    pub last_error: Option<String>,
    /// First import time in Unix seconds.
    pub imported_at: u64,
    /// Last availability check time in Unix seconds.
    pub checked_at: u64,
    /// SHA-256 of the last verified local download, if any.
    pub content_sha256: Option<String>,
    /// Last verified download time in Unix seconds, if any.
    pub downloaded_at: Option<u64>,
}

/// A reference discovered by a Telegram scan and offered to the core index.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImportCandidate {
    /// Source category.
    pub source_kind: ImportSourceKind,
    /// Display title of the source chat.
    pub source_title: String,
    /// Telegram chat identifier.
    pub chat_id: i64,
    /// Telegram message identifier.
    pub message_id: i64,
    /// TDLib document file identifier.
    pub file_id: i64,
    /// Original remote file name.
    pub original_name: String,
    /// Document byte length.
    pub size: u64,
    /// Message timestamp in Unix seconds, when provided by TDLib.
    pub source_date: Option<u64>,
    /// Initial availability status.
    pub status: ImportStatus,
    /// Initial failure description, if any.
    pub last_error: Option<String>,
}

/// Result of importing a batch of references.
#[derive(Debug, Clone, Serialize)]
pub struct ImportSummary {
    /// Newly inserted references.
    pub inserted: u64,
    /// Existing references refreshed without changing their mapped path.
    pub updated: u64,
}

/// Availability update for an existing imported reference.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImportStatusUpdate {
    /// Telegram chat identifier.
    pub chat_id: i64,
    /// Telegram message identifier.
    pub message_id: i64,
    /// New availability status.
    pub status: ImportStatus,
    /// Failure description for missing or inaccessible references.
    pub error: Option<String>,
    /// Updated TDLib document file identifier, when observed.
    pub file_id: Option<i64>,
    /// Updated document byte length, when observed.
    pub size: Option<u64>,
}

pub(super) fn migrate(connection: &mut Connection) -> Result<()> {
    let version: i64 = connection.pragma_query_value(None, "user_version", |row| row.get(0))?;
    if version >= 7 {
        return Ok(());
    }
    if version < 6 {
        let transaction = connection.transaction()?;
        transaction.execute_batch(
            "CREATE TABLE IF NOT EXISTS imported_files (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                source_kind TEXT NOT NULL CHECK(source_kind IN ('saved','group','channel')),
                source_title TEXT NOT NULL,
                chat_id INTEGER NOT NULL,
                message_id INTEGER NOT NULL,
                file_id INTEGER NOT NULL,
                original_name TEXT NOT NULL,
                mapped_path TEXT NOT NULL,
                path_key TEXT NOT NULL UNIQUE,
                size INTEGER NOT NULL CHECK(size >= 0),
                source_date INTEGER,
                status TEXT NOT NULL CHECK(status IN ('available','missing','inaccessible')),
                last_error TEXT,
                imported_at INTEGER NOT NULL,
                checked_at INTEGER NOT NULL,
                content_sha256 TEXT,
                downloaded_at INTEGER,
                UNIQUE(chat_id,message_id)
            );",
        )?;
        transaction.pragma_update(None, "user_version", 7)?;
        transaction.commit()?;
        return Ok(());
    }
    let transaction = connection.transaction()?;
    transaction.execute_batch(
        "ALTER TABLE imported_files ADD COLUMN content_sha256 TEXT;
         ALTER TABLE imported_files ADD COLUMN downloaded_at INTEGER;",
    )?;
    transaction.pragma_update(None, "user_version", 7)?;
    transaction.commit()?;
    Ok(())
}

fn now_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

fn imported_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<ImportedFile> {
    let kind: String = row.get(1)?;
    let kind = ImportSourceKind::parse(&kind).map_err(|_| {
        rusqlite::Error::FromSqlConversionFailure(
            1,
            rusqlite::types::Type::Text,
            Box::new(Error::Integrity("unknown import source kind".into())),
        )
    })?;
    let status: String = row.get(10)?;
    let status = ImportStatus::parse(&status).map_err(|_| {
        rusqlite::Error::FromSqlConversionFailure(
            10,
            rusqlite::types::Type::Text,
            Box::new(Error::Integrity("unknown import status".into())),
        )
    })?;
    Ok(ImportedFile {
        id: row.get(0)?,
        source_kind: kind,
        source_title: row.get(2)?,
        chat_id: row.get(3)?,
        message_id: row.get(4)?,
        file_id: row.get(5)?,
        original_name: row.get(6)?,
        mapped_path: row.get(7)?,
        size: read_u64(row, 8)?,
        source_date: row
            .get::<_, Option<i64>>(9)?
            .and_then(|value| u64::try_from(value).ok()),
        status,
        last_error: row.get(11)?,
        imported_at: read_u64(row, 12)?,
        checked_at: read_u64(row, 13)?,
        content_sha256: row.get(14)?,
        downloaded_at: row
            .get::<_, Option<i64>>(15)?
            .and_then(|value| u64::try_from(value).ok()),
    })
}

const SELECT_IMPORTED: &str = "SELECT id,source_kind,source_title,chat_id,message_id,file_id,original_name,mapped_path,size,source_date,status,last_error,imported_at,checked_at,content_sha256,downloaded_at FROM imported_files";

fn valid_sha256(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn validate_candidate(candidate: &ImportCandidate) -> Result<()> {
    if candidate.source_title.trim().is_empty()
        || candidate.chat_id == 0
        || candidate.message_id <= 0
        || candidate.file_id <= 0
        || candidate.size > i64::MAX as u64
    {
        return Err(Error::Invalid("invalid import candidate".into()));
    }
    Ok(())
}

impl Engine {
    /// Return one imported file reference by repository-local identifier.
    pub fn imported_file(&self, id: i64) -> Result<ImportedFile> {
        self.connection
            .query_row(
                &format!("{SELECT_IMPORTED} WHERE id=?1"),
                [id],
                imported_row,
            )
            .optional()?
            .ok_or_else(|| Error::NotFound(format!("imported file {id}")))
    }

    /// Record a verified local download for an imported reference.
    ///
    /// The stored digest lets later downloads detect a changed remote source
    /// and lets the UI show that a local verified copy was obtained.
    pub fn record_import_download(
        &mut self,
        id: i64,
        sha256: &str,
        size: u64,
    ) -> Result<ImportedFile> {
        if !valid_sha256(sha256) || size > i64::MAX as u64 {
            return Err(Error::Invalid("invalid import download digest".into()));
        }
        let now = now_seconds();
        let changed = self.connection.execute(
            "UPDATE imported_files SET content_sha256=?2,downloaded_at=?3,checked_at=?3,status='available',last_error=NULL,size=?4 WHERE id=?1",
            params![id, sha256.to_ascii_lowercase(), now as i64, size as i64],
        )?;
        if changed == 0 {
            return Err(Error::NotFound(format!("imported file {id}")));
        }
        self.imported_file(id)
    }

    /// Rebind an imported reference to another source message or document.
    ///
    /// Used when a source message was re-posted or moved and the user wants to
    /// restore access without losing the original mapped path. The previous
    /// verified download digest is cleared when the source identity changes.
    pub fn relink_import(
        &mut self,
        id: i64,
        chat_id: i64,
        message_id: i64,
        file_id: i64,
    ) -> Result<ImportedFile> {
        if chat_id == 0 || message_id <= 0 || file_id <= 0 {
            return Err(Error::Invalid("invalid import relink identifiers".into()));
        }
        let existing = self.imported_file(id)?;
        let same_source = existing.chat_id == chat_id
            && existing.message_id == message_id
            && existing.file_id == file_id;
        if !same_source {
            let conflict: Option<i64> = self
                .connection
                .query_row(
                    "SELECT id FROM imported_files WHERE chat_id=?1 AND message_id=?2 AND id!=?3",
                    params![chat_id, message_id, id],
                    |row| row.get(0),
                )
                .optional()?;
            if conflict.is_some() {
                return Err(Error::Conflict(format!(
                    "chat {chat_id} message {message_id}"
                )));
            }
        }
        let now = now_seconds();
        if same_source {
            self.connection.execute(
                "UPDATE imported_files SET status='available',last_error=NULL,checked_at=?2 WHERE id=?1",
                params![id, now as i64],
            )?;
        } else {
            self.connection.execute(
                "UPDATE imported_files SET chat_id=?2,message_id=?3,file_id=?4,status='available',last_error=NULL,checked_at=?5,content_sha256=NULL,downloaded_at=NULL WHERE id=?1",
                params![id, chat_id, message_id, file_id, now as i64],
            )?;
        }
        self.imported_file(id)
    }

    /// List imported file references in mapped path order.
    pub fn imported_files(&self) -> Result<Vec<ImportedFile>> {
        let mut statement = self
            .connection
            .prepare(&format!("{SELECT_IMPORTED} ORDER BY path_key"))?;
        Ok(statement
            .query_map([], imported_row)?
            .collect::<std::result::Result<Vec<_>, _>>()?)
    }

    fn imported_path_conflicts(
        connection: &Connection,
        path_key: &str,
        existing_imports: &BTreeSet<String>,
    ) -> Result<bool> {
        for existing in existing_imports {
            if existing == path_key
                || path_key.starts_with(&(existing.clone() + "/"))
                || existing.starts_with(&(path_key.to_owned() + "/"))
            {
                return Ok(true);
            }
        }
        Ok(ensure_destination(connection, path_key, None).is_err())
    }

    /// Import a batch of Telegram file references transactionally.
    ///
    /// New references are placed under `destination_root/<mapped source>/<mapped
    /// name>`, resolving case-insensitive collisions without overwriting
    /// existing local or imported paths. A reference with the same chat and
    /// message identifiers is refreshed in place and keeps its mapped path.
    pub fn import_candidates(
        &mut self,
        destination_root: &str,
        candidates: &[ImportCandidate],
    ) -> Result<ImportSummary> {
        let root = normalize_path(destination_root)?;
        for candidate in candidates {
            validate_candidate(candidate)?;
        }
        let transaction = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut existing_files: BTreeSet<String> = BTreeSet::new();
        for table in ["files", "staging_files", "remote_versions"] {
            let mut statement = transaction.prepare(&format!("SELECT path FROM {table}"))?;
            for path in statement.query_map([], |row| row.get::<_, String>(0))? {
                existing_files.insert(comparison_key(&path?));
            }
        }
        {
            let mut statement = transaction.prepare("SELECT mapped_path FROM imported_files")?;
            for path in statement.query_map([], |row| row.get::<_, String>(0))? {
                existing_files.insert(comparison_key(&path?));
            }
        }
        {
            let mut statement = transaction
                .prepare("SELECT path FROM tasks WHERE state NOT IN ('completed','cancelled')")?;
            for path in statement.query_map([], |row| row.get::<_, String>(0))? {
                existing_files.insert(comparison_key(&path?));
            }
        }
        let directory_keys: BTreeSet<String> = {
            let mut statement = transaction.prepare("SELECT path FROM directories")?;
            statement
                .query_map([], |row| row.get::<_, String>(0))?
                .collect::<std::result::Result<BTreeSet<_>, _>>()?
                .into_iter()
                .map(|path| comparison_key(&path))
                .collect()
        };
        let root_key = comparison_key(&root);
        if existing_files.iter().any(|existing| {
            existing == &root_key || root_key.starts_with(&(existing.clone() + "/"))
        }) {
            return Err(Error::Conflict(root));
        }
        let mut imported_keys: BTreeSet<String> = {
            let mut statement = transaction.prepare("SELECT mapped_path FROM imported_files")?;
            statement
                .query_map([], |row| row.get::<_, String>(0))?
                .collect::<std::result::Result<BTreeSet<_>, _>>()?
                .into_iter()
                .map(|path| comparison_key(&path))
                .collect()
        };
        let now = now_seconds();
        let mut summary = ImportSummary {
            inserted: 0,
            updated: 0,
        };
        for candidate in candidates {
            let existing = transaction
                .query_row(
                    &format!("{SELECT_IMPORTED} WHERE chat_id=?1 AND message_id=?2"),
                    params![candidate.chat_id, candidate.message_id],
                    imported_row,
                )
                .optional()?;
            if let Some(existing) = existing {
                transaction.execute(
                    "UPDATE imported_files SET source_kind=?2,source_title=?3,file_id=?4,original_name=?5,size=?6,source_date=?7,status=?8,last_error=?9,checked_at=?10 WHERE id=?1",
                    params![
                        existing.id,
                        candidate.source_kind.as_str(),
                        candidate.source_title,
                        candidate.file_id,
                        candidate.original_name,
                        candidate.size as i64,
                        candidate.source_date.map(|value| value as i64),
                        candidate.status.as_str(),
                        candidate.last_error,
                        now as i64
                    ],
                )?;
                summary.updated += 1;
                continue;
            }
            let mapped_title = map_component(&candidate.source_title, "source").mapped;
            let mapped_name = map_component(&candidate.original_name, "file").mapped;
            let mut folder = mapped_title.clone();
            let mut folder_suffix = 2_u32;
            loop {
                let folder_key = comparison_key(&format!("{root}/{folder}"));
                let blocked = existing_files.iter().any(|existing| {
                    existing == &folder_key || folder_key.starts_with(&(existing.clone() + "/"))
                });
                if !blocked {
                    break;
                }
                if folder_suffix > 10_000 {
                    return Err(Error::Conflict(format!("{root}/{folder}")));
                }
                folder = with_collision_suffix(&mapped_title, folder_suffix);
                folder_suffix += 1;
            }
            let mut file_name = mapped_name.clone();
            let mut name_suffix = 2_u32;
            let mapped_path = loop {
                let path = format!("{root}/{folder}/{file_name}");
                let key = comparison_key(&path);
                let file_conflict = existing_files.iter().any(|existing| {
                    existing == &key
                        || existing.starts_with(&(key.clone() + "/"))
                        || key.starts_with(&(existing.clone() + "/"))
                });
                let directory_conflict = directory_keys.iter().any(|directory| {
                    directory == &key || directory.starts_with(&(key.clone() + "/"))
                });
                let imported_conflict =
                    Self::imported_path_conflicts(&transaction, &key, &imported_keys)?;
                if !file_conflict && !directory_conflict && !imported_conflict {
                    break path;
                }
                if name_suffix > 10_000 {
                    return Err(Error::Conflict(path));
                }
                file_name = with_collision_suffix(&mapped_name, name_suffix);
                name_suffix += 1;
            };
            let path_key = comparison_key(&mapped_path);
            transaction.execute(
                "INSERT INTO imported_files(source_kind,source_title,chat_id,message_id,file_id,original_name,mapped_path,path_key,size,source_date,status,last_error,imported_at,checked_at) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14)",
                params![
                    candidate.source_kind.as_str(),
                    candidate.source_title,
                    candidate.chat_id,
                    candidate.message_id,
                    candidate.file_id,
                    candidate.original_name,
                    mapped_path,
                    path_key,
                    candidate.size as i64,
                    candidate.source_date.map(|value| value as i64),
                    candidate.status.as_str(),
                    candidate.last_error,
                    now as i64,
                    now as i64
                ],
            )?;
            existing_files.insert(path_key.clone());
            imported_keys.insert(path_key);
            summary.inserted += 1;
        }
        transaction.commit()?;
        Ok(summary)
    }

    /// Apply availability updates for imported references by source message.
    pub fn update_import_statuses(&mut self, updates: &[ImportStatusUpdate]) -> Result<u64> {
        for update in updates {
            if update.chat_id == 0 || update.message_id <= 0 {
                return Err(Error::Invalid("invalid import status update".into()));
            }
            if update.file_id.is_some_and(|file_id| file_id <= 0)
                || update.size.is_some_and(|size| size > i64::MAX as u64)
            {
                return Err(Error::Invalid("invalid import status update".into()));
            }
        }
        let now = now_seconds();
        let transaction = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut changed = 0_u64;
        for update in updates {
            let rows = transaction.execute(
                "UPDATE imported_files SET status=?3,last_error=?4,checked_at=?5,file_id=coalesce(?6,file_id),size=coalesce(?7,size) WHERE chat_id=?1 AND message_id=?2",
                params![
                    update.chat_id,
                    update.message_id,
                    update.status.as_str(),
                    update.error,
                    now as i64,
                    update.file_id,
                    update.size.map(|size| size as i64)
                ],
            )?;
            changed += rows as u64;
        }
        transaction.commit()?;
        Ok(changed)
    }
}
