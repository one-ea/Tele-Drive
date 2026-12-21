//! Persistent WinFsp file timestamps for the writable drive.
//!
//! Windows file metadata such as creation, access, write and change times is
//! kept in SQLite keyed by the virtual path so it survives unmount/remount and
//! process restarts. Values are raw Windows FILETIME 100-nanosecond ticks.

use super::*;
use serde::Serialize;

/// Persisted timestamps for one virtual file or directory.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct FileTimestamps {
    /// Canonical virtual path.
    pub path: String,
    /// Creation time in Windows FILETIME ticks.
    pub creation_time: u64,
    /// Last access time in Windows FILETIME ticks.
    pub last_access_time: u64,
    /// Last write time in Windows FILETIME ticks.
    pub last_write_time: u64,
    /// Metadata change time in Windows FILETIME ticks.
    pub change_time: u64,
}

pub(super) fn migrate(connection: &mut Connection) -> Result<()> {
    let version: i64 = connection.pragma_query_value(None, "user_version", |row| row.get(0))?;
    if version >= 16 {
        return Ok(());
    }
    let transaction = connection.transaction()?;
    transaction.execute_batch(
        "CREATE TABLE IF NOT EXISTS mount_timestamps (
            path_key TEXT PRIMARY KEY,
            path TEXT NOT NULL,
            creation_time INTEGER NOT NULL CHECK(creation_time >= 0),
            last_access_time INTEGER NOT NULL CHECK(last_access_time >= 0),
            last_write_time INTEGER NOT NULL CHECK(last_write_time >= 0),
            change_time INTEGER NOT NULL CHECK(change_time >= 0)
        );",
    )?;
    transaction.pragma_update(None, "user_version", 16)?;
    transaction.commit()?;
    Ok(())
}

fn row_to_timestamps(row: &rusqlite::Row<'_>) -> rusqlite::Result<FileTimestamps> {
    Ok(FileTimestamps {
        path: row.get(0)?,
        creation_time: read_u64(row, 1)?,
        last_access_time: read_u64(row, 2)?,
        last_write_time: read_u64(row, 3)?,
        change_time: read_u64(row, 4)?,
    })
}

impl Engine {
    /// List persisted virtual-drive timestamps.
    pub fn file_timestamps(&self) -> Result<Vec<FileTimestamps>> {
        let mut statement = self.connection.prepare(
            "SELECT path,creation_time,last_access_time,last_write_time,change_time FROM mount_timestamps ORDER BY path_key",
        )?;
        Ok(statement
            .query_map([], row_to_timestamps)?
            .collect::<std::result::Result<Vec<_>, _>>()?)
    }

    /// Upsert timestamps for one virtual path.
    pub fn set_file_timestamps(
        &mut self,
        path: &str,
        creation_time: u64,
        last_access_time: u64,
        last_write_time: u64,
        change_time: u64,
    ) -> Result<()> {
        let path = normalize_path(path)?;
        let key = path.to_lowercase();
        let to_i64 = |value: u64| {
            i64::try_from(value).map_err(|_| Error::Invalid("timestamp is out of range".into()))
        };
        self.connection.execute(
            "INSERT INTO mount_timestamps(path_key,path,creation_time,last_access_time,last_write_time,change_time) VALUES(?1,?2,?3,?4,?5,?6) ON CONFLICT(path_key) DO UPDATE SET path=excluded.path,creation_time=excluded.creation_time,last_access_time=excluded.last_access_time,last_write_time=excluded.last_write_time,change_time=excluded.change_time",
            params![
                key,
                path,
                to_i64(creation_time)?,
                to_i64(last_access_time)?,
                to_i64(last_write_time)?,
                to_i64(change_time)?
            ],
        )?;
        Ok(())
    }

    /// Remove timestamps for one path and, for directories, all descendants.
    pub fn remove_file_timestamps_tree(&mut self, path: &str) -> Result<()> {
        let path = normalize_path(path)?;
        let key = path.to_lowercase();
        let prefix = if key == "/" {
            "/".to_string()
        } else {
            format!("{key}/")
        };
        self.connection.execute(
            "DELETE FROM mount_timestamps WHERE path_key=?1 OR path_key LIKE ?2 ESCAPE '\\'",
            params![
                key,
                format!(
                    "{}%",
                    prefix
                        .replace('\\', "\\\\")
                        .replace('%', "\\%")
                        .replace('_', "\\_")
                )
            ],
        )?;
        Ok(())
    }

    /// Move timestamps for one path or directory subtree after a rename.
    pub fn move_file_timestamps_tree(&mut self, source: &str, destination: &str) -> Result<()> {
        let source = normalize_path(source)?;
        let destination = normalize_path(destination)?;
        let source_key = source.to_lowercase();
        let destination_key = destination.to_lowercase();
        if source_key == destination_key {
            return Ok(());
        }
        let source_prefix = format!("{source_key}/");
        let escaped = source_prefix
            .replace('\\', "\\\\")
            .replace('%', "\\%")
            .replace('_', "\\_");
        let mut statement = self.connection.prepare(
            "SELECT path,creation_time,last_access_time,last_write_time,change_time FROM mount_timestamps WHERE path_key=?1 OR path_key LIKE ?2 ESCAPE '\\'",
        )?;
        let rows = statement
            .query_map(
                params![source_key, format!("{escaped}%")],
                row_to_timestamps,
            )?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        drop(statement);
        let transaction = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        transaction.execute(
            "DELETE FROM mount_timestamps WHERE path_key=?1 OR path_key LIKE ?2 ESCAPE '\\'",
            params![source_key, format!("{escaped}%")],
        )?;
        // A replaced destination loses its old metadata before the moved tree
        // writes the new entries.
        let destination_prefix = if destination_key == "/" {
            "/".to_string()
        } else {
            format!("{destination_key}/")
        };
        let destination_escaped = destination_prefix
            .replace('\\', "\\\\")
            .replace('%', "\\%")
            .replace('_', "\\_");
        transaction.execute(
            "DELETE FROM mount_timestamps WHERE path_key=?1 OR path_key LIKE ?2 ESCAPE '\\'",
            params![destination_key, format!("{destination_escaped}%")],
        )?;
        for row in rows {
            let suffix = if row.path.to_lowercase() == source_key {
                String::new()
            } else if row.path.len() > source.len()
                && row.path.is_char_boundary(source.len())
                && row.path[..source.len()].eq_ignore_ascii_case(&source)
            {
                row.path[source.len()..].to_string()
            } else {
                row.path
                    .rsplit_once('/')
                    .map(|(_, name)| format!("/{name}"))
                    .unwrap_or_default()
            };
            let new_path = format!("{destination}{suffix}");
            transaction.execute(
                "INSERT INTO mount_timestamps(path_key,path,creation_time,last_access_time,last_write_time,change_time) VALUES(?1,?2,?3,?4,?5,?6)",
                params![
                    new_path.to_lowercase(),
                    new_path,
                    row.creation_time as i64,
                    row.last_access_time as i64,
                    row.last_write_time as i64,
                    row.change_time as i64
                ],
            )?;
        }
        transaction.commit()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timestamps_persist_rename_and_remove_subtrees() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let root = directory.path().join("repository");
        let mut engine = Engine::open(&root)?;
        engine.set_file_timestamps("/Docs", 1, 2, 3, 4)?;
        engine.set_file_timestamps("/Docs/a.txt", 10, 20, 30, 40)?;
        engine.set_file_timestamps("/Docs/Sub/b.txt", 11, 21, 31, 41)?;
        engine.set_file_timestamps("/Other.txt", 5, 6, 7, 8)?;
        let entries = engine.file_timestamps()?;
        assert_eq!(entries.len(), 4);
        let a = entries
            .iter()
            .find(|entry| entry.path == "/Docs/a.txt")
            .ok_or_else(|| Error::NotFound("a".into()))?;
        assert_eq!(a.last_write_time, 30);
        engine.move_file_timestamps_tree("/Docs", "/Archive")?;
        let entries = engine.file_timestamps()?;
        assert!(entries.iter().all(|entry| !entry.path.starts_with("/Docs")));
        assert!(entries.iter().any(|entry| entry.path == "/Archive"));
        let moved = entries
            .iter()
            .find(|entry| entry.path == "/Archive/Sub/b.txt")
            .ok_or_else(|| Error::NotFound("moved b".into()))?;
        assert_eq!(moved.creation_time, 11);
        assert_eq!(moved.change_time, 41);
        assert!(entries.iter().any(|entry| entry.path == "/Other.txt"));
        engine.remove_file_timestamps_tree("/Archive")?;
        let entries = engine.file_timestamps()?;
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].path, "/Other.txt");
        // Reopen verifies persistence through a fresh connection.
        drop(engine);
        let engine = Engine::open(&root)?;
        assert_eq!(engine.file_timestamps()?.len(), 1);
        Ok(())
    }
}
