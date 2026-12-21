//! Redacted diagnostics export for support and M5 diagnostics.

use std::{
    error::Error,
    fs,
    io::Write,
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

use serde_json::{Value, json};

use crate::{cache, i18n::message, network, tdlib};

fn now_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

fn schema_version(root: &Path) -> Option<i64> {
    let database = root.join("metadata.db");
    if !database.is_file() {
        return None;
    }
    let connection =
        rusqlite::Connection::open_with_flags(database, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .ok()?;
    connection
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .ok()
}

fn safe_account_state(root: &Path) -> Value {
    let path = root.join("telegram/account-state.json");
    match fs::read(&path) {
        Ok(bytes) => match serde_json::from_slice::<Value>(&bytes) {
            Ok(value) => json!({
                "present": true,
                "valid": true,
                "authorization": value["authorization"].as_str(),
                "restriction": value["restriction"].as_str(),
                "access": value["access"].as_str(),
            }),
            Err(_) => json!({"present": true, "valid": false}),
        },
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            json!({"present": false, "valid": true})
        }
        Err(_) => json!({"present": true, "valid": false}),
    }
}

fn safe_ui_settings(root: &Path) -> Value {
    let path = root.join("ui-settings.json");
    let value = fs::read(&path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok());
    match value {
        Some(value) => json!({
            "present": true,
            "valid": true,
            "locale": value["locale"].as_str(),
            "theme": value["theme"].as_str(),
            "close_to_tray": value["close_to_tray"].as_bool(),
            "tdlib_path_configured": value["tdlib_path"].as_str().is_some_and(|path| !path.trim().is_empty()),
        }),
        None => json!({"present": path.exists(), "valid": !path.exists()}),
    }
}

fn safe_network(root: &Path) -> Value {
    let configured = root.join("network.json").exists();
    match network::Config::load(root) {
        Ok(config) => json!({
            "configured": configured,
            "valid": true,
            "mode": config.mode,
            "server_configured": config.server.is_some(),
            "port": config.port,
            "authentication": config.username_env.is_some() || config.secret_env.is_some(),
            "automatic_direct_fallback": false,
        }),
        Err(_) => json!({"configured": configured, "valid": false}),
    }
}

/// Build a redacted diagnostics report. Credentials, environment variable
/// names, local paths, session databases and proxy secrets are omitted.
pub fn report(root: &Path, tdlib_path: Option<&Path>) -> Result<Value, Box<dyn Error>> {
    let cache_policy = cache::policy(root)?;
    let winfsp = std::env::var_os("ProgramFiles(x86)")
        .map(std::path::PathBuf::from)
        .map(|root| root.join("WinFsp/bin/winfsp-x64.dll"))
        .is_some_and(|path| path.is_file());
    let telegram = match tdlib_path {
        Some(path) => match tdlib::probe(path) {
            Ok(probe) => json!({
                "status": "loaded",
                "version": probe["version"],
                "login_tested": false
            }),
            Err(_) => json!({"status": "failed", "login_tested": false}),
        },
        None => json!({"status": "not_probed", "login_tested": false}),
    };
    Ok(json!({
        "format": "tele-drive-diagnostics",
        "version": 1,
        "generated_at": now_seconds(),
        "app": {
            "name": "Tele-Drive",
            "version": env!("CARGO_PKG_VERSION"),
            "backend": "local-development"
        },
        "platform": {
            "os": std::env::consts::OS,
            "arch": std::env::consts::ARCH,
            "sqlite": rusqlite::version()
        },
        "repository": {
            "present": root.join("metadata.db").is_file(),
            "schema_version": schema_version(root)
        },
        "cache_policy": cache_policy,
        "network": safe_network(root),
        "account_state": safe_account_state(root),
        "ui": safe_ui_settings(root),
        "native": {
            "winfsp_x64_dll_detected": winfsp,
            "mount_implemented": cfg!(all(windows, target_arch = "x86_64", feature = "mount")),
            "tdlib": telegram
        },
        "redaction": {
            "credentials_included": false,
            "paths_included": false,
            "session_database_included": false
        }
    }))
}

/// Write a redacted diagnostics report to a new local file without overwriting.
pub fn export(
    root: &Path,
    tdlib_path: Option<&Path>,
    output: &Path,
) -> Result<Value, Box<dyn Error>> {
    if output.exists() {
        return Err(message("error.conflict").into());
    }
    let report = report(root, tdlib_path)?;
    let bytes = serde_json::to_vec_pretty(&report)?;
    let parent = output
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;
    let mut temporary = tempfile::NamedTempFile::new_in(parent)?;
    temporary.write_all(&bytes)?;
    temporary.as_file().sync_all()?;
    match temporary.persist_noclobber(output) {
        Ok(_) => {}
        Err(error) if error.error.kind() == std::io::ErrorKind::AlreadyExists => {
            return Err(message("error.conflict").into());
        }
        Err(error) => return Err(error.error.into()),
    }
    Ok(json!({
        "status": "exported",
        "output": output,
        "diagnostics": report
    }))
}
