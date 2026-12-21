//! M4 account migration plans, resumable progress and source/target mappings.
//!
//! A migration always prefers reusing the original group when the target
//! account can safely manage it, then an allowed server-side copy, and only
//! falls back to downloading and re-uploading content. The journal stores
//! which path was selected and every verified target mapping so an interrupted
//! migration can be audited and resumed without deleting source data.

use super::*;
use serde::{Deserialize, Serialize};
use std::time::{SystemTime, UNIX_EPOCH};

/// Ordered account-migration strategy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MigrationPath {
    /// The target account joins and safely manages the original group.
    SameGroupTakeover,
    /// Messages are copied server-side into the target account's space.
    ServerSideCopy,
    /// Content is downloaded, verified and uploaded to the target account.
    DownloadReupload,
}

impl MigrationPath {
    /// Stable lowercase identifier used by receipts and CLI output.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::SameGroupTakeover => "same_group_takeover",
            Self::ServerSideCopy => "server_side_copy",
            Self::DownloadReupload => "download_reupload",
        }
    }

    fn parse(value: &str) -> Result<Self> {
        match value {
            "same_group_takeover" => Ok(Self::SameGroupTakeover),
            "server_side_copy" => Ok(Self::ServerSideCopy),
            "download_reupload" => Ok(Self::DownloadReupload),
            _ => Err(Error::Integrity("unknown migration path".into())),
        }
    }

    /// Select the first feasible strategy in the required safety order.
    pub fn select(takeover_available: bool, server_copy_available: bool) -> Self {
        if takeover_available {
            Self::SameGroupTakeover
        } else if server_copy_available {
            Self::ServerSideCopy
        } else {
            Self::DownloadReupload
        }
    }
}

/// Lifecycle state of one migration job.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MigrationJobStatus {
    /// Path selected, nothing executed yet.
    Planned,
    /// Execution has started or is resumable.
    Running,
    /// Some items completed and at least one failed.
    Partial,
    /// Every item is verified on the target.
    Completed,
    /// Execution failed before any item could be verified.
    Failed,
}

impl MigrationJobStatus {
    /// Stable lowercase identifier used by receipts and CLI output.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Planned => "planned",
            Self::Running => "running",
            Self::Partial => "partial",
            Self::Completed => "completed",
            Self::Failed => "failed",
        }
    }

    fn parse(value: &str) -> Result<Self> {
        match value {
            "planned" => Ok(Self::Planned),
            "running" => Ok(Self::Running),
            "partial" => Ok(Self::Partial),
            "completed" => Ok(Self::Completed),
            "failed" => Ok(Self::Failed),
            _ => Err(Error::Integrity("unknown migration job status".into())),
        }
    }
}

/// Status of one file mapping inside a migration job.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MigrationItemStatus {
    /// No target mapping has been confirmed.
    Pending,
    /// Target reports the content uploaded but verification is not complete.
    Uploaded,
    /// Target content or manifest was verified and can be resumed past.
    Verified,
    /// The item failed and can be retried.
    Failed,
    /// The item was intentionally skipped.
    Skipped,
}

impl MigrationItemStatus {
    /// Stable lowercase identifier.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Uploaded => "uploaded",
            Self::Verified => "verified",
            Self::Failed => "failed",
            Self::Skipped => "skipped",
        }
    }

    fn parse(value: &str) -> Result<Self> {
        match value {
            "pending" => Ok(Self::Pending),
            "uploaded" => Ok(Self::Uploaded),
            "verified" => Ok(Self::Verified),
            "failed" => Ok(Self::Failed),
            "skipped" => Ok(Self::Skipped),
            _ => Err(Error::Integrity("unknown migration item status".into())),
        }
    }
}

/// Input for creating a migration job.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MigrationJobInput {
    /// Source Telegram account identifier.
    pub source_account_id: String,
    /// Target Telegram account identifier.
    pub target_account_id: String,
    /// Selected migration strategy.
    pub path: MigrationPath,
    /// Stable source space identifier, if known.
    pub source_space_id: Option<String>,
    /// Source Telegram chat identifier, if known.
    pub source_chat_id: Option<String>,
    /// Stable target space identifier, if known.
    pub target_space_id: Option<String>,
    /// Target Telegram chat identifier, if known.
    pub target_chat_id: Option<String>,
    /// Optional local path to a migration bundle.
    pub bundle_path: Option<String>,
}

/// Persisted migration job.
#[derive(Debug, Clone, Serialize)]
pub struct MigrationJob {
    /// Repository-local job identifier.
    pub id: i64,
    /// Source Telegram account identifier.
    pub source_account_id: String,
    /// Target Telegram account identifier.
    pub target_account_id: String,
    /// Selected migration strategy.
    pub path: MigrationPath,
    /// Current job status.
    pub status: MigrationJobStatus,
    /// Stable source space identifier.
    pub source_space_id: Option<String>,
    /// Source Telegram chat identifier.
    pub source_chat_id: Option<String>,
    /// Stable target space identifier.
    pub target_space_id: Option<String>,
    /// Target Telegram chat identifier.
    pub target_chat_id: Option<String>,
    /// Optional local path to the migration bundle.
    pub bundle_path: Option<String>,
    /// Last error description, if any.
    pub error: Option<String>,
    /// Creation time in Unix seconds.
    pub created_at: u64,
    /// Last update time in Unix seconds.
    pub updated_at: u64,
}

/// One source-to-target file mapping in a migration job.
#[derive(Debug, Clone, Serialize)]
pub struct MigrationItem {
    /// Parent migration job identifier.
    pub job_id: i64,
    /// Canonical source virtual path.
    pub source_path: String,
    /// Canonical target virtual path.
    pub target_path: String,
    /// Expected whole-file SHA-256.
    pub sha256: String,
    /// Expected byte length.
    pub size: u64,
    /// Current item status.
    pub status: MigrationItemStatus,
    /// Confirmed target chat identifier, if any.
    pub target_chat_id: Option<String>,
    /// Confirmed target message identifier, if any.
    pub target_message_id: Option<String>,
    /// Confirmed target catalogue version, if any.
    pub target_version: Option<u64>,
    /// Upload receipt path, if any.
    pub receipt_path: Option<String>,
    /// Last item error, if any.
    pub error: Option<String>,
    /// Last update time in Unix seconds.
    pub updated_at: u64,
}

/// Input for recording or updating one migration item mapping.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MigrationItemInput {
    /// Canonical source virtual path.
    pub source_path: String,
    /// Canonical target virtual path.
    pub target_path: String,
    /// Expected whole-file SHA-256.
    pub sha256: String,
    /// Expected byte length.
    pub size: u64,
    /// New item status.
    pub status: MigrationItemStatus,
    /// Confirmed target chat identifier.
    pub target_chat_id: Option<String>,
    /// Confirmed target message identifier.
    pub target_message_id: Option<String>,
    /// Confirmed target catalogue version.
    pub target_version: Option<u64>,
    /// Upload receipt path.
    pub receipt_path: Option<String>,
    /// Last item error.
    pub error: Option<String>,
}

/// Aggregate progress of one migration job.
#[derive(Debug, Clone, Serialize)]
pub struct MigrationSummary {
    /// Migration job identifier.
    pub job_id: i64,
    /// Number of recorded items.
    pub total_items: u64,
    /// Items still pending.
    pub pending_items: u64,
    /// Items uploaded but not verified.
    pub uploaded_items: u64,
    /// Items verified on the target.
    pub verified_items: u64,
    /// Items that failed.
    pub failed_items: u64,
    /// Items intentionally skipped.
    pub skipped_items: u64,
    /// Total expected bytes across all items.
    pub total_bytes: u64,
    /// Bytes of verified items.
    pub verified_bytes: u64,
}

fn now_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

fn valid_sha256(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn validate_account_id(value: &str, field: &str) -> Result<String> {
    let value = value.trim();
    if value.is_empty() || value.len() > 128 || value.chars().any(char::is_control) {
        return Err(Error::Invalid(format!("migration {field} is invalid")));
    }
    Ok(value.to_string())
}

pub(super) fn migrate(connection: &mut Connection) -> Result<()> {
    let version: i64 = connection.pragma_query_value(None, "user_version", |row| row.get(0))?;
    if version >= 11 {
        return Ok(());
    }
    let transaction = connection.transaction()?;
    transaction.execute_batch(
        "CREATE TABLE IF NOT EXISTS migration_jobs (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            source_account_id TEXT NOT NULL,
            target_account_id TEXT NOT NULL,
            path TEXT NOT NULL CHECK(path IN ('same_group_takeover','server_side_copy','download_reupload')),
            status TEXT NOT NULL CHECK(status IN ('planned','running','partial','completed','failed')),
            source_space_id TEXT,
            source_chat_id TEXT,
            target_space_id TEXT,
            target_chat_id TEXT,
            bundle_path TEXT,
            error TEXT,
            created_at INTEGER NOT NULL,
            updated_at INTEGER NOT NULL
        );
        CREATE TABLE IF NOT EXISTS migration_items (
            job_id INTEGER NOT NULL REFERENCES migration_jobs(id) ON DELETE CASCADE,
            source_path TEXT NOT NULL,
            target_path TEXT NOT NULL,
            sha256 TEXT NOT NULL,
            size INTEGER NOT NULL CHECK(size >= 0),
            status TEXT NOT NULL CHECK(status IN ('pending','uploaded','verified','failed','skipped')),
            target_chat_id TEXT,
            target_message_id TEXT,
            target_version INTEGER,
            receipt_path TEXT,
            error TEXT,
            updated_at INTEGER NOT NULL,
            PRIMARY KEY(job_id,source_path)
        );
        CREATE INDEX IF NOT EXISTS migration_items_job ON migration_items(job_id,status);",
    )?;
    transaction.pragma_update(None, "user_version", 11)?;
    transaction.commit()?;
    Ok(())
}

impl Engine {
    /// Create a persistent migration job after validating its selected path.
    pub fn create_migration_job(&mut self, input: &MigrationJobInput) -> Result<MigrationJob> {
        let source_account_id = validate_account_id(&input.source_account_id, "source account")?;
        let target_account_id = validate_account_id(&input.target_account_id, "target account")?;
        if source_account_id == target_account_id {
            return Err(Error::Invalid(
                "migration source and target accounts must differ".into(),
            ));
        }
        let source_space_id = input
            .source_space_id
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string);
        let target_space_id = input
            .target_space_id
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string);
        let source_chat_id = input
            .source_chat_id
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string);
        let target_chat_id = input
            .target_chat_id
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string);
        let now = now_seconds() as i64;
        self.connection.execute(
            "INSERT INTO migration_jobs(source_account_id,target_account_id,path,status,source_space_id,source_chat_id,target_space_id,target_chat_id,bundle_path,created_at,updated_at) VALUES(?1,?2,?3,'planned',?4,?5,?6,?7,?8,?9,?9)",
            params![
                source_account_id,
                target_account_id,
                input.path.as_str(),
                source_space_id,
                source_chat_id,
                target_space_id,
                target_chat_id,
                input.bundle_path,
                now
            ],
        )?;
        self.migration_job(self.connection.last_insert_rowid())
    }

    /// Return one migration job.
    pub fn migration_job(&self, id: i64) -> Result<MigrationJob> {
        self.connection
            .query_row(
                "SELECT id,source_account_id,target_account_id,path,status,source_space_id,source_chat_id,target_space_id,target_chat_id,bundle_path,error,created_at,updated_at FROM migration_jobs WHERE id=?1",
                [id],
                migration_job_row,
            )
            .optional()?
            .ok_or_else(|| Error::NotFound(format!("migration job {id}")))
    }

    /// List migration jobs newest first.
    pub fn migration_jobs(&self) -> Result<Vec<MigrationJob>> {
        let mut statement = self.connection.prepare(
            "SELECT id,source_account_id,target_account_id,path,status,source_space_id,source_chat_id,target_space_id,target_chat_id,bundle_path,error,created_at,updated_at FROM migration_jobs ORDER BY id DESC",
        )?;
        Ok(statement
            .query_map([], migration_job_row)?
            .collect::<std::result::Result<Vec<_>, _>>()?)
    }

    /// Update a migration job's status and last error.
    pub fn set_migration_job_status(
        &mut self,
        id: i64,
        status: MigrationJobStatus,
        error: Option<&str>,
    ) -> Result<MigrationJob> {
        let current = self.migration_job(id)?;
        if current.status == MigrationJobStatus::Completed
            && status != MigrationJobStatus::Completed
        {
            return Err(Error::Invalid(
                "completed migration jobs cannot be reopened".into(),
            ));
        }
        self.connection.execute(
            "UPDATE migration_jobs SET status=?2,error=?3,updated_at=?4 WHERE id=?1",
            params![id, status.as_str(), error, now_seconds() as i64],
        )?;
        self.migration_job(id)
    }

    /// Record or update one source-to-target mapping idempotently.
    pub fn record_migration_item(
        &mut self,
        job_id: i64,
        input: &MigrationItemInput,
    ) -> Result<MigrationItem> {
        let _ = self.migration_job(job_id)?;
        let source_path = normalize_path(&input.source_path)?;
        let target_path = normalize_path(&input.target_path)?;
        if !valid_sha256(&input.sha256) {
            return Err(Error::Invalid("invalid migration item digest".into()));
        }
        if input.target_version == Some(0) {
            return Err(Error::Invalid(
                "migration target version must be positive".into(),
            ));
        }
        if input.size > i64::MAX as u64 {
            return Err(Error::Invalid("migration item size is too large".into()));
        }
        let now = now_seconds() as i64;
        self.connection.execute(
            "INSERT INTO migration_items(job_id,source_path,target_path,sha256,size,status,target_chat_id,target_message_id,target_version,receipt_path,error,updated_at) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12) ON CONFLICT(job_id,source_path) DO UPDATE SET target_path=excluded.target_path,sha256=excluded.sha256,size=excluded.size,status=excluded.status,target_chat_id=excluded.target_chat_id,target_message_id=excluded.target_message_id,target_version=excluded.target_version,receipt_path=excluded.receipt_path,error=excluded.error,updated_at=excluded.updated_at",
            params![
                job_id,
                source_path,
                target_path,
                input.sha256.to_ascii_lowercase(),
                input.size as i64,
                input.status.as_str(),
                input.target_chat_id,
                input.target_message_id,
                input.target_version.map(|value| value as i64),
                input.receipt_path,
                input.error,
                now
            ],
        )?;
        self.migration_item(job_id, &source_path)
    }

    /// List all source-to-target mappings for a migration job.
    pub fn migration_items(&self, job_id: i64) -> Result<Vec<MigrationItem>> {
        let _ = self.migration_job(job_id)?;
        let mut statement = self.connection.prepare(
            "SELECT job_id,source_path,target_path,sha256,size,status,target_chat_id,target_message_id,target_version,receipt_path,error,updated_at FROM migration_items WHERE job_id=?1 ORDER BY source_path",
        )?;
        Ok(statement
            .query_map([job_id], migration_item_row)?
            .collect::<std::result::Result<Vec<_>, _>>()?)
    }

    /// Return aggregate progress for one migration job.
    pub fn migration_summary(&self, job_id: i64) -> Result<MigrationSummary> {
        let _ = self.migration_job(job_id)?;
        let items = self.migration_items(job_id)?;
        let mut summary = MigrationSummary {
            job_id,
            total_items: 0,
            pending_items: 0,
            uploaded_items: 0,
            verified_items: 0,
            failed_items: 0,
            skipped_items: 0,
            total_bytes: 0,
            verified_bytes: 0,
        };
        for item in items {
            summary.total_items += 1;
            summary.total_bytes = summary.total_bytes.saturating_add(item.size);
            match item.status {
                MigrationItemStatus::Pending => summary.pending_items += 1,
                MigrationItemStatus::Uploaded => summary.uploaded_items += 1,
                MigrationItemStatus::Verified => {
                    summary.verified_items += 1;
                    summary.verified_bytes = summary.verified_bytes.saturating_add(item.size);
                }
                MigrationItemStatus::Failed => summary.failed_items += 1,
                MigrationItemStatus::Skipped => summary.skipped_items += 1,
            }
        }
        Ok(summary)
    }

    fn migration_item(&self, job_id: i64, source_path: &str) -> Result<MigrationItem> {
        self.connection
            .query_row(
                "SELECT job_id,source_path,target_path,sha256,size,status,target_chat_id,target_message_id,target_version,receipt_path,error,updated_at FROM migration_items WHERE job_id=?1 AND source_path=?2",
                params![job_id, source_path],
                migration_item_row,
            )
            .map_err(Into::into)
    }
}

fn migration_job_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<MigrationJob> {
    let path: String = row.get(3)?;
    let path = MigrationPath::parse(&path).map_err(|_| {
        rusqlite::Error::FromSqlConversionFailure(
            3,
            rusqlite::types::Type::Text,
            Box::new(Error::Integrity("unknown migration path".into())),
        )
    })?;
    let status: String = row.get(4)?;
    let status = MigrationJobStatus::parse(&status).map_err(|_| {
        rusqlite::Error::FromSqlConversionFailure(
            4,
            rusqlite::types::Type::Text,
            Box::new(Error::Integrity("unknown migration job status".into())),
        )
    })?;
    Ok(MigrationJob {
        id: row.get(0)?,
        source_account_id: row.get(1)?,
        target_account_id: row.get(2)?,
        path,
        status,
        source_space_id: row.get(5)?,
        source_chat_id: row.get(6)?,
        target_space_id: row.get(7)?,
        target_chat_id: row.get(8)?,
        bundle_path: row.get(9)?,
        error: row.get(10)?,
        created_at: read_u64(row, 11)?,
        updated_at: read_u64(row, 12)?,
    })
}

fn migration_item_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<MigrationItem> {
    let status: String = row.get(5)?;
    let status = MigrationItemStatus::parse(&status).map_err(|_| {
        rusqlite::Error::FromSqlConversionFailure(
            5,
            rusqlite::types::Type::Text,
            Box::new(Error::Integrity("unknown migration item status".into())),
        )
    })?;
    Ok(MigrationItem {
        job_id: row.get(0)?,
        source_path: row.get(1)?,
        target_path: row.get(2)?,
        sha256: row.get(3)?,
        size: read_u64(row, 4)?,
        status,
        target_chat_id: row.get(6)?,
        target_message_id: row.get(7)?,
        target_version: row
            .get::<_, Option<i64>>(8)?
            .map(|value| value.max(0) as u64),
        receipt_path: row.get(9)?,
        error: row.get(10)?,
        updated_at: read_u64(row, 11)?,
    })
}
