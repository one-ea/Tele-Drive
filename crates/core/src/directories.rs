use super::*;
use serde::Serialize;

/// A persisted directory, including empty directories.
#[derive(Debug, Clone, Serialize)]
pub struct DirectoryEntry {
    /// Stable repository-local identifier retained by later metadata operations.
    pub id: i64,
    /// Canonical virtual directory path.
    pub path: String,
}

pub(super) fn migrate(connection: &mut Connection) -> Result<()> {
    let version: i64 = connection.pragma_query_value(None, "user_version", |row| row.get(0))?;
    if version >= 2 {
        return Ok(());
    }
    let transaction = connection.transaction()?;
    transaction.execute_batch("CREATE TABLE directories (id INTEGER PRIMARY KEY AUTOINCREMENT, path TEXT NOT NULL, path_key TEXT NOT NULL UNIQUE);")?;
    #[cfg(test)]
    migration_checkpoint("table");
    let paths = {
        let mut statement=transaction.prepare("SELECT path FROM files UNION SELECT path FROM tasks WHERE state NOT IN ('completed','cancelled')")?;
        statement
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<std::result::Result<Vec<_>, _>>()?
    };
    for path in paths {
        insert_parents(&transaction, &path, false)?;
    }
    #[cfg(test)]
    migration_checkpoint("parents");
    transaction.pragma_update(None, "user_version", 2)?;
    #[cfg(test)]
    migration_checkpoint("version");
    transaction.commit()?;
    Ok(())
}

#[cfg(test)]
fn migration_checkpoint(stage: &str) {
    if std::env::var("TELE_DRIVE_MIGRATION_CRASH_STAGE").as_deref() == Ok(stage) {
        std::process::exit(92);
    }
}

pub(super) fn insert_parents(
    connection: &Connection,
    path: &str,
    include_leaf: bool,
) -> Result<()> {
    let components: Vec<_> = path.trim_start_matches('/').split('/').collect();
    let count = components.len().saturating_sub(usize::from(!include_leaf));
    let mut current = String::new();
    for component in components.iter().take(count) {
        current.push('/');
        current.push_str(component);
        connection.execute(
            "INSERT OR IGNORE INTO directories(path,path_key) VALUES(?1,?2)",
            params![current, current.to_lowercase()],
        )?;
    }
    Ok(())
}

impl Engine {
    /// Create a directory and missing parents without modifying file content.
    /// Repeated creation returns the existing stable identifier.
    pub fn create_directory(&mut self, path: &str) -> Result<DirectoryEntry> {
        let path = normalize_path(path)?;
        let key = path.to_lowercase();
        let transaction = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        {
            let mut statement=transaction.prepare("SELECT path_key FROM files UNION SELECT path_key FROM staging_files UNION SELECT path_key FROM imported_files UNION SELECT path_key FROM remote_versions UNION SELECT path_key FROM tasks WHERE state NOT IN ('completed','cancelled')")?;
            let files = statement.query_map([], |row| row.get::<_, String>(0))?;
            for file in files {
                let file = file?;
                if file == key || key.starts_with(&(file + "/")) {
                    return Err(Error::Conflict(path));
                }
            }
        }
        insert_parents(&transaction, &path, true)?;
        let entry = transaction.query_row(
            "SELECT id,path FROM directories WHERE path_key=?1",
            [key],
            |row| {
                Ok(DirectoryEntry {
                    id: row.get(0)?,
                    path: row.get(1)?,
                })
            },
        )?;
        transaction.commit()?;
        Ok(entry)
    }

    /// List persisted directories in canonical path order, including empty ones.
    pub fn directories(&self) -> Result<Vec<DirectoryEntry>> {
        let mut statement = self
            .connection
            .prepare("SELECT id,path FROM directories ORDER BY path_key")?;
        Ok(statement
            .query_map([], |row| {
                Ok(DirectoryEntry {
                    id: row.get(0)?,
                    path: row.get(1)?,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?)
    }

    /// Move a local directory tree atomically, retaining directory and file IDs.
    /// Active transfers in the source tree must finish or be cancelled first.
    pub fn rename_directory(&mut self, source: &str, destination: &str) -> Result<DirectoryEntry> {
        let source = normalize_path(source)?.to_lowercase();
        let destination = normalize_path(destination)?;
        let destination_key = destination.to_lowercase();
        if destination_key.starts_with(&(source.clone() + "/")) {
            return Err(Error::Conflict(destination));
        }
        let transaction = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let entry = transaction
            .query_row(
                "SELECT id,path FROM directories WHERE path_key=?1",
                [&source],
                |row| {
                    Ok(DirectoryEntry {
                        id: row.get(0)?,
                        path: row.get(1)?,
                    })
                },
            )
            .optional()?
            .ok_or_else(|| Error::NotFound(source.clone()))?;
        let active = {
            let mut statement = transaction.prepare(
                "SELECT path_key FROM tasks WHERE state NOT IN ('completed','cancelled')",
            )?;
            statement
                .query_map([], |row| row.get::<_, String>(0))?
                .collect::<std::result::Result<Vec<_>, _>>()?
        };
        if active
            .iter()
            .any(|path| path.starts_with(&(source.clone() + "/")))
        {
            return Err(Error::Conflict(entry.path));
        }
        // A destination subtree must be unused. Parent directories may exist.
        for table in [
            "directories",
            "files",
            "staging_files",
            "tasks",
            "remote_versions",
            "directory_bindings",
            "imported_files",
        ] {
            let sql = if table == "tasks" {
                "SELECT path_key FROM tasks WHERE state NOT IN ('completed','cancelled')".to_owned()
            } else if table == "directory_bindings" {
                "SELECT path_key FROM directory_bindings".to_owned()
            } else {
                format!("SELECT path_key FROM {table}")
            };
            let mut statement = transaction.prepare(&sql)?;
            let paths = statement.query_map([], |row| row.get::<_, String>(0))?;
            for path in paths {
                let path = path?;
                if path == source || path.starts_with(&(source.clone() + "/")) {
                    continue;
                }
                if path == destination_key
                    || path.starts_with(&(destination_key.clone() + "/"))
                    || (!matches!(
                        table,
                        "directories" | "directory_bindings" | "remote_versions"
                    ) && destination_key.starts_with(&(path + "/")))
                {
                    return Err(Error::Conflict(destination));
                }
            }
        }
        for table in ["directories", "files", "staging_files"] {
            let rows = {
                let mut statement =
                    transaction.prepare(&format!("SELECT id,path,path_key FROM {table}"))?;
                statement
                    .query_map([], |row| {
                        Ok((
                            row.get::<_, i64>(0)?,
                            row.get::<_, String>(1)?,
                            row.get::<_, String>(2)?,
                        ))
                    })?
                    .collect::<std::result::Result<Vec<_>, _>>()?
            };
            for (id, path, key) in rows {
                if key != source && !key.starts_with(&(source.clone() + "/")) {
                    continue;
                }
                // Match components rather than byte offsets because Unicode
                // lowercase conversion can change the encoded byte length.
                let suffix = path
                    .split('/')
                    .skip(entry.path.split('/').count())
                    .collect::<Vec<_>>()
                    .join("/");
                let next = if suffix.is_empty() {
                    destination.clone()
                } else {
                    format!("{destination}/{suffix}")
                };
                transaction.execute(
                    &format!("UPDATE {table} SET path=?1,path_key=?2 WHERE id=?3"),
                    params![next, next.to_lowercase(), id],
                )?;
                if table == "files" {
                    transaction.execute(
                        "UPDATE tasks SET path=?1,path_key=?2 WHERE id=?3",
                        params![next, next.to_lowercase(), id],
                    )?;
                }
            }
        }
        let versions = {
            let mut statement =
                transaction.prepare("SELECT DISTINCT path,path_key FROM remote_versions")?;
            statement
                .query_map([], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                })?
                .collect::<std::result::Result<Vec<_>, _>>()?
        };
        for (path, key) in versions {
            if key != source && !key.starts_with(&(source.clone() + "/")) {
                continue;
            }
            let suffix = path
                .split('/')
                .skip(entry.path.split('/').count())
                .collect::<Vec<_>>()
                .join("/");
            let next = if suffix.is_empty() {
                destination.clone()
            } else {
                format!("{destination}/{suffix}")
            };
            transaction.execute(
                "UPDATE remote_versions SET path=?1,path_key=?2 WHERE path_key=?3",
                params![next, next.to_lowercase(), key],
            )?;
        }
        let bindings = {
            let mut statement = transaction.prepare(
                "SELECT space_id,directory_id,logical_path,path_key FROM directory_bindings",
            )?;
            statement
                .query_map([], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, String>(3)?,
                    ))
                })?
                .collect::<std::result::Result<Vec<_>, _>>()?
        };
        for (space_id, directory_id, path, key) in bindings {
            if key != source && !key.starts_with(&(source.clone() + "/")) {
                continue;
            }
            let suffix = path
                .split('/')
                .skip(entry.path.split('/').count())
                .collect::<Vec<_>>()
                .join("/");
            let next = if suffix.is_empty() {
                destination.clone()
            } else {
                format!("{destination}/{suffix}")
            };
            transaction.execute("UPDATE directory_bindings SET logical_path=?1,path_key=?2 WHERE space_id=?3 AND directory_id=?4",params![next,next.to_lowercase(),space_id,directory_id])?;
        }
        let remote_files = {
            let mut statement =
                transaction.prepare("SELECT DISTINCT path,path_key FROM remote_versions")?;
            statement
                .query_map([], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                })?
                .collect::<std::result::Result<Vec<_>, _>>()?
        };
        for (path, key) in remote_files {
            if key != source && !key.starts_with(&(source.clone() + "/")) {
                continue;
            }
            let suffix = path
                .split('/')
                .skip(entry.path.split('/').count())
                .collect::<Vec<_>>()
                .join("/");
            let next = if suffix.is_empty() {
                destination.clone()
            } else {
                format!("{destination}/{suffix}")
            };
            transaction.execute(
                "UPDATE remote_versions SET path=?1,path_key=?2 WHERE path_key=?3",
                params![next, next.to_lowercase(), key],
            )?;
        }
        insert_parents(&transaction, &destination, false)?;
        transaction.commit()?;
        Ok(DirectoryEntry {
            id: entry.id,
            path: destination,
        })
    }
}

pub(super) fn ensure_parents(connection: &Connection, path: &str) -> Result<()> {
    insert_parents(connection, path, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migration_exit_worker() -> std::result::Result<(), Box<dyn std::error::Error>> {
        let Some(root) = std::env::var_os("TELE_DRIVE_MIGRATION_CRASH_ROOT") else {
            return Ok(());
        };
        Engine::open(root)?;
        Err("migration did not reach the crash checkpoint".into())
    }

    #[test]
    fn migration_abrupt_exit_rolls_back_schema_parents_and_version()
    -> std::result::Result<(), Box<dyn std::error::Error>> {
        for stage in ["table", "parents", "version"] {
            let directory = tempfile::tempdir()?;
            let root = directory.path().join("repository");
            let source = directory.path().join("source.bin");
            fs::write(&source, b"migration content")?;
            let mut engine = Engine::open(&root)?;
            let task = engine.enqueue(&source, "/Legacy/Deep/file.bin", 4)?;
            engine.run(task.id, None)?;
            let pending = engine.enqueue(&source, "/Pending/Nested/file.bin", 4)?;
            drop(engine);
            let connection = Connection::open(root.join("metadata.db"))?;
            connection.execute_batch(
                "DROP TABLE directory_bindings; DROP TABLE remote_versions; DROP TABLE directories; PRAGMA user_version=1;",
            )?;
            drop(connection);
            let status = std::process::Command::new(std::env::current_exe()?)
                .args(["--exact", "directories::tests::migration_exit_worker"])
                .env("TELE_DRIVE_MIGRATION_CRASH_ROOT", &root)
                .env("TELE_DRIVE_MIGRATION_CRASH_STAGE", stage)
                .stdout(std::process::Stdio::null())
                .status()?;
            assert_eq!(status.code(), Some(92));
            let connection = Connection::open(root.join("metadata.db"))?;
            let version: i64 =
                connection.pragma_query_value(None, "user_version", |row| row.get(0))?;
            assert_eq!(version, 1);
            let tables: i64 = connection.query_row(
                "SELECT count(*) FROM sqlite_master WHERE type='table' AND name='directories'",
                [],
                |row| row.get(0),
            )?;
            assert_eq!(tables, 0);
            drop(connection);
            let engine = Engine::open(&root)?;
            assert_eq!(engine.directories()?.len(), 4);
            assert_eq!(engine.task(pending.id)?.state, TaskState::Queued);
            assert_eq!(
                engine.read_range("/Legacy/Deep/file.bin", 0, 100)?,
                b"migration content"
            );
        }
        Ok(())
    }
}
