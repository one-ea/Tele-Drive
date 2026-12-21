//! Redacted structured activity log for CLI and desktop operations.
//!
//! Entries intentionally contain only controlled fields: timestamp, level,
//! sanitized action name, outcome and an optional stable error code. Command
//! arguments, paths, credentials, network secrets and server error text are
//! never written.

use std::{
    error::Error,
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use serde_json::{Value, json};

const LOG_DIRECTORY: &str = "logs";
const LOG_FILE: &str = "activity.jsonl";
const ROTATED_LOG_FILE: &str = "activity.1.jsonl";
const MAX_LOG_BYTES: u64 = 1024 * 1024;

fn now_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

fn sanitize_token(value: &str, maximum: usize) -> String {
    let filtered: String = value
        .chars()
        .filter(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '.' | '_' | '-' | ':')
        })
        .take(maximum)
        .collect();
    if filtered.is_empty() {
        "unknown".into()
    } else {
        filtered
    }
}

fn log_path(root: &Path) -> PathBuf {
    root.join(LOG_DIRECTORY).join(LOG_FILE)
}

/// Append one redacted entry when the repository directory already exists.
pub fn append(
    root: &Path,
    level: &str,
    action: &str,
    outcome: &str,
    code: Option<&str>,
) -> Result<(), Box<dyn Error>> {
    if !root.is_dir() {
        return Ok(());
    }
    let directory = root.join(LOG_DIRECTORY);
    fs::create_dir_all(&directory)?;
    let path = directory.join(LOG_FILE);
    if fs::metadata(&path).is_ok_and(|metadata| metadata.len() >= MAX_LOG_BYTES) {
        let rotated = directory.join(ROTATED_LOG_FILE);
        let _ = fs::remove_file(&rotated);
        fs::rename(&path, rotated)?;
    }
    let level = match level {
        "error" | "warn" | "info" => level,
        _ => "info",
    };
    let outcome = match outcome {
        "ok" | "failed" | "cancelled" => outcome,
        _ => "ok",
    };
    let entry = json!({
        "time": now_seconds(),
        "level": level,
        "action": sanitize_token(action, 80),
        "outcome": outcome,
        "code": code.map(|value| sanitize_token(value, 64)),
    });
    let mut file = OpenOptions::new().create(true).append(true).open(path)?;
    serde_json::to_writer(&mut file, &entry)?;
    file.write_all(b"\n")?;
    file.flush()?;
    Ok(())
}

/// Read the newest `limit` valid entries in chronological order.
pub fn tail(root: &Path, limit: usize) -> Result<Vec<Value>, Box<dyn Error>> {
    let limit = limit.clamp(1, 1000);
    let bytes = match fs::read(log_path(root)) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error.into()),
    };
    let text = String::from_utf8_lossy(&bytes);
    let entries = text
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .collect::<Vec<_>>();
    Ok(entries
        .into_iter()
        .rev()
        .take(limit)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect())
}

/// Export a bounded redacted log snapshot to a new JSON file.
pub fn export(root: &Path, destination: &Path, limit: usize) -> Result<Value, Box<dyn Error>> {
    if destination.exists() {
        return Err("error.conflict".into());
    }
    let entries = tail(root, limit)?;
    let document = json!({
        "format": "tele-drive-activity-log",
        "version": 1,
        "exported_at": now_seconds(),
        "entries": entries,
    });
    let parent = destination
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    if !parent.is_dir() {
        return Err("error.not_found".into());
    }
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(destination)?;
    serde_json::to_writer_pretty(&mut file, &document)?;
    file.write_all(b"\n")?;
    file.sync_all()?;
    Ok(json!({
        "status": "exported",
        "format": "tele-drive-activity-log",
        "entries": document["entries"].as_array().map(Vec::len).unwrap_or(0),
        "output": destination,
        "contains_credentials": false,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn append_sanitizes_and_skips_missing_repositories() -> Result<(), Box<dyn Error>> {
        let directory = tempfile::tempdir()?;
        let missing = directory.path().join("missing");
        append(&missing, "info", "cli.init", "ok", None)?;
        assert!(!missing.exists());

        let root = directory.path().join("repository");
        fs::create_dir_all(&root)?;
        append(&root, "info", "cli.sync-run", "ok", None)?;
        append(
            &root,
            "error",
            "cli.telegram-store secret=value",
            "failed",
            Some("error.network token"),
        )?;
        let entries = tail(&root, 10)?;
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0]["action"], "cli.sync-run");
        assert_eq!(entries[1]["action"], "cli.telegram-storesecretvalue");
        assert_eq!(entries[1]["code"], "error.networktoken");
        assert!(!serde_json::to_string(&entries)?.contains("secret=value"));
        Ok(())
    }
}
