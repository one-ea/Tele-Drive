//! Remote version metadata stored with the local directory tree.

use super::*;
use serde::{Deserialize, Serialize};

/// A confirmed remote file version. Contains references, never credentials.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RemoteVersion {
    /// Virtual path shared with the local directory tree.
    pub path: String,
    /// Positive version number within the logical path.
    pub version: u64,
    /// Telegram chat identifier.
    pub chat_id: i64,
    /// Confirmed document or manifest message identifier.
    pub message_id: i64,
    /// SHA-256 of the remote document or manifest.
    pub sha256: String,
    /// SHA-256 of the complete file content.
    pub content_sha256: String,
    /// Whether the remote message contains a multipart manifest.
    pub multipart: bool,
    /// Whether the stored remote content is client-side encrypted.
    #[serde(default)]
    pub encrypted: bool,
}

/// Stable link between a logical top-level directory and its Telegram topic.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DirectoryBinding {
    /// Stable identifier of the account-bound storage space.
    pub space_id: String,
    /// Stable identifier of the local logical directory.
    pub directory_id: String,
    /// Display name recorded by the space receipt.
    pub name: String,
    /// Current logical path, which can change during a local tree move.
    pub logical_path: String,
    /// Telegram chat identifier.
    pub chat_id: i64,
    /// Telegram forum topic identifier.
    pub topic_id: i64,
    /// Telegram account owning the space.
    pub account_id: i64,
}

/// One account-bound storage space, assembled from its directory bindings.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct RemoteSpace {
    /// Stable identifier shared by every binding in this space.
    pub space_id: String,
    /// Telegram account owning the space.
    pub account_id: i64,
    /// Telegram chat identifier of the private forum.
    pub chat_id: i64,
    /// Number of top-level directories bound to topics in this space.
    pub directory_count: u64,
}

pub(super) fn migrate(connection: &mut Connection) -> Result<()> {
    let version: i64 = connection.pragma_query_value(None, "user_version", |row| row.get(0))?;
    if version >= 3 {
        return Ok(());
    }
    let transaction = connection.transaction()?;
    transaction.execute_batch(
        "CREATE TABLE remote_versions (
        path TEXT NOT NULL, path_key TEXT NOT NULL, version INTEGER NOT NULL CHECK(version>0),
        chat_id INTEGER NOT NULL, message_id INTEGER NOT NULL,
        sha256 TEXT NOT NULL, content_sha256 TEXT NOT NULL, multipart INTEGER NOT NULL,
        encrypted INTEGER NOT NULL DEFAULT 0,
        PRIMARY KEY(path_key,version));
        CREATE TABLE directory_bindings (
        space_id TEXT NOT NULL,directory_id TEXT NOT NULL,name TEXT NOT NULL,
        logical_path TEXT NOT NULL,path_key TEXT NOT NULL,chat_id INTEGER NOT NULL,
        topic_id INTEGER NOT NULL,account_id INTEGER NOT NULL,
        local_directory_id INTEGER NOT NULL REFERENCES directories(id),
        PRIMARY KEY(space_id,directory_id),UNIQUE(space_id,path_key),UNIQUE(chat_id,topic_id));",
    )?;
    #[cfg(test)]
    checkpoint("table");
    transaction.pragma_update(None, "user_version", 3)?;
    #[cfg(test)]
    checkpoint("version");
    transaction.commit()?;
    Ok(())
}

/// Add the schema v13 encrypted-content marker to remote versions.
pub(super) fn migrate_encryption(connection: &mut Connection) -> Result<()> {
    let version: i64 = connection.pragma_query_value(None, "user_version", |row| row.get(0))?;
    if version >= 13 {
        return Ok(());
    }
    let transaction = connection.transaction()?;
    let has_encrypted: i64 = transaction.query_row(
        "SELECT count(*) FROM pragma_table_info('remote_versions') WHERE name='encrypted'",
        [],
        |row| row.get(0),
    )?;
    if has_encrypted == 0 {
        transaction.execute(
            "ALTER TABLE remote_versions ADD COLUMN encrypted INTEGER NOT NULL DEFAULT 0",
            [],
        )?;
    }
    transaction.pragma_update(None, "user_version", 13)?;
    transaction.commit()?;
    Ok(())
}

impl Engine {
    /// Import account-bound Telegram directory mappings transactionally.
    pub fn import_directory_bindings(&mut self, bindings: &[DirectoryBinding]) -> Result<()> {
        let transaction = self.connection.savepoint()?;
        for binding in bindings {
            if binding.space_id.is_empty()
                || binding.directory_id.is_empty()
                || binding.name.is_empty()
                || binding.chat_id >= 0
                || binding.topic_id <= 0
                || binding.account_id <= 0
                || normalize_path(&binding.logical_path)? != binding.logical_path
            {
                return Err(Error::Invalid("invalid directory binding".into()));
            }
            let path_key = binding.logical_path.to_lowercase();
            let existing=transaction.query_row("SELECT chat_id,topic_id,account_id,name,local_directory_id FROM directory_bindings WHERE space_id=?1 AND directory_id=?2",params![binding.space_id,binding.directory_id],|row|Ok((row.get::<_,i64>(0)?,row.get::<_,i64>(1)?,row.get::<_,i64>(2)?,row.get::<_,String>(3)?,row.get::<_,i64>(4)?))).optional()?;
            if let Some(existing) = existing {
                if existing.0 != binding.chat_id
                    || existing.1 != binding.topic_id
                    || existing.2 != binding.account_id
                    || existing.3 != binding.name
                {
                    return Err(Error::Conflict(binding.logical_path.clone()));
                }
                let actual: String = transaction.query_row(
                    "SELECT path FROM directories WHERE id=?1",
                    [existing.4],
                    |row| row.get(0),
                )?;
                let actual_key = actual.to_lowercase();
                let conflict: bool = transaction.query_row(
                    "SELECT EXISTS(SELECT 1 FROM directory_bindings WHERE space_id=?1 AND path_key=?2 AND directory_id!=?3)",
                    params![binding.space_id, actual_key, binding.directory_id],
                    |row| row.get(0),
                )?;
                if conflict {
                    return Err(Error::Conflict(actual));
                }
                transaction.execute(
                    "UPDATE directory_bindings SET logical_path=?1,path_key=?2 WHERE space_id=?3 AND directory_id=?4",
                    params![actual, actual_key, binding.space_id, binding.directory_id],
                )?;
            } else {
                directories::insert_parents(&transaction, &binding.logical_path, true)?;
                let local_id: i64 = transaction.query_row(
                    "SELECT id FROM directories WHERE path_key=?1",
                    [path_key.as_str()],
                    |row| row.get(0),
                )?;
                transaction.execute(
                    "INSERT INTO directory_bindings VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)",
                    params![
                        binding.space_id,
                        binding.directory_id,
                        binding.name,
                        binding.logical_path,
                        path_key,
                        binding.chat_id,
                        binding.topic_id,
                        binding.account_id,
                        local_id
                    ],
                )?;
            }
        }
        transaction.commit()?;
        Ok(())
    }

    /// List directory mappings in canonical logical path order.
    pub fn directory_bindings(&self) -> Result<Vec<DirectoryBinding>> {
        let mut statement=self.connection.prepare("SELECT space_id,directory_id,name,logical_path,chat_id,topic_id,account_id FROM directory_bindings ORDER BY path_key")?;
        Ok(statement
            .query_map([], |row| {
                Ok(DirectoryBinding {
                    space_id: row.get(0)?,
                    directory_id: row.get(1)?,
                    name: row.get(2)?,
                    logical_path: row.get(3)?,
                    chat_id: row.get(4)?,
                    topic_id: row.get(5)?,
                    account_id: row.get(6)?,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?)
    }

    /// List distinct storage spaces assembled from directory bindings.
    ///
    /// Bindings are the only durable record of a space, so a space appears
    /// here once at least one topic has been confirmed and imported.
    pub fn remote_spaces(&self) -> Result<Vec<RemoteSpace>> {
        let mut statement = self.connection.prepare(
            "SELECT space_id,account_id,chat_id,count(*) FROM directory_bindings
             GROUP BY space_id,account_id,chat_id ORDER BY space_id",
        )?;
        Ok(statement
            .query_map([], |row| {
                Ok(RemoteSpace {
                    space_id: row.get(0)?,
                    account_id: row.get(1)?,
                    chat_id: row.get(2)?,
                    directory_count: u64::try_from(row.get::<_, i64>(3)?).unwrap_or(0),
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?)
    }

    /// Latest remote version per logical path, in path order.
    ///
    /// A path with several retained versions only reports the newest one.
    pub fn latest_remote_versions(&self) -> Result<Vec<RemoteVersion>> {
        let mut statement = self.connection.prepare(
            "SELECT path,version,chat_id,message_id,sha256,content_sha256,multipart,encrypted
             FROM remote_versions WHERE (path_key,version) IN
             (SELECT path_key,max(version) FROM remote_versions GROUP BY path_key)
             ORDER BY path_key",
        )?;
        Ok(statement
            .query_map([], |row| {
                Ok(RemoteVersion {
                    path: row.get(0)?,
                    version: u64::try_from(row.get::<_, i64>(1)?).unwrap_or(0),
                    chat_id: row.get(2)?,
                    message_id: row.get(3)?,
                    sha256: row.get(4)?,
                    content_sha256: row.get(5)?,
                    multipart: row.get(6)?,
                    encrypted: row.get(7)?,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?)
    }

    /// Import a remote index atomically, merging matching versions and directories.
    /// Conflicting references roll back the entire import.
    pub fn import_remote_index(
        &mut self,
        directories: &[String],
        versions: &[RemoteVersion],
    ) -> Result<()> {
        for version in versions {
            if normalize_path(&version.path)? != version.path {
                return Err(Error::Invalid("remote path must be canonical".into()));
            }
            if version.version == 0
                || version.version > i64::MAX as u64
                || version.chat_id == 0
                || version.message_id <= 0
                || !valid_digest(&version.sha256)
                || !valid_digest(&version.content_sha256)
                || (!version.multipart
                    && !version.encrypted
                    && !version.sha256.eq_ignore_ascii_case(&version.content_sha256))
            {
                return Err(Error::Invalid("invalid remote version".into()));
            }
        }
        for directory in directories {
            if normalize_path(directory)? != *directory {
                return Err(Error::Invalid("directory path must be canonical".into()));
            }
        }
        let transaction = self.connection.savepoint()?;
        for version in versions {
            let key = version.path.to_lowercase();
            let existing = transaction.query_row(
                "SELECT chat_id,message_id,sha256,content_sha256,multipart,encrypted FROM remote_versions WHERE path_key=?1 AND version=?2",
                params![key,version.version as i64], |row|Ok((row.get::<_,i64>(0)?,row.get::<_,i64>(1)?,row.get::<_,String>(2)?,row.get::<_,String>(3)?,row.get::<_,bool>(4)?,row.get::<_,bool>(5)?))
            ).optional()?;
            if let Some((chat, id, sha, content, multipart, encrypted)) = existing {
                if chat != version.chat_id
                    || id != version.message_id
                    || !sha.eq_ignore_ascii_case(&version.sha256)
                    || !content.eq_ignore_ascii_case(&version.content_sha256)
                    || multipart != version.multipart
                    || encrypted != version.encrypted
                {
                    return Err(Error::Conflict(version.path.clone()));
                }
                continue;
            }
            let known_reference: bool = transaction.query_row(
                "SELECT EXISTS(SELECT 1 FROM remote_versions WHERE chat_id=?1 AND message_id=?2 AND sha256=?3 AND content_sha256=?4 AND multipart=?5 AND encrypted=?6)",
                params![version.chat_id, version.message_id, version.sha256.to_ascii_lowercase(),
                    version.content_sha256.to_ascii_lowercase(), version.multipart, version.encrypted],
                |row| row.get(0),
            )?;
            if known_reference {
                continue;
            }
            for table in ["directories", "files", "tasks", "imported_files"] {
                let sql = if table == "tasks" {
                    "SELECT path_key FROM tasks WHERE state NOT IN ('completed','cancelled')"
                        .to_owned()
                } else {
                    format!("SELECT path_key FROM {table}")
                };
                let mut statement = transaction.prepare(&sql)?;
                for existing in statement.query_map([], |row| row.get::<_, String>(0))? {
                    let existing = existing?;
                    if (table == "directories" && existing == key)
                        || existing.starts_with(&(key.clone() + "/"))
                        || (table != "directories" && key.starts_with(&(existing + "/")))
                    {
                        return Err(Error::Conflict(version.path.clone()));
                    }
                }
            }
            let mut statement = transaction.prepare("SELECT path_key FROM remote_versions")?;
            for existing in statement.query_map([], |row| row.get::<_, String>(0))? {
                let existing = existing?;
                if existing != key
                    && (existing.starts_with(&(key.clone() + "/"))
                        || key.starts_with(&(existing + "/")))
                {
                    return Err(Error::Conflict(version.path.clone()));
                }
            }
            transaction.execute(
                "INSERT INTO remote_versions(path,path_key,version,chat_id,message_id,sha256,content_sha256,multipart,encrypted) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)",
                params![
                    version.path,
                    key,
                    version.version as i64,
                    version.chat_id,
                    version.message_id,
                    version.sha256.to_ascii_lowercase(),
                    version.content_sha256.to_ascii_lowercase(),
                    version.multipart,
                    version.encrypted
                ],
            )?;
            directories::ensure_parents(&transaction, &version.path)?;
        }
        for directory in directories {
            let key = directory.to_lowercase();
            let mut statement = transaction.prepare("SELECT path_key FROM files UNION SELECT path_key FROM remote_versions UNION SELECT path_key FROM tasks WHERE state NOT IN ('completed','cancelled')")?;
            for file in statement.query_map([], |row| row.get::<_, String>(0))? {
                let file = file?;
                if file == key || key.starts_with(&(file + "/")) {
                    return Err(Error::Conflict(directory.clone()));
                }
            }
            directories::insert_parents(&transaction, directory, true)?;
        }
        transaction.commit()?;
        Ok(())
    }

    /// List all retained remote versions in path and version order.
    pub fn remote_versions(&self) -> Result<Vec<RemoteVersion>> {
        let mut statement = self.connection.prepare("SELECT path,version,chat_id,message_id,sha256,content_sha256,multipart,encrypted FROM remote_versions ORDER BY path_key,version")?;
        Ok(statement
            .query_map([], |row| {
                Ok(RemoteVersion {
                    path: row.get(0)?,
                    version: row.get::<_, i64>(1)? as u64,
                    chat_id: row.get(2)?,
                    message_id: row.get(3)?,
                    sha256: row.get(4)?,
                    content_sha256: row.get(5)?,
                    multipart: row.get(6)?,
                    encrypted: row.get(7)?,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?)
    }

    /// List all retained remote versions for one logical path, newest first.
    pub fn remote_versions_for_path(&self, path: &str) -> Result<Vec<RemoteVersion>> {
        let key = normalize_path(path)?.to_lowercase();
        let mut statement = self.connection.prepare(
            "SELECT path,version,chat_id,message_id,sha256,content_sha256,multipart,encrypted FROM remote_versions WHERE path_key=?1 ORDER BY version DESC",
        )?;
        Ok(statement
            .query_map([key], |row| {
                Ok(RemoteVersion {
                    path: row.get(0)?,
                    version: row.get::<_, i64>(1)? as u64,
                    chat_id: row.get(2)?,
                    message_id: row.get(3)?,
                    sha256: row.get(4)?,
                    content_sha256: row.get(5)?,
                    multipart: row.get(6)?,
                    encrypted: row.get(7)?,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?)
    }

    /// Move all versions of a remote reference to a new canonical path.
    /// The reference identity and version numbers remain unchanged.
    pub fn move_remote_path(&mut self, source: &str, destination: &str) -> Result<u64> {
        let source = normalize_path(source)?.to_lowercase();
        let destination = normalize_path(destination)?;
        let destination_key = destination.to_lowercase();
        if destination_key.starts_with(&(source.clone() + "/")) {
            return Err(Error::Conflict(destination));
        }
        let transaction = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let paths: Vec<_> = {
            let mut statement = transaction.prepare("SELECT path,path_key FROM remote_versions")?;
            statement
                .query_map([], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                })?
                .collect::<std::result::Result<Vec<_>, _>>()?
        };
        let mut moved = 0;
        for (path, key) in paths {
            if key != source && !key.starts_with(&(source.clone() + "/")) {
                continue;
            }
            let suffix = path
                .split('/')
                .skip(source.split('/').count())
                .collect::<Vec<_>>()
                .join("/");
            let next = if suffix.is_empty() {
                destination.clone()
            } else {
                format!("{destination}/{suffix}")
            };
            let next_key = next.to_lowercase();
            let conflict: bool = transaction.query_row(
                "SELECT EXISTS(SELECT 1 FROM remote_versions WHERE path_key=?1 AND path_key!=?2)",
                params![next_key, key],
                |row| row.get(0),
            )?;
            if conflict {
                return Err(Error::Conflict(next));
            }
            transaction.execute(
                "UPDATE remote_versions SET path=?1,path_key=?2 WHERE path_key=?3",
                params![next, next_key, key],
            )?;
            moved += 1;
        }
        transaction.commit()?;
        Ok(moved)
    }
}

#[cfg(test)]
fn checkpoint(stage: &str) {
    if std::env::var("TELE_DRIVE_REMOTE_INDEX_CRASH_STAGE").as_deref() == Ok(stage) {
        std::process::exit(93);
    }
}

fn valid_digest(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migration_worker() -> Result<()> {
        if let Some(root) = std::env::var_os("TELE_DRIVE_REMOTE_INDEX_CRASH_ROOT") {
            Engine::open(root)?;
        }
        Ok(())
    }

    #[test]
    fn schema_two_upgrade_crash_rolls_back_and_reopens()
    -> std::result::Result<(), Box<dyn std::error::Error>> {
        for stage in ["table", "version"] {
            let directory = tempfile::tempdir()?;
            let root = directory.path().join("repository");
            let mut engine = Engine::open(&root)?;
            let original = engine.create_directory("/Empty")?;
            drop(engine);
            let connection = Connection::open(root.join("metadata.db"))?;
            connection.execute_batch(
                "DROP TABLE directory_bindings; DROP TABLE remote_versions; PRAGMA user_version=2;",
            )?;
            drop(connection);
            let status = std::process::Command::new(std::env::current_exe()?)
                .args(["--exact", "remote_index::tests::migration_worker"])
                .env("TELE_DRIVE_REMOTE_INDEX_CRASH_ROOT", &root)
                .env("TELE_DRIVE_REMOTE_INDEX_CRASH_STAGE", stage)
                .stdout(std::process::Stdio::null())
                .status()?;
            assert_eq!(status.code(), Some(93));
            let connection = Connection::open(root.join("metadata.db"))?;
            assert_eq!(
                connection.pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0))?,
                2
            );
            assert_eq!(
                connection.query_row(
                    "SELECT count(*) FROM sqlite_master WHERE name='remote_versions'",
                    [],
                    |row| row.get::<_, i64>(0)
                )?,
                0
            );
            drop(connection);
            let engine = Engine::open(&root)?;
            assert_eq!(engine.directories()?[0].id, original.id);
            assert!(engine.remote_versions()?.is_empty());
        }
        Ok(())
    }
}
