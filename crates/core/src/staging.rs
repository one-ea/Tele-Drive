//! Writable staging overlay for files created or modified through the drive.
//!
//! Staging files live as plain files under `staging/<id>.bin` so the writable
//! mount can support random writes and truncation. Completed files remain
//! immutable and content-addressed; the first write to a completed path
//! materializes a staging copy, and reads prefer the staging overlay.

use super::*;
use serde::Serialize;
use std::time::{SystemTime, UNIX_EPOCH};

/// Upload state of a writable staging entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StagingState {
    /// Content changed locally and has not been flushed.
    Dirty,
    /// Flushed and waiting for a remote upload.
    Pending,
    /// A remote upload is in progress.
    Uploading,
    /// The current digest was confirmed uploaded.
    Uploaded,
    /// The last upload attempt failed and can be retried.
    Failed,
}

impl StagingState {
    pub(crate) fn parse(value: &str) -> Result<Self> {
        match value {
            "dirty" => Ok(Self::Dirty),
            "pending" => Ok(Self::Pending),
            "uploading" => Ok(Self::Uploading),
            "uploaded" => Ok(Self::Uploaded),
            "failed" => Ok(Self::Failed),
            _ => Err(Error::Integrity("unknown staging state".into())),
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Dirty => "dirty",
            Self::Pending => "pending",
            Self::Uploading => "uploading",
            Self::Uploaded => "uploaded",
            Self::Failed => "failed",
        }
    }
}

/// A file in the writable overlay, including its pending upload state.
#[derive(Debug, Clone, Serialize)]
pub struct StagedFile {
    /// Repository-local staging identifier; also names the backing file.
    pub id: i64,
    /// Canonical virtual path.
    pub path: String,
    /// Current byte length.
    pub size: u64,
    /// Whole-file SHA-256 of the last flush, if any.
    pub sha256: Option<String>,
    /// Pending upload state.
    pub state: StagingState,
    /// Most recent upload failure description, if any.
    pub last_error: Option<String>,
    /// Digest confirmed uploaded remotely, if any.
    pub uploaded_sha256: Option<String>,
    /// Last local modification time in Unix seconds.
    pub updated_at: u64,
}

pub(super) fn migrate(connection: &mut Connection) -> Result<()> {
    let version: i64 = connection.pragma_query_value(None, "user_version", |row| row.get(0))?;
    if version >= 4 {
        return Ok(());
    }
    let transaction = connection.transaction()?;
    // Downgrade tests drop the directory/remote tables but keep staging data;
    // creating the table conditionally keeps those upgrade paths idempotent.
    transaction.execute_batch(
        "CREATE TABLE IF NOT EXISTS staging_files (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            path TEXT NOT NULL,
            path_key TEXT NOT NULL UNIQUE,
            size INTEGER NOT NULL CHECK(size >= 0),
            sha256 TEXT,
            state TEXT NOT NULL CHECK(state IN ('dirty','pending','uploading','uploaded','failed')),
            last_error TEXT,
            uploaded_sha256 TEXT,
            updated_at INTEGER NOT NULL
        );",
    )?;
    transaction.pragma_update(None, "user_version", 4)?;
    transaction.commit()?;
    Ok(())
}

fn now_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

fn staged_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<StagedFile> {
    let state: String = row.get(4)?;
    let state = StagingState::parse(&state).map_err(|_| {
        rusqlite::Error::FromSqlConversionFailure(
            4,
            rusqlite::types::Type::Text,
            Box::new(Error::Integrity("unknown staging state".into())),
        )
    })?;
    Ok(StagedFile {
        id: row.get(0)?,
        path: row.get(1)?,
        size: read_u64(row, 2)?,
        sha256: row.get(3)?,
        state,
        last_error: row.get(5)?,
        uploaded_sha256: row.get(6)?,
        updated_at: read_u64(row, 7)?,
    })
}

impl Engine {
    pub(super) fn staging_path(&self, id: i64) -> std::path::PathBuf {
        self.root.join("staging").join(format!("{id}.bin"))
    }

    fn staging_key(&self) -> Result<&[u8; 32]> {
        self.local_key
            .as_ref()
            .ok_or_else(|| Error::Invalid("encrypted local staging requires unlocked vault".into()))
    }

    fn create_staging_backing(&self, path: &Path) -> Result<()> {
        if self.encrypt_local {
            staging_crypto::create_empty(path, self.staging_key()?)?;
        } else {
            OpenOptions::new().write(true).create_new(true).open(path)?;
        }
        Ok(())
    }

    fn write_staging_range(
        &self,
        path: &Path,
        current_size: u64,
        offset: u64,
        data: &[u8],
    ) -> Result<u64> {
        if staging_crypto::is_encrypted(path)? {
            staging_crypto::write_range(self.staging_key()?, path, current_size, offset, data)
        } else {
            let mut file = OpenOptions::new().read(true).write(true).open(path)?;
            file.seek(SeekFrom::Start(offset))?;
            file.write_all(data)?;
            Ok(file.metadata()?.len())
        }
    }

    fn truncate_staging_backing(
        &self,
        path: &Path,
        current_size: u64,
        new_size: u64,
    ) -> Result<()> {
        if staging_crypto::is_encrypted(path)? {
            staging_crypto::truncate(self.staging_key()?, path, current_size, new_size)
        } else {
            let file = OpenOptions::new().read(true).write(true).open(path)?;
            file.set_len(new_size)?;
            file.sync_all()?;
            Ok(())
        }
    }

    fn read_staging_backing(
        &self,
        path: &Path,
        logical_size: u64,
        offset: u64,
        length: u32,
    ) -> Result<Vec<u8>> {
        if staging_crypto::is_encrypted(path)? {
            staging_crypto::read_range(
                self.staging_key()?,
                path,
                logical_size,
                offset,
                length as usize,
            )
        } else {
            if length == 0 {
                return Ok(Vec::new());
            }
            let mut file = File::open(path)?;
            let size = file.metadata()?.len();
            if offset >= size {
                return Ok(Vec::new());
            }
            let wanted = u64::from(length).min(size - offset);
            let mut buffer = vec![0_u8; wanted as usize];
            file.seek(SeekFrom::Start(offset))?;
            file.read_exact(&mut buffer)?;
            Ok(buffer)
        }
    }

    fn sync_staging_backing(&self, path: &Path) -> Result<()> {
        let file = OpenOptions::new().read(true).write(true).open(path)?;
        file.sync_all()?;
        Ok(())
    }

    fn flush_staging_backing(&self, path: &Path, logical_size: u64) -> Result<(u64, String)> {
        if staging_crypto::is_encrypted(path)? {
            staging_crypto::read_plaintext(self.staging_key()?, path, logical_size, |_| Ok(()))
        } else {
            let mut file = OpenOptions::new().read(true).write(true).open(path)?;
            file.sync_all()?;
            hash_reader(&mut file)
        }
    }

    fn copy_staging_backing(
        &self,
        id: i64,
        logical_size: u64,
        output: &mut File,
    ) -> Result<(u64, String)> {
        let path = self.staging_path(id);
        if staging_crypto::is_encrypted(&path)? {
            staging_crypto::read_plaintext(self.staging_key()?, &path, logical_size, |bytes| {
                output.write_all(bytes)?;
                Ok(())
            })
        } else {
            let mut input = File::open(path)?;
            let mut hasher = Sha256::new();
            let mut buffer = vec![0_u8; 64 * 1024];
            let mut size = 0_u64;
            loop {
                let count = input.read(&mut buffer)?;
                if count == 0 {
                    break;
                }
                output.write_all(&buffer[..count])?;
                hasher.update(&buffer[..count]);
                size += count as u64;
            }
            Ok((size, hex(&hasher.finalize())))
        }
    }

    /// Encrypt existing plaintext content chunks and staging files in place
    /// after local storage encryption has been enabled.
    pub fn encrypt_local_storage(&mut self) -> Result<LocalEncryptionReport> {
        if !self.encrypt_local {
            return Err(Error::Invalid(
                "local storage encryption is not enabled".into(),
            ));
        }
        let key = *self.staging_key()?;
        let (blobs_encrypted, blob_bytes) = self.blobs.encrypt_plaintext()?;
        let mut targets = std::collections::BTreeMap::new();
        {
            let mut statement = self
                .connection
                .prepare("SELECT id,size FROM staging_files ORDER BY id")?;
            for row in
                statement.query_map([], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)))?
            {
                let (id, size) = row?;
                targets.insert(id, size.max(0) as u64);
            }
        }
        {
            let mut statement = self.connection.prepare(
                "SELECT staged_id,size FROM trash WHERE staged_id IS NOT NULL ORDER BY id",
            )?;
            for row in
                statement.query_map([], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)))?
            {
                let (id, size) = row?;
                targets.entry(id).or_insert(size.max(0) as u64);
            }
        }
        let mut staging_encrypted = 0_u64;
        let mut staging_bytes = 0_u64;
        for (id, size) in targets {
            let path = self.staging_path(id);
            if !path.is_file() || staging_crypto::is_encrypted(&path)? {
                continue;
            }
            staging_crypto::encrypt_plaintext(&key, &path, size)?;
            staging_encrypted += 1;
            staging_bytes += size;
        }
        Ok(LocalEncryptionReport {
            blobs_encrypted,
            blob_bytes,
            staging_encrypted,
            staging_bytes,
        })
    }

    pub(super) fn copy_staging_to(&self, id: i64, output: &mut File) -> Result<(u64, String)> {
        let staged = self.staged_file_by_id(id)?;
        self.copy_staging_backing(id, staged.size, output)
    }

    pub(super) fn staging_digest(&self, id: i64) -> Result<(u64, String)> {
        let staged = self.staged_file_by_id(id)?;
        self.flush_staging_backing(&self.staging_path(id), staged.size)
    }

    /// Export a staging file as plaintext to a new destination without
    /// exposing its encrypted backing file.
    pub fn export_staged(&self, path: &str, destination: &Path) -> Result<(u64, String)> {
        let path = normalize_path(path)?;
        let staged = self
            .staged_by_key(&path.to_lowercase())?
            .ok_or_else(|| Error::NotFound(path.clone()))?;
        if destination.exists() {
            return Err(Error::Conflict(destination.display().to_string()));
        }
        let mut output = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(destination)?;
        let result = self
            .copy_staging_backing(staged.id, staged.size, &mut output)
            .and_then(|value| {
                output.sync_all()?;
                Ok(value)
            });
        if result.is_err() {
            drop(output);
            let _ = fs::remove_file(destination);
        }
        result
    }

    fn staged_file_by_id(&self, id: i64) -> Result<StagedFile> {
        self.connection
            .query_row(
                "SELECT id,path,size,sha256,state,last_error,uploaded_sha256,updated_at FROM staging_files WHERE id=?1",
                [id],
                staged_row,
            )
            .optional()?
            .ok_or_else(|| Error::NotFound(format!("staged file {id}")))
    }

    fn staged_by_key(&self, key: &str) -> Result<Option<StagedFile>> {
        Ok(self
            .connection
            .query_row(
                "SELECT id,path,size,sha256,state,last_error,uploaded_sha256,updated_at FROM staging_files WHERE path_key=?1",
                [key],
                staged_row,
            )
            .optional()?)
    }

    /// Return the staging entry for a virtual path, if one exists.
    pub fn staged_file(&self, path: &str) -> Result<Option<StagedFile>> {
        let path = normalize_path(path)?;
        self.staged_by_key(&path.to_lowercase())
    }

    /// Filesystem path of the backing file for an existing staging entry.
    pub fn staging_file_path(&self, path: &str) -> Result<PathBuf> {
        let path = normalize_path(path)?;
        let staged = self
            .staged_by_key(&path.to_lowercase())?
            .ok_or_else(|| Error::NotFound(path.clone()))?;
        Ok(self.staging_path(staged.id))
    }

    /// List all staging entries in path order.
    pub fn workspace(&self) -> Result<Vec<StagedFile>> {
        let mut statement = self.connection.prepare(
            "SELECT id,path,size,sha256,state,last_error,uploaded_sha256,updated_at FROM staging_files ORDER BY path_key",
        )?;
        Ok(statement
            .query_map([], staged_row)?
            .collect::<std::result::Result<Vec<_>, _>>()?)
    }

    fn ensure_file_path_allowed(&self, path: &str, key: &str) -> Result<()> {
        let mut statement = self
            .connection
            .prepare("SELECT path_key FROM directories")?;
        for directory in statement.query_map([], |row| row.get::<_, String>(0))? {
            let directory = directory?;
            if directory == key || directory.starts_with(&(key.to_owned() + "/")) {
                return Err(Error::Conflict(path.into()));
            }
        }
        for table in ["files", "staging_files", "imported_files"] {
            let mut statement = self
                .connection
                .prepare(&format!("SELECT path_key FROM {table}"))?;
            for existing in statement.query_map([], |row| row.get::<_, String>(0))? {
                let existing = existing?;
                if key.starts_with(&(existing + "/")) {
                    return Err(Error::Conflict(path.into()));
                }
            }
        }
        Ok(())
    }

    fn insert_staging(&mut self, path: &str, size: u64, sha256: Option<&str>) -> Result<i64> {
        let key = path.to_lowercase();
        self.ensure_file_path_allowed(path, &key)?;
        let staged_exists: bool = self.connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM staging_files WHERE path_key=?1 UNION ALL SELECT 1 FROM imported_files WHERE path_key=?1)",
            [&key],
            |row| row.get(0),
        )?;
        if staged_exists {
            return Err(Error::Conflict(path.into()));
        }
        let transaction = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        directories::ensure_parents(&transaction, path)?;
        transaction.execute(
            "INSERT INTO staging_files(path,path_key,size,sha256,state,updated_at) VALUES(?1,?2,?3,?4,'dirty',?5)",
            params![path, key, size as i64, sha256, now_seconds() as i64],
        )?;
        let id = transaction.last_insert_rowid();
        transaction.commit()?;
        Ok(id)
    }

    /// Create a new empty writable file in the staging overlay.
    pub fn create_staged_file(&mut self, path: &str) -> Result<StagedFile> {
        let path = normalize_path(path)?;
        let key = path.to_lowercase();
        self.ensure_file_path_allowed(&path, &key)?;
        let imported: bool = self.connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM imported_files WHERE path_key=?1)",
            [&key],
            |row| row.get(0),
        )?;
        if self.staged_by_key(&key)?.is_some() || self.file(&path).is_ok() || imported {
            return Err(Error::Conflict(path));
        }
        let id = self.insert_staging(&path, 0, None)?;
        let staging_path = self.staging_path(id);
        if let Err(error) = self.create_staging_backing(&staging_path) {
            let _ = self
                .connection
                .execute("DELETE FROM staging_files WHERE id=?1", [id]);
            return Err(error);
        }
        self.staged_file_by_id(id)
    }

    fn materialize_completed(&mut self, path: &str) -> Result<StagedFile> {
        let key = path.to_lowercase();
        if let Some(staged) = self.staged_by_key(&key)? {
            return Ok(staged);
        }
        let entry = self.file(path)?;
        let id = self.insert_staging(path, entry.size, Some(&entry.sha256))?;
        let staging_path = self.staging_path(id);
        let write_result = (|| -> Result<()> {
            self.create_staging_backing(&staging_path)?;
            let mut offset = 0_u64;
            self.visit_chunks(&entry, 0, entry.size, |bytes| {
                self.write_staging_range(&staging_path, offset, offset, bytes)?;
                offset += bytes.len() as u64;
                Ok(())
            })?;
            self.sync_staging_backing(&staging_path)?;
            Ok(())
        })();
        if let Err(error) = write_result {
            let _ = fs::remove_file(&staging_path);
            let _ = self
                .connection
                .execute("DELETE FROM staging_files WHERE id=?1", [id]);
            return Err(error);
        }
        self.staged_file_by_id(id)
    }

    fn mark_dirty(&self, id: i64, size: u64) -> Result<()> {
        self.connection.execute(
            "UPDATE staging_files SET size=?2,sha256=NULL,state='dirty',last_error=NULL,updated_at=?3 WHERE id=?1",
            params![id, size as i64, now_seconds() as i64],
        )?;
        Ok(())
    }

    /// Write bytes at an arbitrary offset, creating or materializing the staging
    /// entry as needed. Gaps before the offset read back as zeros.
    pub fn write_staged(&mut self, path: &str, offset: u64, data: &[u8]) -> Result<StagedFile> {
        let path = normalize_path(path)?;
        let key = path.to_lowercase();
        self.ensure_file_path_allowed(&path, &key)?;
        let staged = match self.staged_by_key(&key)? {
            Some(staged) => staged,
            None if self.file(&path).is_ok() => self.materialize_completed(&path)?,
            None => self.create_staged_file(&path)?,
        };
        if data.is_empty() {
            return Ok(staged);
        }
        let staging_path = self.staging_path(staged.id);
        let size = self.write_staging_range(&staging_path, staged.size, offset, data)?;
        self.mark_dirty(staged.id, size)?;
        self.staged_file_by_id(staged.id)
    }

    /// Truncate or extend a staging file, materializing a completed file first
    /// when necessary. Extending fills the new range with zeros on disk.
    pub fn truncate_staged(&mut self, path: &str, size: u64) -> Result<StagedFile> {
        let path = normalize_path(path)?;
        let key = path.to_lowercase();
        let staged = match self.staged_by_key(&key)? {
            Some(staged) => staged,
            None if self.file(&path).is_ok() => self.materialize_completed(&path)?,
            None => return Err(Error::NotFound(path)),
        };
        let staging_path = self.staging_path(staged.id);
        self.truncate_staging_backing(&staging_path, staged.size, size)?;
        self.mark_dirty(staged.id, size)?;
        self.staged_file_by_id(staged.id)
    }

    /// Discard the current content of a file and replace it with an empty
    /// staging file (used by overwrite/truncate-on-open semantics).
    pub fn overwrite_staged(&mut self, path: &str) -> Result<StagedFile> {
        let path = normalize_path(path)?;
        let key = path.to_lowercase();
        self.ensure_file_path_allowed(&path, &key)?;
        if let Some(staged) = self.staged_by_key(&key)? {
            let staging_path = self.staging_path(staged.id);
            self.truncate_staging_backing(&staging_path, staged.size, 0)?;
            self.mark_dirty(staged.id, 0)?;
            return self.staged_file_by_id(staged.id);
        }
        let id = self.insert_staging(&path, 0, None)?;
        let staging_path = self.staging_path(id);
        if let Err(error) = self.create_staging_backing(&staging_path) {
            let _ = self
                .connection
                .execute("DELETE FROM staging_files WHERE id=?1", [id]);
            return Err(error);
        }
        self.staged_file_by_id(id)
    }

    /// Flush a staging file to disk, compute its digest and move it to
    /// `pending` when it was dirty. Returns the updated entry.
    pub fn flush_staged(&mut self, path: &str) -> Result<StagedFile> {
        let path = normalize_path(path)?;
        let key = path.to_lowercase();
        let staged = self
            .staged_by_key(&key)?
            .ok_or_else(|| Error::NotFound(path.clone()))?;
        let staging_path = self.staging_path(staged.id);
        let (size, sha256) = self.flush_staging_backing(&staging_path, staged.size)?;
        let next_state = if staged.state == StagingState::Uploaded
            && staged.uploaded_sha256.as_deref() == Some(sha256.as_str())
        {
            StagingState::Uploaded
        } else if staged.state == StagingState::Dirty
            || staged.uploaded_sha256.as_deref() != Some(sha256.as_str())
                && matches!(
                    staged.state,
                    StagingState::Pending | StagingState::Uploading
                )
        {
            StagingState::Pending
        } else {
            staged.state
        };
        self.connection.execute(
            "UPDATE staging_files SET size=?2,sha256=?3,state=?4,updated_at=?5 WHERE id=?1",
            params![
                staged.id,
                size as i64,
                sha256,
                next_state.as_str(),
                now_seconds() as i64
            ],
        )?;
        self.staged_file_by_id(staged.id)
    }

    /// Rename or move a file in the overlay. Completed files are renamed in
    /// place without copying content. Directories are rejected here.
    pub fn rename_writable(
        &mut self,
        source: &str,
        destination: &str,
        replace: bool,
    ) -> Result<()> {
        let source = normalize_path(source)?;
        let destination = normalize_path(destination)?;
        let source_key = source.to_lowercase();
        let destination_key = destination.to_lowercase();
        if source_key == destination_key {
            let transaction = self
                .connection
                .transaction_with_behavior(TransactionBehavior::Immediate)?;
            let staged = transaction.execute(
                "UPDATE staging_files SET path=?2,updated_at=?3 WHERE path_key=?1",
                params![source_key, destination, now_seconds() as i64],
            )?;
            let files = transaction.execute(
                "UPDATE files SET path=?2 WHERE path_key=?1",
                params![source_key, destination],
            )?;
            transaction.execute(
                "UPDATE tasks SET path=?2 WHERE path_key=?1",
                params![source_key, destination],
            )?;
            if staged == 0 && files == 0 {
                return Err(Error::NotFound(source));
            }
            transaction.commit()?;
            return Ok(());
        }
        let imported_destination: bool = self.connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM imported_files WHERE path_key=?1)",
            [&destination_key],
            |row| row.get(0),
        )?;
        if imported_destination {
            return Err(Error::Conflict(destination));
        }
        let source_staged = self.staged_by_key(&source_key)?.map(|entry| entry.id);
        let source_completed: Option<i64> = self
            .connection
            .query_row(
                "SELECT id FROM files WHERE path_key=?1",
                [&source_key],
                |row| row.get(0),
            )
            .optional()?;
        if source_staged.is_none() && source_completed.is_none() {
            return Err(Error::NotFound(source));
        }
        let mut statement = self
            .connection
            .prepare("SELECT path_key FROM directories")?;
        for directory in statement.query_map([], |row| row.get::<_, String>(0))? {
            let directory = directory?;
            if directory == destination_key
                || directory.starts_with(&(destination_key.clone() + "/"))
            {
                return Err(Error::Conflict(destination));
            }
        }
        drop(statement);
        for table in ["files", "staging_files", "imported_files"] {
            let mut statement = self
                .connection
                .prepare(&format!("SELECT path_key FROM {table}"))?;
            for existing in statement.query_map([], |row| row.get::<_, String>(0))? {
                let existing = existing?;
                if destination_key.starts_with(&(existing + "/")) {
                    return Err(Error::Conflict(destination));
                }
            }
        }
        let target_staged = self.staged_by_key(&destination_key)?;
        let target_completed = match self.file(&destination) {
            Ok(entry) => Some(entry),
            Err(Error::NotFound(_)) => None,
            Err(error) => return Err(error),
        };
        if (target_staged.is_some() || target_completed.is_some()) && !replace {
            return Err(Error::Conflict(destination));
        }
        let target_path = target_staged
            .as_ref()
            .map(|entry| entry.path.clone())
            .or_else(|| target_completed.as_ref().map(|entry| entry.path.clone()));
        let transaction = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        directories::ensure_parents(&transaction, &destination)?;
        // Move a replaced target to the recycle bin and remove its catalogue
        // rows so the moved row can claim the unique path key without
        // violating constraints. Its staging backing file stays in place.
        if replace {
            if let Some(path) = target_path.as_deref() {
                trash::record_file_trash(
                    &transaction,
                    path,
                    target_staged.as_ref(),
                    target_completed.as_ref(),
                )?;
            }
            if let Some(staged) = &target_staged {
                transaction.execute("DELETE FROM staging_files WHERE id=?1", [staged.id])?;
            }
            if let Some(completed) = &target_completed {
                transaction.execute("DELETE FROM files WHERE id=?1", [completed.id])?;
            }
        }
        if let Some(id) = source_staged {
            transaction.execute(
                "UPDATE staging_files SET path=?2,path_key=?3,updated_at=?4 WHERE id=?1",
                params![id, destination, destination_key, now_seconds() as i64],
            )?;
        }
        if let Some(id) = source_completed {
            transaction.execute(
                "UPDATE files SET path=?2,path_key=?3 WHERE id=?1",
                params![id, destination, destination_key],
            )?;
            transaction.execute(
                "UPDATE tasks SET path=?2,path_key=?3 WHERE id=?1",
                params![id, destination, destination_key],
            )?;
        }
        transaction.commit()?;
        Ok(())
    }

    /// Move a file (staging and completed rows) or an empty directory to the
    /// recycle bin. Backing staging files and completed content stay intact
    /// until the bin entry is permanently emptied.
    pub fn delete_writable(&mut self, path: &str) -> Result<()> {
        let path = normalize_path(path)?;
        let key = path.to_lowercase();
        let directory: Option<String> = self
            .connection
            .query_row(
                "SELECT path FROM directories WHERE path_key=?1",
                [&key],
                |row| row.get(0),
            )
            .optional()?;
        if let Some(directory) = directory {
            let mut statement = self
                .connection
                .prepare("SELECT path_key FROM directories WHERE path_key!=?1")?;
            for child in statement.query_map([&key], |row| row.get::<_, String>(0))? {
                if child?.starts_with(&(key.clone() + "/")) {
                    return Err(Error::Conflict(path));
                }
            }
            drop(statement);
            for table in [
                "files",
                "staging_files",
                "remote_versions",
                "directory_bindings",
                "imported_files",
            ] {
                let mut statement = self
                    .connection
                    .prepare(&format!("SELECT path_key FROM {table}"))?;
                for child in statement.query_map([], |row| row.get::<_, String>(0))? {
                    let child = child?;
                    if child == key || child.starts_with(&(key.clone() + "/")) {
                        return Err(Error::Conflict(path));
                    }
                }
            }
            let mut statement = self.connection.prepare(
                "SELECT path_key FROM tasks WHERE state NOT IN ('completed','cancelled')",
            )?;
            for child in statement.query_map([], |row| row.get::<_, String>(0))? {
                if child?.starts_with(&(key.clone() + "/")) {
                    return Err(Error::Conflict(path));
                }
            }
            drop(statement);
            let transaction = self
                .connection
                .transaction_with_behavior(TransactionBehavior::Immediate)?;
            trash::record_directory_trash(&transaction, &directory)?;
            transaction.execute("DELETE FROM directories WHERE path_key=?1", [&key])?;
            transaction.commit()?;
            return Ok(());
        }
        let staged = self.staged_by_key(&key)?;
        let completed = match self.file(&path) {
            Ok(entry) => Some(entry),
            Err(Error::NotFound(_)) => None,
            Err(error) => return Err(error),
        };
        if staged.is_none() && completed.is_none() {
            return Err(Error::NotFound(path));
        }
        let original = staged
            .as_ref()
            .map(|entry| entry.path.clone())
            .or_else(|| completed.as_ref().map(|entry| entry.path.clone()))
            .unwrap_or_else(|| path.clone());
        let transaction = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        trash::record_file_trash(&transaction, &original, staged.as_ref(), completed.as_ref())?;
        transaction.execute("DELETE FROM staging_files WHERE path_key=?1", [&key])?;
        transaction.execute("DELETE FROM files WHERE path_key=?1", [&key])?;
        transaction.commit()?;
        Ok(())
    }

    /// Read bytes from the staging overlay when present, otherwise from the
    /// immutable completed file.
    pub fn read_writable(&self, path: &str, offset: u64, length: u32) -> Result<Vec<u8>> {
        let path = normalize_path(path)?;
        let key = path.to_lowercase();
        if let Some(staged) = self.staged_by_key(&key)? {
            let path = self.staging_path(staged.id);
            return self.read_staging_backing(&path, staged.size, offset, length);
        }
        self.read_range(&path, offset, length)
    }

    /// Mark a staging entry as uploaded after its current digest was confirmed
    /// remotely. The digest must match the last flush.
    pub fn mark_staged_uploaded(&mut self, path: &str, sha256: &str) -> Result<StagedFile> {
        let path = normalize_path(path)?;
        let key = path.to_lowercase();
        let staged = self
            .staged_by_key(&key)?
            .ok_or_else(|| Error::NotFound(path.clone()))?;
        if staged.sha256.as_deref() != Some(sha256) {
            return Err(Error::Integrity(
                "staged digest does not match the uploaded content".into(),
            ));
        }
        self.connection.execute(
            "UPDATE staging_files SET state='uploaded',uploaded_sha256=?2,last_error=NULL,updated_at=?3 WHERE id=?1",
            params![staged.id, sha256, now_seconds() as i64],
        )?;
        self.staged_file_by_id(staged.id)
    }

    /// Record a failed remote upload for a staging entry so it can be retried.
    pub fn mark_staged_failed(&mut self, path: &str, error: &str) -> Result<StagedFile> {
        let path = normalize_path(path)?;
        let key = path.to_lowercase();
        let staged = self
            .staged_by_key(&key)?
            .ok_or_else(|| Error::NotFound(path.clone()))?;
        self.connection.execute(
            "UPDATE staging_files SET state='failed',last_error=?2,updated_at=?3 WHERE id=?1",
            params![staged.id, error, now_seconds() as i64],
        )?;
        self.staged_file_by_id(staged.id)
    }

    /// Mark a pending or failed staging entry as uploading.
    pub fn mark_staged_uploading(&mut self, path: &str) -> Result<StagedFile> {
        let path = normalize_path(path)?;
        let key = path.to_lowercase();
        let staged = self
            .staged_by_key(&key)?
            .ok_or_else(|| Error::NotFound(path.clone()))?;
        self.connection.execute(
            "UPDATE staging_files SET state='uploading',last_error=NULL,updated_at=?2 WHERE id=?1",
            params![staged.id, now_seconds() as i64],
        )?;
        self.staged_file_by_id(staged.id)
    }
}
