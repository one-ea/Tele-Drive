//! M4 cross-device synchronization metadata.
//!
//! Tombstones record intentional local or remote deletions so later offline
//! plans can distinguish a deletion from a missing scan. Cursors provide a
//! durable hand-off point for future remote snapshot/event synchronization.

use super::*;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

/// Side on which a synchronization deletion occurred.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TombstoneSide {
    /// The local source file was moved to sync-trash.
    Local,
    /// The remote Telegram version was deleted.
    Remote,
}

impl TombstoneSide {
    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::Local => "local",
            Self::Remote => "remote",
        }
    }

    fn parse(value: &str) -> Result<Self> {
        match value {
            "local" => Ok(Self::Local),
            "remote" => Ok(Self::Remote),
            _ => Err(Error::Integrity("unknown tombstone side".into())),
        }
    }
}

/// One durable synchronization deletion record.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncTombstone {
    /// Repository-local tombstone identifier.
    pub id: i64,
    /// Synchronization profile that created the tombstone.
    pub profile_id: i64,
    /// Relative path within the profile.
    pub relative_path: String,
    /// Virtual remote path, if known.
    pub remote_path: Option<String>,
    /// Deleted side.
    pub side: TombstoneSide,
    /// Content digest before deletion, if known.
    pub content_sha256: Option<String>,
    /// Run that produced the deletion.
    pub run_id: i64,
    /// Stable reason code.
    pub reason: String,
    /// Deletion time in Unix seconds.
    pub deleted_at: u64,
}

/// Durable cursor hand-off for future remote snapshot/event synchronization.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncCursor {
    /// Synchronization profile identifier.
    pub profile_id: i64,
    /// Local scan cursor, currently represented by a run marker.
    pub local_cursor: String,
    /// Remote snapshot/event cursor, currently represented by a run marker.
    pub remote_cursor: String,
    /// Last cursor update time in Unix seconds.
    pub updated_at: u64,
    /// Run that advanced the cursor.
    pub run_id: i64,
}

/// Causal counter for one profile replica in a synchronization version vector.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SyncVersionVector {
    /// Profile identifier on the exporting device.
    pub profile_id: i64,
    /// Stable replica identifier (32 lowercase hexadecimal characters).
    pub replica_id: String,
    /// Monotonic counter for this replica and profile.
    pub counter: u64,
    /// Last local update time in Unix seconds.
    #[serde(default)]
    pub updated_at: u64,
}

/// Portable snapshot of synchronization metadata for another device.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncSnapshot {
    /// Stable snapshot format marker.
    pub format: String,
    /// Snapshot format version.
    pub version: u32,
    /// Creation time in Unix seconds.
    pub created_at: u64,
    /// Profiles and their metadata.
    pub profiles: Vec<SyncSnapshotProfile>,
    /// Synchronization baselines.
    pub states: Vec<SyncStateEntry>,
    /// Deletion tombstones.
    pub tombstones: Vec<SyncTombstone>,
    /// Synchronization cursors.
    pub cursors: Vec<SyncCursor>,
    /// Retained remote versions.
    pub remote_versions: Vec<RemoteVersion>,
    /// Account-bound directory mappings.
    pub directory_bindings: Vec<DirectoryBinding>,
    /// Human-readable operation history derived from completed runs.
    pub operations: Vec<SyncSnapshotOperation>,
    /// Versioned synchronization events after the exported cursor.
    #[serde(default)]
    pub events: Vec<SyncEvent>,
    /// Per-profile causal version vectors known to the exporting device.
    #[serde(default)]
    pub version_vectors: Vec<SyncVersionVector>,
}

/// Profile entry in a portable synchronization snapshot.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncSnapshotProfile {
    /// Original profile identifier on the exporting device.
    pub id: i64,
    /// Profile configuration.
    pub input: SyncProfileInput,
}

/// Auditable operation summary included in a synchronization snapshot.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncSnapshotOperation {
    /// Original run identifier.
    pub run_id: i64,
    /// Profile identifier on the exporting device.
    pub profile_id: i64,
    /// Run status.
    pub status: String,
    /// Run finish time, if available.
    pub finished_at: Option<u64>,
    /// Number of uploads, downloads, local deletes and remote deletes.
    pub uploads: u64,
    /// Number of downloads.
    pub downloads: u64,
    /// Number of local deletions.
    pub deletes_local: u64,
    /// Number of remote deletions.
    pub deletes_remote: u64,
    /// Number of conflicts.
    pub conflicts: u64,
}

/// One versioned synchronization event suitable for device exchange.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncEvent {
    /// Globally unique event identity preserved across device exchange.
    pub event_key: String,
    /// Monotonic repository event identifier.
    pub id: i64,
    /// Profile that produced the event.
    pub profile_id: i64,
    /// Event sequence within the profile.
    pub sequence: u64,
    /// Stable event kind such as `tombstone`, `cursor_advanced` or `run_completed`.
    pub kind: String,
    /// Relative path associated with the event, if any.
    pub relative_path: Option<String>,
    /// Content digest associated with the event, if any.
    pub content_sha256: Option<String>,
    /// Source run identifier, if any.
    pub run_id: Option<i64>,
    /// JSON-safe event details.
    pub details: String,
    /// Event creation time in Unix seconds.
    pub created_at: u64,
}

/// Input for creating or updating a background snapshot-pull watch.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncSnapshotWatchInput {
    /// Human-readable unique watch name.
    pub name: String,
    /// Telegram chat containing published synchronization snapshots.
    pub chat_id: i64,
    /// Optional device-local source root override for single-profile snapshots.
    pub local_root: Option<String>,
    /// Polling interval in seconds (1 to 604800).
    pub interval_seconds: u64,
    /// Maximum chat history pages inspected per pull (1 to 100).
    pub max_pages: u32,
    /// Whether background pulls are enabled.
    pub enabled: bool,
}

/// Persisted background snapshot-pull watch and its last result.
#[derive(Debug, Clone, Serialize)]
pub struct SyncSnapshotWatch {
    /// Repository-local watch identifier.
    pub id: i64,
    /// Human-readable unique watch name.
    pub name: String,
    /// Telegram chat containing published synchronization snapshots.
    pub chat_id: i64,
    /// Optional device-local source root override.
    pub local_root: Option<String>,
    /// Polling interval in seconds.
    pub interval_seconds: u64,
    /// Maximum chat history pages inspected per pull.
    pub max_pages: u32,
    /// Whether background pulls are enabled.
    pub enabled: bool,
    /// Creation time in Unix seconds.
    pub created_at: u64,
    /// Last configuration update time in Unix seconds.
    pub updated_at: u64,
    /// Last pull attempt time in Unix seconds.
    pub last_pull_at: Option<u64>,
    /// Last pull outcome: `completed` or `failed`.
    pub last_status: Option<String>,
    /// Last pull failure description, if any.
    pub last_error: Option<String>,
    /// Message identifier of the last successfully imported snapshot.
    pub last_message_id: Option<String>,
    /// SHA-256 of the last successfully imported snapshot.
    pub last_snapshot_sha256: Option<String>,
}

/// Input for creating or updating a periodic joint backup/administrator audit.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BackupAuditScheduleInput {
    /// Human-readable unique schedule name.
    pub name: String,
    /// Telegram chat of the storage space.
    pub chat_id: i64,
    /// User identifier checked as second administrator.
    pub user_id: i64,
    /// Audit interval in seconds (1 to 604800).
    pub interval_seconds: u64,
    /// Whether periodic audits are enabled.
    pub enabled: bool,
}

/// Persisted periodic joint audit schedule and last result summary.
#[derive(Debug, Clone, Serialize)]
pub struct BackupAuditSchedule {
    /// Repository-local schedule identifier.
    pub id: i64,
    /// Human-readable unique schedule name.
    pub name: String,
    /// Telegram chat of the storage space.
    pub chat_id: i64,
    /// User identifier checked as second administrator.
    pub user_id: i64,
    /// Audit interval in seconds.
    pub interval_seconds: u64,
    /// Whether periodic audits are enabled.
    pub enabled: bool,
    /// Creation time in Unix seconds.
    pub created_at: u64,
    /// Last configuration update time in Unix seconds.
    pub updated_at: u64,
    /// Last audit attempt time in Unix seconds.
    pub last_run_at: Option<u64>,
    /// Last audit status: `ok`, `warning` or `failed`.
    pub last_status: Option<String>,
    /// Last audit failure description, if any.
    pub last_error: Option<String>,
    /// Coverage basis points from the last completed audit.
    pub last_coverage_basis_points: Option<u32>,
    /// Number of alerts from the last completed audit.
    pub last_alert_count: Option<u32>,
}

/// One structured alert produced by a joint backup/administrator audit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupAuditAlert {
    /// Stable alert code.
    pub code: String,
    /// Severity: `warning` or `critical`.
    pub severity: String,
    /// Human-readable explanation.
    pub message: String,
}

/// Persisted joint audit run for history and alert review.
#[derive(Debug, Clone, Serialize)]
pub struct BackupAuditRun {
    /// Repository-local audit run identifier.
    pub id: i64,
    /// Schedule that produced the run, if any.
    pub schedule_id: Option<i64>,
    /// Check time in Unix seconds.
    pub checked_at: u64,
    /// Aggregate audit status: `ok` or `warning`.
    pub status: String,
    /// Effective local files covered by independent content backup.
    pub local_files: u64,
    /// Effective local content bytes.
    pub local_bytes: u64,
    /// Preserved local directories.
    pub directories: u64,
    /// Latest remote references observed.
    pub remote_references: u64,
    /// Remote references with local content.
    pub remote_covered: u64,
    /// Remote references without local content.
    pub remote_only: u64,
    /// Coverage ratio in basis points.
    pub coverage_basis_points: u32,
    /// Whether a second-administrator check was performed.
    pub second_admin_checked: bool,
    /// Whether the checked user can manage topics in the space.
    pub can_manage_space: Option<bool>,
    /// Structured alerts for this audit run.
    pub alerts: Vec<BackupAuditAlert>,
}

const SNAPSHOT_FORMAT: &str = "tele-drive-sync-snapshot";
const SNAPSHOT_VERSION: u32 = 1;

struct SyncEventBody {
    profile_id: i64,
    kind: String,
    details: String,
    relative_path: Option<String>,
    content_sha256: String,
}

fn validate_sync_snapshot(snapshot: &SyncSnapshot) -> Result<()> {
    let mut profile_ids = BTreeMap::new();
    let mut profile_names = std::collections::BTreeSet::new();
    for profile in &snapshot.profiles {
        if profile.id <= 0
            || profile.input.name.trim().is_empty()
            || profile.input.name.chars().count() > 100
            || profile.input.local_root.trim().is_empty()
            || profile.input.local_root.len() > 4096
            || profile.input.destination_root.trim().is_empty()
            || profile
                .input
                .interval_seconds
                .is_some_and(|interval| !(1..=604_800).contains(&interval))
            || crate::sync::validate_profile_schedule_and_filters(&profile.input).is_err()
            || !profile_names.insert(profile.input.name.to_lowercase())
        {
            return Err(Error::Integrity(
                "invalid or duplicate sync snapshot profile".into(),
            ));
        }
        profile_ids.insert(profile.id, profile.input.destination_root.as_str());
    }
    for state in &snapshot.states {
        if !profile_ids.contains_key(&state.profile_id)
            || !valid_sha256(&state.local_sha256)
            || !valid_sha256(&state.remote_sha256)
            || normalize_path(&format!("/{}", state.relative_path))?.trim_start_matches('/')
                != state.relative_path
            || normalize_path(&state.remote_path)? != state.remote_path
        {
            return Err(Error::Integrity("invalid sync snapshot baseline".into()));
        }
    }
    for tombstone in &snapshot.tombstones {
        if !profile_ids.contains_key(&tombstone.profile_id)
            || tombstone.relative_path.is_empty()
            || normalize_path(&format!("/{}", tombstone.relative_path))?.trim_start_matches('/')
                != tombstone.relative_path
            || tombstone
                .content_sha256
                .as_deref()
                .is_some_and(|digest| !valid_sha256(digest))
        {
            return Err(Error::Integrity("invalid sync snapshot tombstone".into()));
        }
    }
    for cursor in &snapshot.cursors {
        if !profile_ids.contains_key(&cursor.profile_id)
            || cursor.local_cursor.len() > 4096
            || cursor.remote_cursor.len() > 4096
        {
            return Err(Error::Integrity("invalid sync snapshot cursor".into()));
        }
    }
    let mut vector_keys = std::collections::BTreeSet::new();
    for vector in &snapshot.version_vectors {
        if !profile_ids.contains_key(&vector.profile_id)
            || !valid_replica_id(&vector.replica_id)
            || vector.counter > i64::MAX as u64
            || !vector_keys.insert((vector.profile_id, vector.replica_id.as_str()))
        {
            return Err(Error::Integrity(
                "invalid sync snapshot version vector".into(),
            ));
        }
    }
    let mut event_keys = std::collections::BTreeSet::new();
    for event in &snapshot.events {
        if !profile_ids.contains_key(&event.profile_id)
            || event.event_key.len() != 32
            || !event.event_key.bytes().all(|byte| byte.is_ascii_hexdigit())
            || event.kind.trim().is_empty()
            || event.kind.len() > 80
            || event.details.len() > 64 * 1024
            || !event_keys.insert(event.event_key.to_ascii_lowercase())
            || event
                .content_sha256
                .as_deref()
                .is_some_and(|digest| !valid_sha256(digest))
        {
            return Err(Error::Integrity("invalid sync snapshot event".into()));
        }
    }
    let mut operation_keys = std::collections::BTreeSet::new();
    for operation in &snapshot.operations {
        if !profile_ids.contains_key(&operation.profile_id)
            || operation.run_id <= 0
            || !operation_keys.insert((operation.profile_id, operation.run_id))
            || !matches!(operation.status.as_str(), "completed" | "partial")
        {
            return Err(Error::Integrity("invalid sync snapshot operation".into()));
        }
    }
    Ok(())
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

fn valid_replica_id(value: &str) -> bool {
    value.len() == 32 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// Create the schema v14 synchronization replica identity and version-vector
/// tables.
pub(super) fn migrate_version_vectors(connection: &mut Connection) -> Result<()> {
    let version: i64 = connection.pragma_query_value(None, "user_version", |row| row.get(0))?;
    if version >= 14 {
        return Ok(());
    }
    let transaction = connection.transaction()?;
    transaction.execute_batch(
        "CREATE TABLE IF NOT EXISTS sync_metadata (
            key TEXT PRIMARY KEY,
            value TEXT NOT NULL
        );
        CREATE TABLE IF NOT EXISTS sync_version_vectors (
            profile_id INTEGER NOT NULL REFERENCES sync_profiles(id) ON DELETE CASCADE,
            replica_id TEXT NOT NULL,
            counter INTEGER NOT NULL CHECK(counter >= 0),
            updated_at INTEGER NOT NULL,
            PRIMARY KEY(profile_id,replica_id)
        );",
    )?;
    transaction.pragma_update(None, "user_version", 14)?;
    transaction.commit()?;
    Ok(())
}

/// Create the schema v12 background snapshot-watch table.
pub(super) fn migrate_watches(connection: &mut Connection) -> Result<()> {
    let version: i64 = connection.pragma_query_value(None, "user_version", |row| row.get(0))?;
    if version >= 12 {
        return Ok(());
    }
    let transaction = connection.transaction()?;
    let has_schedule_time: i64 = transaction.query_row(
        "SELECT count(*) FROM pragma_table_info('sync_profiles') WHERE name='schedule_time'",
        [],
        |row| row.get(0),
    )?;
    if has_schedule_time == 0 {
        transaction.execute(
            "ALTER TABLE sync_profiles ADD COLUMN schedule_time TEXT",
            [],
        )?;
    }
    transaction.execute_batch(
        "CREATE TABLE IF NOT EXISTS sync_snapshot_watches (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            name TEXT NOT NULL UNIQUE,
            chat_id INTEGER NOT NULL CHECK(chat_id != 0),
            local_root TEXT,
            interval_seconds INTEGER NOT NULL CHECK(interval_seconds BETWEEN 1 AND 604800),
            max_pages INTEGER NOT NULL CHECK(max_pages BETWEEN 1 AND 100),
            enabled INTEGER NOT NULL DEFAULT 1,
            created_at INTEGER NOT NULL,
            updated_at INTEGER NOT NULL,
            last_pull_at INTEGER,
            last_status TEXT,
            last_error TEXT,
            last_message_id TEXT,
            last_snapshot_sha256 TEXT
        );
        CREATE TABLE IF NOT EXISTS backup_audit_schedules (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            name TEXT NOT NULL UNIQUE,
            chat_id INTEGER NOT NULL CHECK(chat_id != 0),
            user_id INTEGER NOT NULL CHECK(user_id > 0),
            interval_seconds INTEGER NOT NULL CHECK(interval_seconds BETWEEN 1 AND 604800),
            enabled INTEGER NOT NULL DEFAULT 1,
            created_at INTEGER NOT NULL,
            updated_at INTEGER NOT NULL,
            last_run_at INTEGER,
            last_status TEXT,
            last_error TEXT,
            last_coverage_basis_points INTEGER,
            last_alert_count INTEGER
        );
        CREATE TABLE IF NOT EXISTS backup_audit_runs (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            schedule_id INTEGER REFERENCES backup_audit_schedules(id) ON DELETE SET NULL,
            checked_at INTEGER NOT NULL,
            status TEXT NOT NULL CHECK(status IN ('ok','warning')),
            local_files INTEGER NOT NULL CHECK(local_files >= 0),
            local_bytes INTEGER NOT NULL CHECK(local_bytes >= 0),
            directories INTEGER NOT NULL CHECK(directories >= 0),
            remote_references INTEGER NOT NULL CHECK(remote_references >= 0),
            remote_covered INTEGER NOT NULL CHECK(remote_covered >= 0),
            remote_only INTEGER NOT NULL CHECK(remote_only >= 0),
            coverage_basis_points INTEGER NOT NULL CHECK(coverage_basis_points BETWEEN 0 AND 10000),
            second_admin_checked INTEGER NOT NULL,
            can_manage_space INTEGER,
            alerts_json TEXT NOT NULL
        );
        CREATE INDEX IF NOT EXISTS backup_audit_runs_checked ON backup_audit_runs(checked_at DESC,id DESC);",
    )?;
    transaction.pragma_update(None, "user_version", 12)?;
    transaction.commit()?;
    Ok(())
}

pub(super) fn migrate(connection: &mut Connection) -> Result<()> {
    let version: i64 = connection.pragma_query_value(None, "user_version", |row| row.get(0))?;
    if version >= 10 {
        return Ok(());
    }
    let transaction = connection.transaction()?;
    transaction.execute_batch(
        "CREATE TABLE IF NOT EXISTS sync_tombstones (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            profile_id INTEGER NOT NULL REFERENCES sync_profiles(id) ON DELETE CASCADE,
            relative_key TEXT NOT NULL,
            relative_path TEXT NOT NULL,
            remote_path TEXT,
            side TEXT NOT NULL CHECK(side IN ('local','remote')),
            content_sha256 TEXT,
            run_id INTEGER NOT NULL REFERENCES sync_runs(id) ON DELETE CASCADE,
            reason TEXT NOT NULL,
            deleted_at INTEGER NOT NULL,
            UNIQUE(profile_id,relative_key,side,content_sha256)
        );
        CREATE INDEX IF NOT EXISTS sync_tombstones_profile ON sync_tombstones(profile_id,deleted_at);
        CREATE TABLE IF NOT EXISTS sync_cursors (
            profile_id INTEGER PRIMARY KEY REFERENCES sync_profiles(id) ON DELETE CASCADE,
            local_cursor TEXT NOT NULL,
            remote_cursor TEXT NOT NULL,
            updated_at INTEGER NOT NULL,
            run_id INTEGER NOT NULL REFERENCES sync_runs(id) ON DELETE CASCADE
        );
        CREATE TABLE IF NOT EXISTS sync_events (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            profile_id INTEGER NOT NULL REFERENCES sync_profiles(id) ON DELETE CASCADE,
            sequence INTEGER NOT NULL,
            kind TEXT NOT NULL,
            relative_path TEXT,
            content_sha256 TEXT,
            run_id INTEGER REFERENCES sync_runs(id) ON DELETE SET NULL,
            details TEXT NOT NULL,
            created_at INTEGER NOT NULL,
            event_key TEXT NOT NULL UNIQUE,
            UNIQUE(profile_id,sequence)
        );",
    )?;
    transaction.pragma_update(None, "user_version", 10)?;
    transaction.commit()?;
    Ok(())
}

impl Engine {
    /// Append a versioned synchronization event to the local operation log.
    pub fn record_sync_event(
        &mut self,
        profile_id: i64,
        kind: &str,
        relative_path: Option<&str>,
        content_sha256: Option<&str>,
        run_id: Option<i64>,
        details: &str,
    ) -> Result<SyncEvent> {
        if kind.trim().is_empty() || kind.len() > 80 || details.len() > 64 * 1024 {
            return Err(Error::Invalid("invalid synchronization event".into()));
        }
        if content_sha256.is_some_and(|value| !valid_sha256(value)) {
            return Err(Error::Invalid(
                "invalid synchronization event digest".into(),
            ));
        }
        let sequence: i64 = self.connection.query_row(
            "SELECT COALESCE(MAX(sequence),0)+1 FROM sync_events WHERE profile_id=?1",
            [profile_id],
            |row| row.get(0),
        )?;
        let mut random_key = [0_u8; 16];
        getrandom::getrandom(&mut random_key)
            .map_err(|_| Error::Integrity("secure random source unavailable".into()))?;
        let event_key = hex(&random_key);
        self.connection.execute(
            "INSERT INTO sync_events(profile_id,sequence,kind,relative_path,content_sha256,run_id,details,created_at,event_key) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)",
            params![profile_id, sequence, kind, relative_path, content_sha256.map(str::to_ascii_lowercase), run_id, details, now_seconds() as i64, event_key],
        )?;
        self.sync_event(self.connection.last_insert_rowid())
    }

    /// List versioned synchronization events after a profile sequence.
    pub fn sync_events(&self, profile_id: i64, after_sequence: u64) -> Result<Vec<SyncEvent>> {
        if after_sequence > i64::MAX as u64 {
            return Err(Error::Invalid("sync event sequence is too large".into()));
        }
        let mut statement = self.connection.prepare(
            "SELECT id,profile_id,sequence,kind,relative_path,content_sha256,run_id,details,created_at,event_key FROM sync_events WHERE profile_id=?1 AND sequence>?2 ORDER BY sequence",
        )?;
        Ok(statement
            .query_map(params![profile_id, after_sequence as i64], |row| {
                Ok(SyncEvent {
                    event_key: row.get(9)?,
                    id: row.get(0)?,
                    profile_id: row.get(1)?,
                    sequence: read_u64(row, 2)?,
                    kind: row.get(3)?,
                    relative_path: row.get(4)?,
                    content_sha256: row.get(5)?,
                    run_id: row.get(6)?,
                    details: row.get(7)?,
                    created_at: read_u64(row, 8)?,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?)
    }

    fn sync_event(&self, id: i64) -> Result<SyncEvent> {
        self.connection.query_row(
            "SELECT id,profile_id,sequence,kind,relative_path,content_sha256,run_id,details,created_at,event_key FROM sync_events WHERE id=?1",
            [id],
            |row| Ok(SyncEvent {
                event_key: row.get(9)?,
                id: row.get(0)?, profile_id: row.get(1)?, sequence: read_u64(row, 2)?,
                kind: row.get(3)?, relative_path: row.get(4)?, content_sha256: row.get(5)?,
                run_id: row.get(6)?, details: row.get(7)?, created_at: read_u64(row, 8)?,
            }),
        ).map_err(Into::into)
    }

    /// Merge an externally received event while preserving its stable key.
    /// Duplicate keys are accepted only when the event body is identical.
    pub fn merge_sync_event(&mut self, profile_id: i64, event: &SyncEvent) -> Result<bool> {
        if event.event_key.len() != 32
            || !event.event_key.bytes().all(|byte| byte.is_ascii_hexdigit())
            || event.profile_id != profile_id
        {
            return Err(Error::Invalid(
                "invalid synchronization event identity".into(),
            ));
        }
        let existing: Option<SyncEventBody> = self
            .connection
            .query_row(
                "SELECT profile_id,kind,details,relative_path,COALESCE(content_sha256,'') FROM sync_events WHERE event_key=?1",
                [&event.event_key],
                |row| Ok(SyncEventBody {
                    profile_id: row.get(0)?,
                    kind: row.get(1)?,
                    details: row.get(2)?,
                    relative_path: row.get(3)?,
                    content_sha256: row.get(4)?,
                }),
            )
            .optional()?;
        if let Some(existing) = existing {
            if existing.profile_id != profile_id
                || existing.kind != event.kind
                || existing.details != event.details
                || existing.relative_path != event.relative_path
                || existing.content_sha256 != event.content_sha256.clone().unwrap_or_default()
            {
                return Err(Error::Conflict("sync event identity reused".into()));
            }
            return Ok(false);
        }
        let sequence: i64 = self.connection.query_row(
            "SELECT COALESCE(MAX(sequence),0)+1 FROM sync_events WHERE profile_id=?1",
            [profile_id],
            |row| row.get(0),
        )?;
        self.connection.execute(
            "INSERT INTO sync_events(profile_id,sequence,kind,relative_path,content_sha256,run_id,details,created_at,event_key) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)",
            params![profile_id, sequence, event.kind, event.relative_path, event.content_sha256, Option::<i64>::None, event.details, event.created_at as i64, event.event_key],
        )?;
        Ok(true)
    }

    fn snapshot_run_id(&mut self, profile_id: i64) -> Result<i64> {
        let profile = self.sync_profile(profile_id)?;
        let now = now_seconds() as i64;
        let mode = match profile.mode {
            SyncMode::Backup => "backup",
            SyncMode::Mirror => "mirror",
            SyncMode::TwoWay => "two_way",
        };
        self.connection.execute(
            "INSERT INTO sync_runs(profile_id,mode,status,planned_at,started_at,finished_at) VALUES(?1,?2,'completed',?3,?3,?3)",
            params![profile_id, mode, now],
        )?;
        Ok(self.connection.last_insert_rowid())
    }

    /// Export profiles, baselines, tombstones, cursors, remote versions and
    /// operation summaries to a portable JSON snapshot.
    pub fn export_sync_snapshot(&self, destination: &Path) -> Result<SyncSnapshot> {
        if destination.exists() {
            return Err(Error::Conflict(destination.display().to_string()));
        }
        let profiles = self
            .sync_profiles()?
            .into_iter()
            .map(|profile| SyncSnapshotProfile {
                id: profile.id,
                input: SyncProfileInput {
                    name: profile.name,
                    local_root: profile.local_root,
                    destination_root: profile.destination_root,
                    mode: profile.mode,
                    allow_delete: profile.allow_delete,
                    allow_mass_delete: profile.allow_mass_delete,
                    interval_seconds: profile.interval_seconds,
                    schedule_time: profile.schedule_time.clone(),
                    schedule_cron: profile.schedule_cron.clone(),
                    include_patterns: profile.include_patterns.clone(),
                    exclude_patterns: profile.exclude_patterns.clone(),
                    enabled: profile.enabled,
                },
            })
            .collect::<Vec<_>>();
        let mut states = Vec::new();
        let mut tombstones = Vec::new();
        let mut cursors = Vec::new();
        for profile in &profiles {
            states.extend(self.sync_states(profile.id)?);
            tombstones.extend(self.sync_tombstones(profile.id)?);
            if let Some(cursor) = self.sync_cursor(profile.id)? {
                cursors.push(cursor);
            }
        }
        let operations = self
            .sync_runs(None)?
            .into_iter()
            .filter(|run| {
                run.status == SyncRunStatus::Completed || run.status == SyncRunStatus::Partial
            })
            .map(|run| SyncSnapshotOperation {
                run_id: run.id,
                profile_id: run.profile_id,
                status: format!("{:?}", run.status).to_ascii_lowercase(),
                finished_at: run.finished_at,
                uploads: run.uploads,
                downloads: run.downloads,
                deletes_local: run.deletes_local,
                deletes_remote: run.deletes_remote,
                conflicts: run.conflicts,
            })
            .collect();
        let mut events = Vec::new();
        for profile in &profiles {
            events.extend(self.sync_events(profile.id, 0)?);
        }
        let version_vectors = self.sync_version_vectors()?;
        let snapshot = SyncSnapshot {
            format: SNAPSHOT_FORMAT.into(),
            version: SNAPSHOT_VERSION,
            created_at: now_seconds(),
            profiles,
            states,
            tombstones,
            cursors,
            remote_versions: self.remote_versions()?,
            directory_bindings: self.directory_bindings()?,
            operations,
            events,
            version_vectors,
        };
        let bytes = serde_json::to_vec_pretty(&snapshot)
            .map_err(|_| Error::Integrity("unable to serialize sync snapshot".into()))?;
        let parent = destination
            .parent()
            .filter(|path| !path.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        fs::create_dir_all(parent)?;
        let mut temporary = tempfile::NamedTempFile::new_in(parent)?;
        use std::io::Write;
        temporary.write_all(&bytes)?;
        temporary.as_file().sync_all()?;
        temporary.persist_noclobber(destination).map_err(|error| {
            if error.error.kind() == std::io::ErrorKind::AlreadyExists {
                Error::Conflict(destination.display().to_string())
            } else {
                Error::Io(error.error)
            }
        })?;
        Ok(snapshot)
    }

    /// Import a synchronization snapshot using profile-name identity.
    /// Existing baselines and tombstones are merged idempotently. A profile
    /// with the same name must have the same roots and mode to avoid silently
    /// applying another device's state to a different destination.
    pub fn import_sync_snapshot(&mut self, source: &Path) -> Result<SyncSnapshot> {
        self.import_sync_snapshot_with_local_root(source, None)
    }

    /// Load and validate a synchronization snapshot without opening a
    /// repository, for remote publication or inspection.
    pub fn load_sync_snapshot(source: &Path) -> Result<SyncSnapshot> {
        let snapshot: SyncSnapshot = serde_json::from_slice(&fs::read(source)?)
            .map_err(|_| Error::Integrity("invalid sync snapshot JSON".into()))?;
        if snapshot.format != SNAPSHOT_FORMAT || snapshot.version != SNAPSHOT_VERSION {
            return Err(Error::Integrity("unsupported sync snapshot".into()));
        }
        validate_sync_snapshot(&snapshot)?;
        Ok(snapshot)
    }

    /// Import a single-profile snapshot while assigning a device-local source
    /// root. This avoids carrying an unavailable filesystem path from the
    /// exporting device onto a new device.
    pub fn import_sync_snapshot_with_local_root(
        &mut self,
        source: &Path,
        local_root: Option<&Path>,
    ) -> Result<SyncSnapshot> {
        let mut snapshot = Self::load_sync_snapshot(source)?;
        if let Some(local_root) = local_root {
            if snapshot.profiles.len() != 1 {
                return Err(Error::Invalid(
                    "local root override requires a single-profile snapshot".into(),
                ));
            }
            let local_root = local_root
                .canonicalize()
                .map_err(|_| Error::Invalid("sync snapshot local root must exist".into()))?;
            if !local_root.is_dir() {
                return Err(Error::Invalid(
                    "sync snapshot local root must be a directory".into(),
                ));
            }
            snapshot.profiles[0].input.local_root = local_root.to_string_lossy().into_owned();
        }
        validate_sync_snapshot(&snapshot)?;
        self.connection
            .execute_batch("SAVEPOINT sync_snapshot_import")?;
        let result = (|| {
            let mut profile_ids = BTreeMap::new();
            for entry in &snapshot.profiles {
                let existing = self
                    .sync_profiles()?
                    .into_iter()
                    .find(|profile| profile.name == entry.input.name);
                let id = if let Some(profile) = existing {
                    if profile.destination_root != normalize_path(&entry.input.destination_root)?
                        || profile.mode != entry.input.mode
                    {
                        return Err(Error::Conflict(format!(
                            "sync profile {}",
                            entry.input.name
                        )));
                    }
                    profile.id
                } else {
                    self.save_sync_profile(None, &entry.input)?.id
                };
                profile_ids.insert(entry.id, id);
            }
            self.import_directory_bindings(&snapshot.directory_bindings)?;
            let existing_versions = self.remote_versions()?;
            for incoming in &snapshot.remote_versions {
                if let Some(existing) = existing_versions.iter().find(|entry| {
                    entry.path.eq_ignore_ascii_case(&incoming.path)
                        && entry.version == incoming.version
                }) && existing != incoming
                {
                    return Err(Error::Conflict(format!(
                        "remote version {}#{}",
                        incoming.path, incoming.version
                    )));
                }
            }
            self.import_remote_index(&[], &snapshot.remote_versions)?;
            for state in &snapshot.states {
                if let Some(profile_id) = profile_ids.get(&state.profile_id) {
                    let existing = self
                        .sync_states(*profile_id)?
                        .into_iter()
                        .find(|current| current.relative_key == state.relative_key);
                    match existing {
                        None => self.record_sync_state(
                            *profile_id,
                            &state.relative_path,
                            &state.local_sha256,
                            &state.remote_sha256,
                            &state.remote_path,
                        )?,
                        Some(current)
                            if current
                                .local_sha256
                                .eq_ignore_ascii_case(&state.local_sha256)
                                && current
                                    .remote_sha256
                                    .eq_ignore_ascii_case(&state.remote_sha256)
                                && current.remote_path.eq_ignore_ascii_case(&state.remote_path) => {
                        }
                        Some(current) => {
                            let details = serde_json::json!({
                                "existing_local_sha256": current.local_sha256,
                                "existing_remote_sha256": current.remote_sha256,
                                "incoming_local_sha256": state.local_sha256,
                                "incoming_remote_sha256": state.remote_sha256,
                                "existing_remote_path": current.remote_path,
                                "incoming_remote_path": state.remote_path,
                            })
                            .to_string();
                            self.record_sync_event(
                                *profile_id,
                                "baseline_merge_conflict",
                                Some(&state.relative_path),
                                None,
                                None,
                                &details,
                            )?;
                        }
                    }
                }
            }
            let mut imported_run_ids = BTreeMap::new();
            for tombstone in &snapshot.tombstones {
                if let Some(profile_id) = profile_ids.get(&tombstone.profile_id) {
                    let run_id = if let Some(run_id) = imported_run_ids.get(profile_id) {
                        *run_id
                    } else {
                        let run_id = self.snapshot_run_id(*profile_id)?;
                        imported_run_ids.insert(*profile_id, run_id);
                        run_id
                    };
                    self.record_sync_tombstone(
                        *profile_id,
                        &tombstone.relative_path,
                        tombstone.remote_path.as_deref(),
                        tombstone.side,
                        tombstone.content_sha256.as_deref(),
                        run_id,
                        &tombstone.reason,
                    )?;
                }
            }
            for cursor in &snapshot.cursors {
                if let Some(profile_id) = profile_ids.get(&cursor.profile_id) {
                    let current_cursor = self.sync_cursor(*profile_id)?;
                    let run_id = if let Some(run_id) = self
                        .sync_runs(Some(*profile_id))?
                        .into_iter()
                        .find(|run| run.status == SyncRunStatus::Completed)
                        .map(|run| run.id)
                    {
                        run_id
                    } else {
                        self.snapshot_run_id(*profile_id)?
                    };
                    match current_cursor {
                        None => {
                            self.set_sync_cursor_inner(
                                *profile_id,
                                &cursor.local_cursor,
                                &cursor.remote_cursor,
                                run_id,
                                false,
                            )?;
                        }
                        Some(current)
                            if current.local_cursor == cursor.local_cursor
                                && current.remote_cursor == cursor.remote_cursor => {}
                        Some(current) => {
                            let details = serde_json::json!({
                                "existing_local_cursor": current.local_cursor,
                                "existing_remote_cursor": current.remote_cursor,
                                "incoming_local_cursor": cursor.local_cursor,
                                "incoming_remote_cursor": cursor.remote_cursor,
                            })
                            .to_string();
                            self.record_sync_event(
                                *profile_id,
                                "cursor_merge_conflict",
                                None,
                                None,
                                Some(run_id),
                                &details,
                            )?;
                        }
                    }
                }
            }
            for event in &snapshot.events {
                if let Some(profile_id) = profile_ids.get(&event.profile_id) {
                    let mut imported = event.clone();
                    imported.profile_id = *profile_id;
                    self.merge_sync_event(*profile_id, &imported)?;
                }
            }
            let mut incoming_vectors: BTreeMap<i64, BTreeMap<String, u64>> = BTreeMap::new();
            for vector in &snapshot.version_vectors {
                incoming_vectors
                    .entry(vector.profile_id)
                    .or_default()
                    .insert(vector.replica_id.clone(), vector.counter);
            }
            for entry in &snapshot.profiles {
                let Some(profile_id) = profile_ids.get(&entry.id) else {
                    continue;
                };
                let incoming = incoming_vectors.get(&entry.id).cloned().unwrap_or_default();
                if let Some((relation, local_counter, replica_id)) =
                    self.merge_sync_version_vector(*profile_id, &incoming)?
                {
                    let details = serde_json::json!({
                        "relation": relation,
                        "local_replica_id": replica_id,
                        "local_counter": local_counter,
                        "incoming_replicas": incoming.len(),
                    })
                    .to_string();
                    self.record_sync_event(
                        *profile_id,
                        "version_vector_merge",
                        None,
                        None,
                        None,
                        &details,
                    )?;
                }
            }
            Ok(snapshot)
        })();
        match result {
            Ok(snapshot) => {
                self.connection
                    .execute_batch("RELEASE SAVEPOINT sync_snapshot_import")?;
                Ok(snapshot)
            }
            Err(error) => {
                self.connection.execute_batch(
                    "ROLLBACK TO SAVEPOINT sync_snapshot_import; RELEASE SAVEPOINT sync_snapshot_import",
                )?;
                Err(error)
            }
        }
    }

    /// Record a synchronization deletion tombstone idempotently.
    #[expect(
        clippy::too_many_arguments,
        reason = "Tombstone fields are explicit for audit logging"
    )]
    pub fn record_sync_tombstone(
        &mut self,
        profile_id: i64,
        relative_path: &str,
        remote_path: Option<&str>,
        side: TombstoneSide,
        content_sha256: Option<&str>,
        run_id: i64,
        reason: &str,
    ) -> Result<SyncTombstone> {
        let normalized = normalize_path(&format!("/{relative_path}"))?;
        let relative_path = normalized.trim_start_matches('/');
        if content_sha256.is_some_and(|value| !valid_sha256(value)) {
            return Err(Error::Invalid("invalid tombstone digest".into()));
        }
        let content_sha256 = content_sha256.map(str::to_ascii_lowercase);
        let now = now_seconds();
        let inserted = self.connection.execute(
            "INSERT OR IGNORE INTO sync_tombstones(profile_id,relative_key,relative_path,remote_path,side,content_sha256,run_id,reason,deleted_at) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)",
            params![
                profile_id,
                comparison_key(relative_path),
                relative_path,
                remote_path,
                side.as_str(),
                content_sha256,
                run_id,
                reason,
                now as i64
            ],
        )?;
        let tombstone = self.connection
            .query_row(
                "SELECT id,profile_id,relative_path,remote_path,side,content_sha256,run_id,reason,deleted_at FROM sync_tombstones WHERE profile_id=?1 AND relative_key=?2 AND side=?3 AND ((content_sha256=?4) OR (content_sha256 IS NULL AND ?4 IS NULL)) ORDER BY id DESC LIMIT 1",
                params![profile_id, comparison_key(relative_path), side.as_str(), content_sha256.as_deref()],
                |row| {
                    let side_value: String = row.get(4)?;
                    let side_value = TombstoneSide::parse(&side_value).map_err(|_| {
                        rusqlite::Error::FromSqlConversionFailure(
                            4,
                            rusqlite::types::Type::Text,
                            Box::new(Error::Integrity("unknown tombstone side".into())),
                        )
                    })?;
                    Ok(SyncTombstone {
                        id: row.get(0)?,
                        profile_id: row.get(1)?,
                        relative_path: row.get(2)?,
                        remote_path: row.get(3)?,
                        side: side_value,
                        content_sha256: row.get(5)?,
                        run_id: row.get(6)?,
                        reason: row.get(7)?,
                        deleted_at: read_u64(row, 8)?,
                    })
                },
            )?;
        if inserted > 0 {
            let details = serde_json::json!({
                "side": side.as_str(),
                "remote_path": remote_path,
                "reason": reason,
            })
            .to_string();
            self.record_sync_event(
                profile_id,
                "tombstone_recorded",
                Some(relative_path),
                content_sha256.as_deref(),
                Some(run_id),
                &details,
            )?;
        }
        Ok(tombstone)
    }

    /// List synchronization tombstones newest first.
    pub fn sync_tombstones(&self, profile_id: i64) -> Result<Vec<SyncTombstone>> {
        let mut statement = self.connection.prepare(
            "SELECT id,profile_id,relative_path,remote_path,side,content_sha256,run_id,reason,deleted_at FROM sync_tombstones WHERE profile_id=?1 ORDER BY deleted_at DESC,id DESC",
        )?;
        Ok(statement
            .query_map([profile_id], |row| {
                let side: String = row.get(4)?;
                let side = TombstoneSide::parse(&side).map_err(|_| {
                    rusqlite::Error::FromSqlConversionFailure(
                        4,
                        rusqlite::types::Type::Text,
                        Box::new(Error::Integrity("unknown tombstone side".into())),
                    )
                })?;
                Ok(SyncTombstone {
                    id: row.get(0)?,
                    profile_id: row.get(1)?,
                    relative_path: row.get(2)?,
                    remote_path: row.get(3)?,
                    side,
                    content_sha256: row.get(5)?,
                    run_id: row.get(6)?,
                    reason: row.get(7)?,
                    deleted_at: read_u64(row, 8)?,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?)
    }

    /// Advance a profile's local and remote synchronization cursors.
    pub fn set_sync_cursor(
        &mut self,
        profile_id: i64,
        local_cursor: &str,
        remote_cursor: &str,
        run_id: i64,
    ) -> Result<SyncCursor> {
        self.set_sync_cursor_inner(profile_id, local_cursor, remote_cursor, run_id, true)
    }

    fn set_sync_cursor_inner(
        &mut self,
        profile_id: i64,
        local_cursor: &str,
        remote_cursor: &str,
        run_id: i64,
        bump_version_vector: bool,
    ) -> Result<SyncCursor> {
        if local_cursor.len() > 4096 || remote_cursor.len() > 4096 {
            return Err(Error::Invalid("sync cursor is too long".into()));
        }
        let now = now_seconds();
        self.connection.execute(
            "INSERT INTO sync_cursors(profile_id,local_cursor,remote_cursor,updated_at,run_id) VALUES(?1,?2,?3,?4,?5) ON CONFLICT(profile_id) DO UPDATE SET local_cursor=excluded.local_cursor,remote_cursor=excluded.remote_cursor,updated_at=excluded.updated_at,run_id=excluded.run_id",
            params![profile_id, local_cursor, remote_cursor, now as i64, run_id],
        )?;
        let cursor = self
            .sync_cursor(profile_id)?
            .ok_or_else(|| Error::Integrity("sync cursor was not persisted".into()))?;
        let details = serde_json::json!({
            "local_cursor": cursor.local_cursor,
            "remote_cursor": cursor.remote_cursor,
        })
        .to_string();
        self.record_sync_event(
            profile_id,
            "cursor_advanced",
            None,
            None,
            Some(run_id),
            &details,
        )?;
        if bump_version_vector {
            self.bump_local_sync_vector(profile_id)?;
        }
        Ok(cursor)
    }

    /// Return this repository's persistent replica identifier. The identifier
    /// is generated once and stored in the repository database.
    pub fn sync_replica_id(&self) -> Result<String> {
        self.local_replica_id()
    }

    fn local_replica_id(&self) -> Result<String> {
        if let Some(existing) = self
            .connection
            .query_row(
                "SELECT value FROM sync_metadata WHERE key='local_replica_id'",
                [],
                |row| row.get::<_, String>(0),
            )
            .optional()?
        {
            return Ok(existing);
        }
        let mut random = [0_u8; 16];
        getrandom::getrandom(&mut random)
            .map_err(|_| Error::Integrity("secure random source unavailable".into()))?;
        let generated = hex(&random);
        self.connection.execute(
            "INSERT OR IGNORE INTO sync_metadata(key,value) VALUES('local_replica_id',?1)",
            [&generated],
        )?;
        self.connection
            .query_row(
                "SELECT value FROM sync_metadata WHERE key='local_replica_id'",
                [],
                |row| row.get(0),
            )
            .map_err(Into::into)
    }

    fn bump_local_sync_vector(&self, profile_id: i64) -> Result<u64> {
        let replica_id = self.local_replica_id()?;
        let now = now_seconds() as i64;
        self.connection.execute(
            "INSERT INTO sync_version_vectors(profile_id,replica_id,counter,updated_at) VALUES(?1,?2,1,?3)
             ON CONFLICT(profile_id,replica_id) DO UPDATE SET counter=counter+1,updated_at=excluded.updated_at",
            params![profile_id, replica_id, now],
        )?;
        self.connection
            .query_row(
                "SELECT counter FROM sync_version_vectors WHERE profile_id=?1 AND replica_id=?2",
                params![profile_id, replica_id],
                |row| row.get::<_, i64>(0),
            )
            .map(|counter| counter.max(0) as u64)
            .map_err(Into::into)
    }

    /// Return the known causal version vector for one synchronization profile.
    pub fn sync_version_vector(&self, profile_id: i64) -> Result<BTreeMap<String, u64>> {
        let replica_id = self.local_replica_id()?;
        self.connection.execute(
            "INSERT OR IGNORE INTO sync_version_vectors(profile_id,replica_id,counter,updated_at) VALUES(?1,?2,0,?3)",
            params![profile_id, replica_id, now_seconds() as i64],
        )?;
        let mut statement = self.connection.prepare(
            "SELECT replica_id,counter FROM sync_version_vectors WHERE profile_id=?1 ORDER BY replica_id",
        )?;
        let rows = statement.query_map([profile_id], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        })?;
        let mut vector = BTreeMap::new();
        for row in rows {
            let (replica, counter) = row?;
            vector.insert(replica, counter.max(0) as u64);
        }
        Ok(vector)
    }

    /// Return all persisted synchronization version-vector entries.
    pub fn sync_version_vectors(&self) -> Result<Vec<SyncVersionVector>> {
        let profiles = self.sync_profiles()?;
        let mut vectors = Vec::new();
        for profile in profiles {
            let replica_id = self.local_replica_id()?;
            self.connection.execute(
                "INSERT OR IGNORE INTO sync_version_vectors(profile_id,replica_id,counter,updated_at) VALUES(?1,?2,0,?3)",
                params![profile.id, replica_id, now_seconds() as i64],
            )?;
            let mut statement = self.connection.prepare(
                "SELECT replica_id,counter,updated_at FROM sync_version_vectors WHERE profile_id=?1 ORDER BY replica_id",
            )?;
            let rows = statement.query_map([profile.id], |row| {
                Ok(SyncVersionVector {
                    profile_id: profile.id,
                    replica_id: row.get(0)?,
                    counter: row.get::<_, i64>(1)?.max(0) as u64,
                    updated_at: row.get::<_, i64>(2)?.max(0) as u64,
                })
            })?;
            for row in rows {
                vectors.push(row?);
            }
        }
        Ok(vectors)
    }

    /// Merge incoming counters by component-wise maximum and bump the local
    /// replica counter when new causal knowledge was applied. Returns the
    /// relation, new local counter and local replica id when anything changed.
    fn merge_sync_version_vector(
        &self,
        profile_id: i64,
        incoming: &BTreeMap<String, u64>,
    ) -> Result<Option<(&'static str, u64, String)>> {
        let local = self.sync_version_vector(profile_id)?;
        let mut incoming_greater = false;
        let mut local_greater = false;
        for (replica, counter) in incoming {
            let current = local.get(replica).copied().unwrap_or(0);
            if *counter > current {
                incoming_greater = true;
            } else if *counter < current {
                local_greater = true;
            }
        }
        for (replica, counter) in &local {
            if !incoming.contains_key(replica) && *counter > 0 {
                local_greater = true;
            }
        }
        if !incoming_greater {
            return Ok(None);
        }
        let relation = if local_greater {
            "concurrent"
        } else {
            "fast_forward"
        };
        let now = now_seconds() as i64;
        for (replica, counter) in incoming {
            if *counter > i64::MAX as u64 {
                return Err(Error::Invalid(
                    "version vector counter exceeds supported range".into(),
                ));
            }
            self.connection.execute(
                "INSERT INTO sync_version_vectors(profile_id,replica_id,counter,updated_at) VALUES(?1,?2,?3,?4)
                 ON CONFLICT(profile_id,replica_id) DO UPDATE SET counter=excluded.counter,updated_at=excluded.updated_at
                 WHERE excluded.counter > sync_version_vectors.counter",
                params![profile_id, replica, *counter as i64, now],
            )?;
        }
        let local_counter = self.bump_local_sync_vector(profile_id)?;
        let replica_id = self.local_replica_id()?;
        Ok(Some((relation, local_counter, replica_id)))
    }

    /// Retain only the newest `keep_per_profile` synchronization events for
    /// each profile. Every profile always keeps its newest event so snapshot
    /// and audit cursors remain inspectable.
    pub fn prune_sync_events(&mut self, keep_per_profile: u64) -> Result<u64> {
        if keep_per_profile == 0 || keep_per_profile > i64::MAX as u64 {
            return Err(Error::Invalid(
                "sync event retention must keep at least one event".into(),
            ));
        }
        let keep_per_profile = keep_per_profile as usize;
        let transaction = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut statement = transaction
            .prepare("SELECT id,profile_id FROM sync_events ORDER BY profile_id,sequence DESC")?;
        let rows: Vec<(i64, i64)> = statement
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        drop(statement);
        let mut removed = 0_u64;
        let mut current_profile = -1_i64;
        let mut rank = 0_usize;
        for (id, profile_id) in rows {
            if profile_id != current_profile {
                current_profile = profile_id;
                rank = 0;
            }
            if rank >= keep_per_profile {
                removed += transaction.execute("DELETE FROM sync_events WHERE id=?1", [id])? as u64;
            }
            rank += 1;
        }
        transaction.commit()?;
        Ok(removed)
    }

    /// Retain only the newest `keep_versions` remote versions per path.
    ///
    /// The newest version of every path is always retained; `keep_versions`
    /// must be at least one. Removed historical rows no longer appear in
    /// catalogue exports or recovery packages.
    pub fn prune_remote_history(&mut self, keep_versions: u64) -> Result<u64> {
        if keep_versions == 0 || keep_versions > i64::MAX as u64 {
            return Err(Error::Invalid(
                "history retention must keep at least one version".into(),
            ));
        }
        let keep_versions = keep_versions as usize;
        let transaction = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut statement = transaction.prepare(
            "SELECT path_key,version FROM remote_versions ORDER BY path_key,version DESC",
        )?;
        let rows: Vec<(String, i64)> = statement
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        drop(statement);
        let mut removed = 0_u64;
        let mut current_key = String::new();
        let mut rank = 0_usize;
        for (path_key, version) in rows {
            if path_key != current_key {
                current_key = path_key.clone();
                rank = 0;
            }
            if rank >= keep_versions {
                removed += transaction.execute(
                    "DELETE FROM remote_versions WHERE path_key=?1 AND version=?2",
                    params![path_key, version],
                )? as u64;
            }
            rank += 1;
        }
        transaction.commit()?;
        Ok(removed)
    }

    /// Read a profile's synchronization cursor, if it has run successfully.
    pub fn sync_cursor(&self, profile_id: i64) -> Result<Option<SyncCursor>> {
        Ok(self
            .connection
            .query_row(
                "SELECT profile_id,local_cursor,remote_cursor,updated_at,run_id FROM sync_cursors WHERE profile_id=?1",
                [profile_id],
                |row| {
                    Ok(SyncCursor {
                        profile_id: row.get(0)?,
                        local_cursor: row.get(1)?,
                        remote_cursor: row.get(2)?,
                        updated_at: read_u64(row, 3)?,
                        run_id: row.get(4)?,
                    })
                },
            )
            .optional()?)
    }

    /// Create or update a background snapshot-pull watch.
    pub fn save_sync_snapshot_watch(
        &mut self,
        id: Option<i64>,
        input: &SyncSnapshotWatchInput,
    ) -> Result<SyncSnapshotWatch> {
        let name = input.name.trim();
        if name.is_empty() || name.chars().count() > 100 {
            return Err(Error::Invalid("snapshot watch name is invalid".into()));
        }
        if input.chat_id == 0 {
            return Err(Error::Invalid("snapshot watch chat is invalid".into()));
        }
        if !(1..=604_800).contains(&input.interval_seconds) {
            return Err(Error::Invalid(
                "snapshot watch interval must be between 1 and 604800 seconds".into(),
            ));
        }
        if !(1..=100).contains(&input.max_pages) {
            return Err(Error::Invalid(
                "snapshot watch max pages must be between 1 and 100".into(),
            ));
        }
        let local_root = input
            .local_root
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string);
        if local_root
            .as_ref()
            .is_some_and(|value| value.len() > 4096 || value.chars().any(char::is_control))
        {
            return Err(Error::Invalid(
                "snapshot watch local root is invalid".into(),
            ));
        }
        let now = now_seconds() as i64;
        match id {
            Some(id) => {
                let changed = self.connection.execute(
                    "UPDATE sync_snapshot_watches SET name=?2,chat_id=?3,local_root=?4,interval_seconds=?5,max_pages=?6,enabled=?7,updated_at=?8 WHERE id=?1",
                    params![
                        id,
                        name,
                        input.chat_id,
                        local_root,
                        input.interval_seconds as i64,
                        i64::from(input.max_pages),
                        input.enabled,
                        now
                    ],
                )?;
                if changed == 0 {
                    return Err(Error::NotFound(format!("sync snapshot watch {id}")));
                }
                self.sync_snapshot_watch(id)
            }
            None => {
                self.connection.execute(
                    "INSERT INTO sync_snapshot_watches(name,chat_id,local_root,interval_seconds,max_pages,enabled,created_at,updated_at) VALUES(?1,?2,?3,?4,?5,?6,?7,?7)",
                    params![
                        name,
                        input.chat_id,
                        local_root,
                        input.interval_seconds as i64,
                        i64::from(input.max_pages),
                        input.enabled,
                        now
                    ],
                )?;
                self.sync_snapshot_watch(self.connection.last_insert_rowid())
            }
        }
    }

    /// List snapshot-pull watches in identifier order.
    pub fn sync_snapshot_watches(&self) -> Result<Vec<SyncSnapshotWatch>> {
        let mut statement = self.connection.prepare(
            "SELECT id,name,chat_id,local_root,interval_seconds,max_pages,enabled,created_at,updated_at,last_pull_at,last_status,last_error,last_message_id,last_snapshot_sha256 FROM sync_snapshot_watches ORDER BY id",
        )?;
        Ok(statement
            .query_map([], sync_snapshot_watch_row)?
            .collect::<std::result::Result<Vec<_>, _>>()?)
    }

    /// Return one snapshot-pull watch.
    pub fn sync_snapshot_watch(&self, id: i64) -> Result<SyncSnapshotWatch> {
        self.connection
            .query_row(
                "SELECT id,name,chat_id,local_root,interval_seconds,max_pages,enabled,created_at,updated_at,last_pull_at,last_status,last_error,last_message_id,last_snapshot_sha256 FROM sync_snapshot_watches WHERE id=?1",
                [id],
                sync_snapshot_watch_row,
            )
            .optional()?
            .ok_or_else(|| Error::NotFound(format!("sync snapshot watch {id}")))
    }

    /// Delete a snapshot-pull watch.
    pub fn delete_sync_snapshot_watch(&mut self, id: i64) -> Result<()> {
        let changed = self
            .connection
            .execute("DELETE FROM sync_snapshot_watches WHERE id=?1", [id])?;
        if changed == 0 {
            return Err(Error::NotFound(format!("sync snapshot watch {id}")));
        }
        Ok(())
    }

    /// Return enabled watches whose interval has elapsed at `now`.
    pub fn due_sync_snapshot_watches(&self, now: u64) -> Result<Vec<SyncSnapshotWatch>> {
        Ok(self
            .sync_snapshot_watches()?
            .into_iter()
            .filter(|watch| {
                watch.enabled
                    && watch
                        .last_pull_at
                        .is_none_or(|last| now.saturating_sub(last) >= watch.interval_seconds)
            })
            .collect())
    }

    /// Record one snapshot-pull attempt result for a watch.
    pub fn record_sync_snapshot_watch_result(
        &mut self,
        id: i64,
        completed: bool,
        error: Option<&str>,
        message_id: Option<&str>,
        snapshot_sha256: Option<&str>,
    ) -> Result<SyncSnapshotWatch> {
        let _ = self.sync_snapshot_watch(id)?;
        if snapshot_sha256.is_some_and(|value| !valid_sha256(value)) {
            return Err(Error::Invalid("invalid snapshot watch digest".into()));
        }
        let status = if completed { "completed" } else { "failed" };
        let now = now_seconds() as i64;
        self.connection.execute(
            "UPDATE sync_snapshot_watches SET last_pull_at=?2,last_status=?3,last_error=?4,last_message_id=COALESCE(?5,last_message_id),last_snapshot_sha256=COALESCE(?6,last_snapshot_sha256) WHERE id=?1",
            params![id, now, status, error, message_id, snapshot_sha256],
        )?;
        self.sync_snapshot_watch(id)
    }

    /// Create or update a periodic joint backup/administrator audit schedule.
    pub fn save_backup_audit_schedule(
        &mut self,
        id: Option<i64>,
        input: &BackupAuditScheduleInput,
    ) -> Result<BackupAuditSchedule> {
        let name = input.name.trim();
        if name.is_empty() || name.chars().count() > 100 {
            return Err(Error::Invalid("audit schedule name is invalid".into()));
        }
        if input.chat_id == 0 || input.user_id <= 0 {
            return Err(Error::Invalid(
                "audit schedule chat or user is invalid".into(),
            ));
        }
        if !(1..=604_800).contains(&input.interval_seconds) {
            return Err(Error::Invalid(
                "audit schedule interval must be between 1 and 604800 seconds".into(),
            ));
        }
        let now = now_seconds() as i64;
        match id {
            Some(id) => {
                let changed = self.connection.execute(
                    "UPDATE backup_audit_schedules SET name=?2,chat_id=?3,user_id=?4,interval_seconds=?5,enabled=?6,updated_at=?7 WHERE id=?1",
                    params![
                        id,
                        name,
                        input.chat_id,
                        input.user_id,
                        input.interval_seconds as i64,
                        input.enabled,
                        now
                    ],
                )?;
                if changed == 0 {
                    return Err(Error::NotFound(format!("backup audit schedule {id}")));
                }
                self.backup_audit_schedule(id)
            }
            None => {
                self.connection.execute(
                    "INSERT INTO backup_audit_schedules(name,chat_id,user_id,interval_seconds,enabled,created_at,updated_at) VALUES(?1,?2,?3,?4,?5,?6,?6)",
                    params![
                        name,
                        input.chat_id,
                        input.user_id,
                        input.interval_seconds as i64,
                        input.enabled,
                        now
                    ],
                )?;
                self.backup_audit_schedule(self.connection.last_insert_rowid())
            }
        }
    }

    /// List periodic joint audit schedules in identifier order.
    pub fn backup_audit_schedules(&self) -> Result<Vec<BackupAuditSchedule>> {
        let mut statement = self.connection.prepare(
            "SELECT id,name,chat_id,user_id,interval_seconds,enabled,created_at,updated_at,last_run_at,last_status,last_error,last_coverage_basis_points,last_alert_count FROM backup_audit_schedules ORDER BY id",
        )?;
        Ok(statement
            .query_map([], backup_audit_schedule_row)?
            .collect::<std::result::Result<Vec<_>, _>>()?)
    }

    /// Return one periodic joint audit schedule.
    pub fn backup_audit_schedule(&self, id: i64) -> Result<BackupAuditSchedule> {
        self.connection
            .query_row(
                "SELECT id,name,chat_id,user_id,interval_seconds,enabled,created_at,updated_at,last_run_at,last_status,last_error,last_coverage_basis_points,last_alert_count FROM backup_audit_schedules WHERE id=?1",
                [id],
                backup_audit_schedule_row,
            )
            .optional()?
            .ok_or_else(|| Error::NotFound(format!("backup audit schedule {id}")))
    }

    /// Delete a periodic joint audit schedule.
    pub fn delete_backup_audit_schedule(&mut self, id: i64) -> Result<()> {
        let changed = self
            .connection
            .execute("DELETE FROM backup_audit_schedules WHERE id=?1", [id])?;
        if changed == 0 {
            return Err(Error::NotFound(format!("backup audit schedule {id}")));
        }
        Ok(())
    }

    /// Return enabled audit schedules whose interval has elapsed at `now`.
    pub fn due_backup_audit_schedules(&self, now: u64) -> Result<Vec<BackupAuditSchedule>> {
        Ok(self
            .backup_audit_schedules()?
            .into_iter()
            .filter(|schedule| {
                schedule.enabled
                    && schedule
                        .last_run_at
                        .is_none_or(|last| now.saturating_sub(last) >= schedule.interval_seconds)
            })
            .collect())
    }

    /// Record a completed joint audit run and update its schedule summary.
    pub fn record_backup_audit_run(
        &mut self,
        schedule_id: Option<i64>,
        coverage: &crate::backup::BackupCoverage,
        second_admin_checked: bool,
        can_manage_space: Option<bool>,
        alerts: &[BackupAuditAlert],
    ) -> Result<BackupAuditRun> {
        if let Some(id) = schedule_id {
            let _ = self.backup_audit_schedule(id)?;
        }
        let alerts_json = serde_json::to_string(alerts)
            .map_err(|_| Error::Integrity("unable to serialize audit alerts".into()))?;
        let status = if alerts.is_empty() { "ok" } else { "warning" };
        let now = now_seconds() as i64;
        self.connection.execute(
            "INSERT INTO backup_audit_runs(schedule_id,checked_at,status,local_files,local_bytes,directories,remote_references,remote_covered,remote_only,coverage_basis_points,second_admin_checked,can_manage_space,alerts_json) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)",
            params![
                schedule_id,
                now,
                status,
                coverage.local_files as i64,
                coverage.local_bytes as i64,
                coverage.directories as i64,
                coverage.remote_references as i64,
                coverage.remote_covered as i64,
                coverage.remote_only as i64,
                i64::from(coverage.coverage_basis_points),
                second_admin_checked,
                can_manage_space,
                alerts_json
            ],
        )?;
        let run_id = self.connection.last_insert_rowid();
        if let Some(id) = schedule_id {
            self.connection.execute(
                "UPDATE backup_audit_schedules SET last_run_at=?2,last_status=?3,last_error=NULL,last_coverage_basis_points=?4,last_alert_count=?5 WHERE id=?1",
                params![
                    id,
                    now,
                    status,
                    i64::from(coverage.coverage_basis_points),
                    alerts.len() as i64
                ],
            )?;
        }
        self.backup_audit_run(run_id)
    }

    /// Record a failed audit schedule attempt while preserving its last result.
    pub fn record_backup_audit_failure(
        &mut self,
        schedule_id: i64,
        error: &str,
    ) -> Result<BackupAuditSchedule> {
        let _ = self.backup_audit_schedule(schedule_id)?;
        let now = now_seconds() as i64;
        self.connection.execute(
            "UPDATE backup_audit_schedules SET last_run_at=?2,last_status='failed',last_error=?3 WHERE id=?1",
            params![schedule_id, now, error],
        )?;
        self.backup_audit_schedule(schedule_id)
    }

    /// Return one persisted joint audit run.
    pub fn backup_audit_run(&self, id: i64) -> Result<BackupAuditRun> {
        self.connection
            .query_row(
                "SELECT id,schedule_id,checked_at,status,local_files,local_bytes,directories,remote_references,remote_covered,remote_only,coverage_basis_points,second_admin_checked,can_manage_space,alerts_json FROM backup_audit_runs WHERE id=?1",
                [id],
                backup_audit_run_row,
            )
            .optional()?
            .ok_or_else(|| Error::NotFound(format!("backup audit run {id}")))
    }

    /// List recent joint audit runs newest first.
    pub fn backup_audit_runs(&self, limit: u64) -> Result<Vec<BackupAuditRun>> {
        if limit == 0 || limit > 1000 {
            return Err(Error::Invalid(
                "audit history limit must be between 1 and 1000".into(),
            ));
        }
        let mut statement = self.connection.prepare(
            "SELECT id,schedule_id,checked_at,status,local_files,local_bytes,directories,remote_references,remote_covered,remote_only,coverage_basis_points,second_admin_checked,can_manage_space,alerts_json FROM backup_audit_runs ORDER BY id DESC LIMIT ?1",
        )?;
        Ok(statement
            .query_map([limit as i64], backup_audit_run_row)?
            .collect::<std::result::Result<Vec<_>, _>>()?)
    }
}

fn backup_audit_schedule_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<BackupAuditSchedule> {
    Ok(BackupAuditSchedule {
        id: row.get(0)?,
        name: row.get(1)?,
        chat_id: row.get(2)?,
        user_id: row.get(3)?,
        interval_seconds: read_u64(row, 4)?,
        enabled: row.get(5)?,
        created_at: read_u64(row, 6)?,
        updated_at: read_u64(row, 7)?,
        last_run_at: row
            .get::<_, Option<i64>>(8)?
            .and_then(|value| u64::try_from(value).ok()),
        last_status: row.get(9)?,
        last_error: row.get(10)?,
        last_coverage_basis_points: row
            .get::<_, Option<i64>>(11)?
            .and_then(|value| u32::try_from(value).ok()),
        last_alert_count: row
            .get::<_, Option<i64>>(12)?
            .and_then(|value| u32::try_from(value).ok()),
    })
}

fn backup_audit_run_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<BackupAuditRun> {
    let alerts_json: String = row.get(13)?;
    let alerts = serde_json::from_str(&alerts_json).map_err(|_| {
        rusqlite::Error::FromSqlConversionFailure(
            13,
            rusqlite::types::Type::Text,
            Box::new(Error::Integrity("invalid audit alerts".into())),
        )
    })?;
    Ok(BackupAuditRun {
        id: row.get(0)?,
        schedule_id: row.get(1)?,
        checked_at: read_u64(row, 2)?,
        status: row.get(3)?,
        local_files: read_u64(row, 4)?,
        local_bytes: read_u64(row, 5)?,
        directories: read_u64(row, 6)?,
        remote_references: read_u64(row, 7)?,
        remote_covered: read_u64(row, 8)?,
        remote_only: read_u64(row, 9)?,
        coverage_basis_points: u32::try_from(read_u64(row, 10)?).unwrap_or(0),
        second_admin_checked: row.get(11)?,
        can_manage_space: row.get(12)?,
        alerts,
    })
}

fn sync_snapshot_watch_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<SyncSnapshotWatch> {
    Ok(SyncSnapshotWatch {
        id: row.get(0)?,
        name: row.get(1)?,
        chat_id: row.get(2)?,
        local_root: row.get(3)?,
        interval_seconds: read_u64(row, 4)?,
        max_pages: read_u64(row, 5)? as u32,
        enabled: row.get(6)?,
        created_at: read_u64(row, 7)?,
        updated_at: read_u64(row, 8)?,
        last_pull_at: row
            .get::<_, Option<i64>>(9)?
            .and_then(|value| u64::try_from(value).ok()),
        last_status: row.get(10)?,
        last_error: row.get(11)?,
        last_message_id: row.get(12)?,
        last_snapshot_sha256: row.get(13)?,
    })
}
