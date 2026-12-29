//! Recoverable local storage prototype for Tele-Drive.
//!
//! The local backend stores real content-addressed chunks on disk. It does not
//! connect to Telegram or claim remote durability. One process owns a repository
//! at a time. Queued sources must remain available until the task completes.

#![deny(missing_docs)]

pub mod backup;
mod blob;
pub mod cache;
mod catalogue;
pub mod crypto;
mod directories;
mod error;
mod imports;
mod local_crypto;
mod m4;
mod maintenance;
pub mod merge;
mod migration;
mod model;
mod naming;
pub mod remote;
mod remote_index;
mod staging;
mod staging_crypto;
mod sync;
mod timestamps;
mod trash;
pub use cache::CacheReport;
pub use catalogue::{
    CatalogueItem, CatalogueItemKind, CatalogueOverview, DirectoryPage, FileSearchResult,
    GlobalSearchItem, GlobalSearchPage, GlobalSearchScope, RecentFilePage, SearchItemSource,
    TaskCounts, TaskListItem, TaskPage, TaskStatusFilter,
};
pub use imports::{
    ImportCandidate, ImportSourceKind, ImportStatus, ImportStatusUpdate, ImportSummary,
    ImportedFile,
};
pub use m4::{
    BackupAuditAlert, BackupAuditRun, BackupAuditSchedule, BackupAuditScheduleInput, SyncCursor,
    SyncEvent, SyncSnapshot, SyncSnapshotOperation, SyncSnapshotProfile, SyncSnapshotWatch,
    SyncSnapshotWatchInput, SyncTombstone, SyncVersionVector, TombstoneSide,
};
pub use maintenance::{MaintenancePolicy, MaintenanceReport};
pub use merge::{
    ThreeWayMerge, merge_json_three_way, merge_text_three_way, merge_three_way,
    merge_xml_three_way, merge_yaml_three_way,
};
pub use migration::{
    MigrationItem, MigrationItemInput, MigrationItemStatus, MigrationJob, MigrationJobInput,
    MigrationJobStatus, MigrationPath, MigrationSummary,
};
pub use naming::{
    MAX_COMPONENT_UTF16, MappedComponent, NameChange, comparison_key, deduplicate_component,
    map_component, with_collision_suffix,
};
pub use remote_index::{DirectoryBinding, RemoteSpace, RemoteVersion};
pub use staging::{StagedFile, StagingState};
pub use sync::{
    SyncConflictResolution, SyncConflictResolutionEntry, SyncDiffAction, SyncDiffEntry,
    SyncDiffStatus, SyncMode, SyncPlan, SyncProfile, SyncProfileInput, SyncRun, SyncRunStatus,
    SyncStateEntry, cron_due_at, schedule_due_at, sync_profile_due,
};
pub use timestamps::FileTimestamps;
pub use trash::{RestoreOutcome, TrashEntry, TrashKind};

use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use sha2::{Digest, Sha256};

use blob::{LocalBlobs, digest, hash_reader, hex};
pub use directories::DirectoryEntry;
pub use error::{Error, Result};
pub use model::{FileEntry, RunReport, Task, TaskState, TransferProgress};
use remote::{LocalChunkRef, RemoteFileManifest, RemotePart};

/// Default application chunk size, independent of Telegram protocol segments.
pub const DEFAULT_CHUNK_SIZE: u32 = 4 * 1024 * 1024;
/// Largest chunk accepted by this bounded-memory prototype.
pub const MAX_CHUNK_SIZE: u32 = 64 * 1024 * 1024;

/// Result of encrypting existing plaintext local content in place.
#[derive(Debug, Clone, serde::Serialize)]
pub struct LocalEncryptionReport {
    /// Plaintext content chunks rewritten with authenticated encryption.
    pub blobs_encrypted: u64,
    /// Plaintext bytes processed for content chunks.
    pub blob_bytes: u64,
    /// Plaintext staging files rewritten with page encryption.
    pub staging_encrypted: u64,
    /// Plaintext bytes processed for staging files.
    pub staging_bytes: u64,
}

/// A single-process local repository with a transactional catalogue.
pub struct Engine {
    connection: Connection,
    blobs: LocalBlobs,
    root: PathBuf,
    local_key: Option<[u8; 32]>,
    encrypt_local: bool,
    _lock: File,
}

/// Register an unlocked local storage key for `root` in this process.
///
/// Subsequent `Engine::open(root)` calls use this key before consulting the
/// `TELE_DRIVE_VAULT_PASSPHRASE` environment override, allowing desktop UI
/// unlock and CLI/shared service paths to share one unlocked context. The key
/// lives only in process memory and is removed by `unregister_local_key`.
pub fn register_local_key(root: impl AsRef<Path>, key: [u8; 32]) {
    local_crypto::register_key(root.as_ref(), key);
}

/// Revoke the process-local unlocked key for `root`, for example when the
/// desktop vault is locked or the application exits.
pub fn unregister_local_key(root: impl AsRef<Path>) {
    local_crypto::unregister_key(root.as_ref());
}

/// Return whether this process currently has an unlocked local key for `root`.
pub fn has_local_key(root: impl AsRef<Path>) -> bool {
    local_crypto::has_registered_key(root.as_ref())
}

impl Engine {
    /// Open or initialize a repository. Fails if another process holds its lock.
    /// When repository encryption is enabled, the local content key is
    /// resolved from the process-local unlocked key or, if absent, from the
    /// vault using `TELE_DRIVE_VAULT_PASSPHRASE`.
    pub fn open(root: impl AsRef<Path>) -> Result<Self> {
        let root = root.as_ref();
        let (key, encrypt_local) = local_crypto::resolve(root)?;
        Self::open_internal(root, key, encrypt_local)
    }

    /// Open a repository with an already-unlocked local storage key. The
    /// repository encryption configuration determines whether new local
    /// content is encrypted at rest.
    pub fn open_with_local_key(root: impl AsRef<Path>, key: Option<&[u8; 32]>) -> Result<Self> {
        let root = root.as_ref();
        let encrypt_local = local_crypto::config_enabled(root)?;
        Self::open_internal(root, key.copied(), encrypt_local)
    }

    fn open_internal(
        root: &Path,
        local_key: Option<[u8; 32]>,
        encrypt_local: bool,
    ) -> Result<Self> {
        fs::create_dir_all(root)?;
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(root.join("repository.lock"))?;
        lock.try_lock().map_err(|_| Error::Busy)?;
        let mut connection = Connection::open(root.join("metadata.db"))?;
        connection.busy_timeout(Duration::from_secs(5))?;
        connection.pragma_update(None, "foreign_keys", "ON")?;
        // A single connection and rollback journal keep this first prototype's
        // durability contract small. WAL is unnecessary until concurrent reads.
        connection.pragma_update(None, "synchronous", "FULL")?;
        let version: i64 = connection.pragma_query_value(None, "user_version", |r| r.get(0))?;
        match version {
            0 => {
                let transaction = connection.transaction()?;
                transaction.execute_batch(include_str!("schema.sql"))?;
                transaction.commit()?;
            }
            1 => {}
            2 => {}
            3 => {}
            4 => {}
            5 => {}
            6 => {}
            7 => {}
            8 => {}
            9 => {}
            10 => {}
            11 => {}
            12 => {}
            13 => {}
            14 => {}
            15 => {}
            16 => {}
            17 => {}
            18 => {}
            _ => {
                return Err(Error::Invalid(
                    "unsupported repository schema version".into(),
                ));
            }
        }
        directories::migrate(&mut connection)?;
        remote_index::migrate(&mut connection)?;
        staging::migrate(&mut connection)?;
        trash::migrate(&mut connection)?;
        imports::migrate(&mut connection)?;
        sync::migrate(&mut connection)?;
        m4::migrate(&mut connection)?;
        migration::migrate(&mut connection)?;
        m4::migrate_watches(&mut connection)?;
        remote_index::migrate_encryption(&mut connection)?;
        m4::migrate_version_vectors(&mut connection)?;
        sync::migrate_schedules_and_filters(&mut connection)?;
        timestamps::migrate(&mut connection)?;
        sync::migrate_conflict_resolutions(&mut connection)?;
        catalogue::migrate_recent_files(&mut connection)?;
        fs::create_dir_all(root.join("staging"))?;
        Ok(Self {
            connection,
            blobs: LocalBlobs::open(root.join("blobs"), local_key, encrypt_local)?,
            root: root.to_path_buf(),
            local_key,
            encrypt_local,
            _lock: lock,
        })
    }

    /// Queue a source file without publishing it. Source bytes are not staged.
    pub fn enqueue(&mut self, source: &Path, path: &str, chunk_size: u32) -> Result<Task> {
        if !(1..=MAX_CHUNK_SIZE).contains(&chunk_size) {
            return Err(Error::Invalid(
                "chunk size must be between 1 and 67108864 bytes".into(),
            ));
        }
        let path = normalize_path(path)?;
        let source = source.canonicalize()?;
        let source_text = source
            .to_str()
            .ok_or_else(|| Error::Invalid("source path is not UTF-8".into()))?;
        let mut file = File::open(&source)?;
        if !file.metadata()?.is_file() {
            return Err(Error::Invalid("source must be a regular file".into()));
        }
        let (size, hash) = hash_reader(&mut file)?;
        let size = i64::try_from(size).map_err(|_| Error::Invalid("file is too large".into()))?;
        let transaction = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        ensure_destination(&transaction, &path, None)?;
        directories::ensure_parents(&transaction, &path)?;
        transaction.execute(
            "INSERT INTO tasks(path,path_key,source,size,sha256,chunk_size,state) VALUES(?1,?2,?3,?4,?5,?6,'queued')",
            params![path, path.to_lowercase(), source_text, size, hash, chunk_size],
        )?;
        let id = transaction.last_insert_rowid();
        transaction.commit()?;
        self.task(id)
    }

    /// Fetch a persisted transfer, including durable chunk progress.
    pub fn task(&self, id: i64) -> Result<Task> {
        let sql = format!("{TASK_SELECT} WHERE t.id=?1");
        self.connection
            .query_row(&sql, [id], task_row)
            .optional()?
            .ok_or_else(|| Error::NotFound(format!("task {id}")))
    }

    /// List tasks in creation order.
    ///
    /// The complete transfer list is read in one statement: task columns are
    /// selected directly and chunk counts are grouped once in a derived table,
    /// avoiding one query per task.
    pub fn tasks(&self) -> Result<Vec<Task>> {
        self.task_list(None)
    }

    fn task_list(&self, limit: Option<usize>) -> Result<Vec<Task>> {
        let sql = if limit.is_some() {
            format!("{TASK_SELECT} ORDER BY t.id LIMIT ?1")
        } else {
            format!("{TASK_SELECT} ORDER BY t.id")
        };
        let mut statement = self.connection.prepare(&sql)?;
        let rows = match limit {
            Some(limit) => statement.query_map([limit as i64], task_row)?,
            None => statement.query_map([], task_row)?,
        };
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    /// Process a task, optionally pausing after this many newly recorded chunks.
    ///
    /// A failed attempt keeps committed chunks for retry. Before resuming, the
    /// entire source is checked against its enqueue digest. Completed tasks are
    /// idempotent and cancelled tasks cannot be resumed.
    pub fn run(&mut self, id: i64, chunk_budget: Option<u64>) -> Result<RunReport> {
        self.run_with_progress(id, chunk_budget, |_| {})
    }

    /// Process a task and report each checked chunk after its database commit.
    ///
    /// The callback runs synchronously and must not re-enter this repository.
    /// Progress represents local processing, not Telegram confirmation.
    pub fn run_with_progress(
        &mut self,
        id: i64,
        chunk_budget: Option<u64>,
        progress: impl FnMut(TransferProgress),
    ) -> Result<RunReport> {
        self.run_with_controls(id, chunk_budget, progress, None, None)
    }

    /// Process a task while checking caller-owned pause and cancel flags at
    /// durable chunk boundaries.
    ///
    /// Flags are observed before the next chunk is written while bytes remain.
    /// Pausing leaves the task in `paused` and cancelling leaves it in
    /// `cancelled`; both return `Ok` with the updated report so callers can
    /// inspect the final state. Chunks recorded before the boundary stay
    /// available for a later resume or retry. The `chunk_budget` pause behaves
    /// as in [`Engine::run`].
    pub fn run_controlled(
        &mut self,
        id: i64,
        chunk_budget: Option<u64>,
        pause: &AtomicBool,
        cancel: &AtomicBool,
    ) -> Result<RunReport> {
        self.run_with_controls(id, chunk_budget, |_| {}, Some(pause), Some(cancel))
    }

    fn run_with_controls(
        &mut self,
        id: i64,
        chunk_budget: Option<u64>,
        mut progress: impl FnMut(TransferProgress),
        pause: Option<&AtomicBool>,
        cancel: Option<&AtomicBool>,
    ) -> Result<RunReport> {
        let task = self.task(id)?;
        if task.state == TaskState::Completed {
            return Ok(RunReport {
                task,
                written_chunks: 0,
                reused_chunks: 0,
            });
        }
        if task.state == TaskState::Cancelled {
            return Err(Error::Invalid("cancelled tasks cannot be resumed".into()));
        }
        if chunk_budget == Some(0) {
            return Err(Error::Invalid("chunk budget must be positive".into()));
        }
        self.connection.execute(
            "UPDATE tasks SET state='uploading',last_error=NULL WHERE id=?1",
            [id],
        )?;
        match self.run_inner(&task, chunk_budget, &mut progress, pause, cancel) {
            Ok(report) => Ok(report),
            Err(error) => {
                self.connection.execute(
                    "UPDATE tasks SET state='failed',last_error=?2 WHERE id=?1",
                    params![id, error.to_string()],
                )?;
                Err(error)
            }
        }
    }

    fn run_inner(
        &mut self,
        task: &Task,
        chunk_budget: Option<u64>,
        progress: &mut impl FnMut(TransferProgress),
        pause: Option<&AtomicBool>,
        cancel: Option<&AtomicBool>,
    ) -> Result<RunReport> {
        let source: String = self.connection.query_row(
            "SELECT source FROM tasks WHERE id=?1",
            [task.id],
            |row| row.get(0),
        )?;
        let mut file = File::open(source)?;
        let (size, hash) = hash_reader(&mut file)?;
        if size != task.size || hash != task.sha256 {
            return Err(Error::SourceChanged);
        }
        file.seek(SeekFrom::Start(0))?;
        let mut buffer = vec![0; task.chunk_size as usize];
        let mut whole = Sha256::new();
        let mut written_chunks = 0;
        let mut reused_chunks = 0;
        let mut ordinal = 0;
        let mut remaining = task.size;
        while remaining > 0 {
            let length = remaining.min(task.chunk_size as u64) as usize;
            file.read_exact(&mut buffer[..length]).map_err(|error| {
                if error.kind() == std::io::ErrorKind::UnexpectedEof {
                    Error::SourceChanged
                } else {
                    Error::Io(error)
                }
            })?;
            let bytes = &buffer[..length];
            whole.update(bytes);
            let hash = digest(bytes);
            let recorded: Option<String> = self
                .connection
                .query_row(
                    "SELECT sha256 FROM chunks WHERE task_id=?1 AND ordinal=?2",
                    params![task.id, ordinal as i64],
                    |row| row.get(0),
                )
                .optional()?;
            let valid = recorded.as_deref() == Some(hash.as_str())
                && self.blobs.read(&hash, length).is_ok();
            if valid {
                reused_chunks += 1;
            } else {
                self.blobs.put(&hash, bytes)?;
                self.connection.execute(
                    "INSERT INTO chunks(task_id,ordinal,size,sha256) VALUES(?1,?2,?3,?4) ON CONFLICT(task_id,ordinal) DO UPDATE SET size=excluded.size,sha256=excluded.sha256",
                    params![task.id, ordinal as i64, length as i64, hash],
                )?;
                written_chunks += 1;
            }
            ordinal += 1;
            remaining -= length as u64;
            progress(TransferProgress {
                task_id: task.id,
                processed_bytes: task.size - remaining,
                total_bytes: task.size,
                processed_chunks: ordinal,
            });
            if remaining > 0 {
                if cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
                    self.connection.execute(
                        "UPDATE tasks SET state='cancelled',last_error=NULL WHERE id=?1",
                        [task.id],
                    )?;
                    return Ok(RunReport {
                        task: self.task(task.id)?,
                        written_chunks,
                        reused_chunks,
                    });
                }
                if pause.is_some_and(|flag| flag.load(Ordering::Relaxed))
                    || chunk_budget.is_some_and(|budget| written_chunks >= budget)
                {
                    self.connection
                        .execute("UPDATE tasks SET state='paused' WHERE id=?1", [task.id])?;
                    return Ok(RunReport {
                        task: self.task(task.id)?,
                        written_chunks,
                        reused_chunks,
                    });
                }
            }
        }
        let mut extra = [0];
        if file.read(&mut extra)? != 0 || hex(&whole.finalize()) != task.sha256 {
            return Err(Error::SourceChanged);
        }
        let transaction = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        ensure_destination(&transaction, &task.path, Some(task.id))?;
        let (count, total): (u64, u64) = transaction.query_row(
            "SELECT count(*),coalesce(sum(size),0) FROM chunks WHERE task_id=?1",
            [task.id],
            |row| Ok((read_u64(row, 0)?, read_u64(row, 1)?)),
        )?;
        if count != ordinal || total != task.size {
            return Err(Error::Integrity("incomplete chunk manifest".into()));
        }
        transaction.execute(
            "INSERT INTO files(id,path,path_key,size,sha256) VALUES(?1,?2,?3,?4,?5)",
            params![
                task.id,
                task.path,
                task.path.to_lowercase(),
                task.size as i64,
                task.sha256
            ],
        )?;
        transaction.execute(
            "UPDATE tasks SET state='completed',last_error=NULL WHERE id=?1",
            [task.id],
        )?;
        transaction.commit()?;
        Ok(RunReport {
            task: self.task(task.id)?,
            written_chunks,
            reused_chunks,
        })
    }

    /// Cancel an unpublished task. Existing chunks are retained for future GC.
    pub fn cancel(&mut self, id: i64) -> Result<Task> {
        if self.task(id)?.state == TaskState::Completed {
            return Err(Error::Invalid("completed files cannot be cancelled".into()));
        }
        self.connection.execute(
            "UPDATE tasks SET state='cancelled',last_error=NULL WHERE id=?1",
            [id],
        )?;
        self.task(id)
    }

    /// Pause a queued or uploading task before its next chunk is written.
    ///
    /// Paused tasks are returned unchanged so repeated pause requests are
    /// idempotent. Completed, cancelled and failed tasks cannot be paused.
    pub fn pause_task(&mut self, id: i64) -> Result<Task> {
        let task = self.task(id)?;
        match task.state {
            TaskState::Queued | TaskState::Uploading => {
                self.connection
                    .execute("UPDATE tasks SET state='paused' WHERE id=?1", [id])?;
                self.task(id)
            }
            TaskState::Paused => Ok(task),
            TaskState::Completed => Err(Error::Invalid("completed tasks cannot be paused".into())),
            TaskState::Cancelled => Err(Error::Invalid("cancelled tasks cannot be paused".into())),
            TaskState::Failed => Err(Error::Invalid("failed tasks cannot be paused".into())),
        }
    }

    /// Requeue a failed, cancelled, paused or queued task for another attempt.
    ///
    /// The source file must still exist and the destination must not conflict
    /// with another file, staging entry or active task. Committed chunks are
    /// retained so the resumed attempt can reuse them. Completed and uploading
    /// tasks cannot be retried here; resume an interrupted upload by running it.
    pub fn retry_task(&mut self, id: i64) -> Result<Task> {
        let task = self.task(id)?;
        match task.state {
            TaskState::Queued | TaskState::Failed | TaskState::Cancelled | TaskState::Paused => {}
            TaskState::Completed => {
                return Err(Error::Invalid("completed tasks cannot be retried".into()));
            }
            TaskState::Uploading => {
                return Err(Error::Invalid("uploading tasks cannot be retried".into()));
            }
        }
        let source: String =
            self.connection
                .query_row("SELECT source FROM tasks WHERE id=?1", [id], |row| {
                    row.get(0)
                })?;
        if !Path::new(&source).is_file() {
            return Err(Error::Invalid("task source file no longer exists".into()));
        }
        let transaction = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        ensure_destination(&transaction, &task.path, Some(task.id))?;
        transaction.execute(
            "UPDATE tasks SET state='queued',last_error=NULL WHERE id=?1",
            [id],
        )?;
        transaction.commit()?;
        self.task(id)
    }

    /// List published files in path order.
    pub fn files(&self) -> Result<Vec<FileEntry>> {
        let mut statement = self
            .connection
            .prepare("SELECT id,path,size,sha256 FROM files ORDER BY path_key")?;
        Ok(statement
            .query_map([], file_row)?
            .collect::<std::result::Result<_, _>>()?)
    }

    fn file(&self, path: &str) -> Result<FileEntry> {
        let path = normalize_path(path)?;
        self.connection
            .query_row(
                "SELECT id,path,size,sha256 FROM files WHERE path_key=?1",
                [path.to_lowercase()],
                file_row,
            )
            .optional()?
            .ok_or(Error::NotFound(path))
    }

    /// Rename a file without copying or rewriting its content chunks.
    pub fn rename(&mut self, source: &str, destination: &str) -> Result<FileEntry> {
        let entry = self.file(source)?;
        let destination = normalize_path(destination)?;
        let transaction = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        ensure_destination(&transaction, &destination, Some(entry.id))?;
        directories::ensure_parents(&transaction, &destination)?;
        transaction.execute(
            "UPDATE files SET path=?2,path_key=?3 WHERE id=?1",
            params![entry.id, destination, destination.to_lowercase()],
        )?;
        transaction.commit()?;
        self.file(&destination)
    }

    /// Read a bounded range, verifying every touched chunk before returning it.
    /// Requests past EOF return an empty vector. Reads are limited to 64 MiB.
    pub fn read_range(&self, path: &str, offset: u64, length: u32) -> Result<Vec<u8>> {
        if length > MAX_CHUNK_SIZE {
            return Err(Error::Invalid("range reads are limited to 64 MiB".into()));
        }
        let entry = self.file(path)?;
        if offset >= entry.size || length == 0 {
            return Ok(Vec::new());
        }
        let wanted = (length as u64).min(entry.size - offset);
        let mut result = Vec::with_capacity(wanted as usize);
        self.visit_chunks(&entry, offset, wanted, |bytes| {
            result.extend_from_slice(bytes);
            Ok(())
        })?;
        Ok(result)
    }

    /// Export a verified file via a temporary file, refusing to overwrite a target.
    pub fn export(&self, path: &str, destination: &Path) -> Result<FileEntry> {
        let entry = self.file(path)?;
        let parent = destination
            .parent()
            .filter(|path| !path.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let mut temporary = tempfile::NamedTempFile::new_in(parent)?;
        let mut hasher = Sha256::new();
        self.visit_chunks(&entry, 0, entry.size, |bytes| {
            temporary.write_all(bytes)?;
            hasher.update(bytes);
            Ok(())
        })?;
        if hex(&hasher.finalize()) != entry.sha256 {
            return Err(Error::Integrity("whole-file digest mismatch".into()));
        }
        temporary.as_file().sync_all()?;
        temporary.persist_noclobber(destination).map_err(|error| {
            if error.error.kind() == std::io::ErrorKind::AlreadyExists {
                Error::Conflict(destination.display().to_string())
            } else {
                Error::Io(error.error)
            }
        })?;
        blob::sync_directory(parent)?;
        Ok(entry)
    }

    /// Build a validated remote-part plan for a completed local file.
    ///
    /// The plan groups local validation chunks into application-level remote
    /// parts and computes each part digest from the content-addressed blobs.
    /// No remote request is made and no local metadata is modified.
    pub fn remote_manifest(
        &self,
        path: &str,
        operation_id: impl Into<String>,
        remote_part_size: u64,
    ) -> Result<RemoteFileManifest> {
        let entry = self.file(path)?;
        let chunk_size: u32 = self.connection.query_row(
            "SELECT chunk_size FROM tasks WHERE id=?1",
            [entry.id],
            |row| row.get(0),
        )?;
        let mut statement = self
            .connection
            .prepare("SELECT ordinal,size,sha256 FROM chunks WHERE task_id=?1 ORDER BY ordinal")?;
        let chunks = statement
            .query_map([entry.id], |row| {
                let ordinal: i64 = row.get(0)?;
                let size: i64 = row.get(1)?;
                Ok((ordinal, size, row.get::<_, String>(2)?))
            })?
            .map(|row| {
                let (ordinal, size, sha256) = row?;
                let ordinal = u64::try_from(ordinal)
                    .map_err(|_| rusqlite::Error::IntegralValueOutOfRange(0, ordinal))?;
                let size = u64::try_from(size)
                    .map_err(|_| rusqlite::Error::IntegralValueOutOfRange(1, size))?;
                let offset = ordinal.checked_mul(u64::from(chunk_size)).ok_or_else(|| {
                    rusqlite::Error::ToSqlConversionFailure(Box::new(Error::Invalid(
                        "local chunk offset overflow".into(),
                    )))
                })?;
                Ok(LocalChunkRef {
                    ordinal,
                    offset,
                    size,
                    sha256,
                })
            })
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut manifest = remote::build_manifest(
            operation_id,
            entry.size,
            entry.sha256.clone(),
            chunk_size,
            remote_part_size,
            &chunks,
        )?;
        let mut whole = Sha256::new();
        for part in &mut manifest.parts {
            let mut hasher = Sha256::new();
            for chunk in &part.local_chunks {
                let bytes = self.blobs.read(&chunk.sha256, chunk.size as usize)?;
                hasher.update(&bytes);
                whole.update(&bytes);
            }
            part.sha256 = Some(hex(&hasher.finalize()));
        }
        if hex(&whole.finalize()) != entry.sha256 {
            return Err(Error::Integrity(
                "local chunks do not match the whole-file digest".into(),
            ));
        }
        manifest.validate()?;
        Ok(manifest)
    }

    /// Materialize one validated remote part into a new local staging file.
    ///
    /// The part is streamed from verified local blobs and never assembled in a
    /// single in-memory buffer. The destination must not already exist.
    pub fn write_remote_part(
        &self,
        path: &str,
        manifest: &RemoteFileManifest,
        ordinal: u64,
        destination: &Path,
    ) -> Result<RemotePart> {
        manifest.validate()?;
        let entry = self.file(path)?;
        if entry.size != manifest.file_size || entry.sha256 != manifest.file_sha256 {
            return Err(Error::Integrity(
                "remote manifest does not match the local file".into(),
            ));
        }
        let part = manifest
            .parts
            .iter()
            .find(|part| part.ordinal == ordinal)
            .ok_or_else(|| Error::NotFound(format!("remote part {ordinal}")))?;
        let parent = destination
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let mut temporary = tempfile::NamedTempFile::new_in(parent)?;
        let mut hasher = Sha256::new();
        self.visit_chunks(&entry, part.offset, part.size, |bytes| {
            temporary.write_all(bytes)?;
            hasher.update(bytes);
            Ok(())
        })?;
        let digest = hex(&hasher.finalize());
        if part
            .sha256
            .as_deref()
            .is_some_and(|expected| expected != digest)
        {
            return Err(Error::Integrity(format!(
                "remote part {ordinal} digest mismatch"
            )));
        }
        temporary.as_file().sync_all()?;
        temporary.persist_noclobber(destination).map_err(|error| {
            if error.error.kind() == std::io::ErrorKind::AlreadyExists {
                Error::Conflict(destination.display().to_string())
            } else {
                Error::Io(error.error)
            }
        })?;
        blob::sync_directory(parent)?;
        Ok(part.clone())
    }

    fn visit_chunks(
        &self,
        entry: &FileEntry,
        offset: u64,
        length: u64,
        mut visit: impl FnMut(&[u8]) -> Result<()>,
    ) -> Result<()> {
        if length == 0 {
            return Ok(());
        }
        let chunk_size: u64 = self.connection.query_row(
            "SELECT chunk_size FROM tasks WHERE id=?1",
            [entry.id],
            |row| read_u64(row, 0),
        )?;
        let first = offset / chunk_size;
        let last = (offset + length - 1) / chunk_size;
        let mut consumed = 0;
        for ordinal in first..=last {
            let (size, hash): (u32, String) = self.connection.query_row(
                "SELECT size,sha256 FROM chunks WHERE task_id=?1 AND ordinal=?2",
                params![entry.id, ordinal as i64],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )?;
            let size = size as usize;
            let expected = (entry.size - ordinal * chunk_size).min(chunk_size) as usize;
            if size != expected {
                return Err(Error::Integrity("invalid chunk length in manifest".into()));
            }
            let bytes = self.blobs.read(&hash, size)?;
            let start = offset.saturating_sub(ordinal * chunk_size) as usize;
            let count = (size - start).min((length - consumed) as usize);
            visit(&bytes[start..start + count])?;
            consumed += count as u64;
        }
        if consumed != length {
            return Err(Error::Integrity("incomplete range".into()));
        }
        Ok(())
    }
}

/// Shared SELECT list for [`Task`] rows; the final column is the grouped chunk count.
const TASK_SELECT: &str = "SELECT t.id,t.path,t.size,t.sha256,t.chunk_size,t.state,t.last_error,coalesce(c.completed_chunks,0) FROM tasks t LEFT JOIN (SELECT task_id,count(*) AS completed_chunks FROM chunks GROUP BY task_id) c ON c.task_id=t.id";

fn task_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Task> {
    let state: String = row.get(5)?;
    let state = TaskState::parse(&state).map_err(|_| {
        rusqlite::Error::FromSqlConversionFailure(
            5,
            rusqlite::types::Type::Text,
            Box::new(Error::Integrity("unknown task state".into())),
        )
    })?;
    Ok(Task {
        id: row.get(0)?,
        path: row.get(1)?,
        size: read_u64(row, 2)?,
        sha256: row.get(3)?,
        chunk_size: row.get(4)?,
        state,
        completed_chunks: read_u64(row, 7)?,
        last_error: row.get(6)?,
    })
}

fn file_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<FileEntry> {
    Ok(FileEntry {
        id: row.get(0)?,
        path: row.get(1)?,
        size: read_u64(row, 2)?,
        sha256: row.get(3)?,
    })
}

fn read_u64(row: &rusqlite::Row<'_>, index: usize) -> rusqlite::Result<u64> {
    let value: i64 = row.get(index)?;
    u64::try_from(value).map_err(|_| rusqlite::Error::IntegralValueOutOfRange(index, value))
}

fn ensure_destination(connection: &Connection, path: &str, except: Option<i64>) -> Result<()> {
    let key = path.to_lowercase();
    let exists: bool = connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM files WHERE path_key=?1 AND id!=?2 UNION ALL SELECT 1 FROM staging_files WHERE path_key=?1 UNION ALL SELECT 1 FROM imported_files WHERE path_key=?1 UNION ALL SELECT 1 FROM tasks WHERE path_key=?1 AND id!=?2 AND state NOT IN ('completed','cancelled'))",
        params![key, except.unwrap_or(-1)], |row| row.get(0),
    )?;
    if exists {
        return Err(Error::Conflict(path.into()));
    }
    let mut statement = connection.prepare("SELECT path_key FROM directories")?;
    let paths = statement.query_map([], |row| row.get::<_, String>(0))?;
    for directory in paths {
        let directory = directory?;
        if directory == key || directory.starts_with(&(key.clone() + "/")) {
            return Err(Error::Conflict(path.into()));
        }
    }
    let mut statement = connection.prepare("SELECT path_key FROM remote_versions")?;
    for remote in statement.query_map([], |row| row.get::<_, String>(0))? {
        let remote = remote?;
        if remote == key || remote.starts_with(&(key.clone() + "/")) {
            return Err(Error::Conflict(path.into()));
        }
    }
    // A file cannot also be a parent.
    let mut statement = connection.prepare("SELECT path_key FROM files WHERE id!=?1 UNION ALL SELECT path_key FROM staging_files UNION ALL SELECT path_key FROM imported_files UNION ALL SELECT path_key FROM tasks WHERE state NOT IN ('completed','cancelled') AND id!=?1")?;
    let paths = statement.query_map([except.unwrap_or(-1)], |row| row.get::<_, String>(0))?;
    for existing in paths {
        let existing = existing?;
        if key.starts_with(&(existing.clone() + "/")) || existing.starts_with(&(key.clone() + "/"))
        {
            return Err(Error::Conflict(path.into()));
        }
    }
    Ok(())
}

fn normalize_path(path: &str) -> Result<String> {
    let relative = path.strip_prefix('/').unwrap_or(path);
    if relative.is_empty() || relative.len() > 4096 {
        return Err(Error::Invalid(
            "virtual path must contain 1 to 4096 UTF-8 bytes".into(),
        ));
    }
    for component in relative.split('/') {
        if component.is_empty()
            || component.encode_utf16().count() > 255
            || matches!(component, "." | "..")
            || component.ends_with(['.', ' '])
            || component
                .chars()
                .any(|c| c.is_control() || "\\:*?\"<>|".contains(c))
        {
            return Err(Error::Invalid(
                "virtual path contains an unsupported component".into(),
            ));
        }
        let base = component
            .split('.')
            .next()
            .unwrap_or_default()
            .to_ascii_uppercase();
        if matches!(base.as_str(), "CON" | "PRN" | "AUX" | "NUL")
            || (base.len() == 4
                && (base.starts_with("COM") || base.starts_with("LPT"))
                && matches!(base.as_bytes()[3], b'1'..=b'9'))
        {
            return Err(Error::Invalid(
                "virtual path contains a reserved Windows name".into(),
            ));
        }
    }
    Ok(format!("/{relative}"))
}
