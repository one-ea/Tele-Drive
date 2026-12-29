//! Synchronization profile management and remote execution.
//!
//! Planning lives in the core `sync` module. This module executes persisted
//! difference logs through the existing upload, download and remote-delete
//! entry points, and records baseline state after each successful action.

use std::{
    collections::BTreeSet,
    error::Error,
    fs,
    io::Read,
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

use serde_json::{Value, json};
use tele_drive_core::{
    Engine, SyncConflictResolution, SyncDiffAction, SyncDiffStatus, SyncPlan, SyncProfileInput,
    SyncRunStatus, SyncSnapshotWatchInput, TombstoneSide, map_component, with_collision_suffix,
};

use crate::{
    i18n::{Locale, message},
    recovery, telegram,
};

fn now_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

fn sha256_file(path: &Path) -> Result<String, Box<dyn Error>> {
    use sha2::{Digest, Sha256};
    let mut file = fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0_u8; 1024 * 1024];
    loop {
        let count = file.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        hasher.update(&buffer[..count]);
    }
    Ok(hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
}

fn sha256_bytes(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

struct AutoMerge {
    bytes: Vec<u8>,
    sha256: String,
    base_sha256: String,
    strategy: &'static str,
}

fn try_auto_merge_conflict(
    root: &Path,
    profile_id: i64,
    relative_path: &str,
    local_path: &Path,
    remote_path: &Path,
    local_sha256: &str,
    remote_sha256: &str,
) -> Result<Option<AutoMerge>, Box<dyn Error>> {
    let engine = Engine::open(root)?;
    let key = tele_drive_core::comparison_key(relative_path);
    let state = engine
        .sync_states(profile_id)?
        .into_iter()
        .find(|state| state.relative_key == key);
    let Some(state) = state else {
        return Ok(None);
    };
    if !state
        .local_sha256
        .eq_ignore_ascii_case(&state.remote_sha256)
    {
        return Ok(None);
    }
    let base_sha256 = state.local_sha256;
    let Some(base) = engine.load_sync_base(&base_sha256)? else {
        return Ok(None);
    };
    let local_bytes = fs::read(local_path)?;
    if !sha256_bytes(&local_bytes).eq_ignore_ascii_case(local_sha256) {
        return Err(message("error.source_changed").into());
    }
    let remote_bytes = fs::read(remote_path)?;
    if !sha256_bytes(&remote_bytes).eq_ignore_ascii_case(remote_sha256) {
        return Err(message("error.integrity").into());
    }
    let Some(merged) = tele_drive_core::merge_three_way(&base, &local_bytes, &remote_bytes) else {
        return Ok(None);
    };
    let sha256 = sha256_bytes(&merged.bytes);
    Ok(Some(AutoMerge {
        bytes: merged.bytes,
        sha256,
        base_sha256,
        strategy: merged.strategy,
    }))
}

fn localized_text(error: &(dyn Error + 'static), locale: Locale) -> String {
    let report = locale.error_json(error);
    let text = report["error"].as_str().unwrap_or("operation failed");
    let code = report["code"].as_str().unwrap_or("error.operation");
    format!("{text} ({code})")
}

pub fn save_profile(
    root: &Path,
    id: Option<i64>,
    input: &SyncProfileInput,
) -> Result<Value, Box<dyn Error>> {
    let mut engine = Engine::open(root)?;
    let profile = engine.save_sync_profile(id, input)?;
    Ok(serde_json::to_value(profile)?)
}

pub fn list_profiles(root: &Path) -> Result<Value, Box<dyn Error>> {
    let engine = Engine::open(root)?;
    Ok(serde_json::to_value(engine.sync_profiles()?)?)
}

pub fn delete_profile(root: &Path, id: i64) -> Result<Value, Box<dyn Error>> {
    let mut engine = Engine::open(root)?;
    engine.delete_sync_profile(id)?;
    Ok(json!({"status": "deleted", "id": id}))
}

pub fn plan(
    root: &Path,
    profile_id: i64,
    force_mass_delete: bool,
) -> Result<Value, Box<dyn Error>> {
    let mut engine = Engine::open(root)?;
    let plan = engine.plan_sync(profile_id, force_mass_delete)?;
    Ok(serde_json::to_value(plan)?)
}

pub fn runs(root: &Path, profile_id: Option<i64>) -> Result<Value, Box<dyn Error>> {
    let engine = Engine::open(root)?;
    Ok(serde_json::to_value(engine.sync_runs(profile_id)?)?)
}

/// Publish a validated synchronization snapshot as a metadata document.
pub fn snapshot_publish(
    library: &Path,
    root: &Path,
    chat: i64,
    snapshot: &Path,
    receipt: &Path,
    locale: Locale,
) -> Result<Value, Box<dyn Error>> {
    let _snapshot_value = Engine::load_sync_snapshot(snapshot)?;
    let temporary = tempfile::tempdir()?;
    let marked = temporary.path().join("tele-drive-sync-snapshot-v1.json");
    fs::copy(snapshot, &marked)?;
    telegram::upload(library, root, chat, &marked, receipt, locale)
}

/// Discover the newest marked synchronization snapshot in a chat, download
/// and validate it, then import it into the repository in one operation.
pub fn snapshot_pull(
    library: &Path,
    root: &Path,
    chat: i64,
    local_root: Option<&Path>,
    max_pages: u32,
    locale: Locale,
) -> Result<Value, Box<dyn Error>> {
    if chat == 0 || !(1..=100).contains(&max_pages) {
        return Err(message("error.transfer_input").into());
    }
    let telegram_dir = root.join("telegram");
    fs::create_dir_all(&telegram_dir)?;
    let temporary = tempfile::tempdir_in(&telegram_dir)?;
    let snapshot_path = temporary.path().join("sync-snapshot.json");
    let discovery =
        telegram::discover_sync_snapshot(library, root, chat, &snapshot_path, max_pages, locale)?;
    let mut engine = Engine::open(root)?;
    let snapshot = engine.import_sync_snapshot_with_local_root(&snapshot_path, local_root)?;
    Ok(json!({
        "status": "snapshot_pulled",
        "discovery": discovery,
        "snapshot": snapshot
    }))
}

/// Create or update a persisted background snapshot-pull watch.
pub fn snapshot_watch_save(
    root: &Path,
    id: Option<i64>,
    input: &SyncSnapshotWatchInput,
) -> Result<Value, Box<dyn Error>> {
    let mut engine = Engine::open(root)?;
    let watch = engine.save_sync_snapshot_watch(id, input)?;
    Ok(serde_json::to_value(watch)?)
}

/// List persisted background snapshot-pull watches.
pub fn snapshot_watch_list(root: &Path) -> Result<Value, Box<dyn Error>> {
    let engine = Engine::open(root)?;
    Ok(serde_json::to_value(engine.sync_snapshot_watches()?)?)
}

/// Delete a background snapshot-pull watch.
pub fn snapshot_watch_remove(root: &Path, id: i64) -> Result<Value, Box<dyn Error>> {
    let mut engine = Engine::open(root)?;
    engine.delete_sync_snapshot_watch(id)?;
    Ok(json!({"status": "deleted", "id": id}))
}

/// Pull one configured snapshot watch immediately and persist its result.
pub fn snapshot_watch_run(
    library: &Path,
    root: &Path,
    id: i64,
    locale: Locale,
) -> Result<Value, Box<dyn Error>> {
    let watch = {
        let engine = Engine::open(root)?;
        engine.sync_snapshot_watch(id)?
    };
    let local_root = watch.local_root.as_deref().map(Path::new);
    match snapshot_pull(
        library,
        root,
        watch.chat_id,
        local_root,
        watch.max_pages,
        locale,
    ) {
        Ok(mut report) => {
            let message_id = report["discovery"]["message_id"]
                .as_str()
                .map(str::to_string);
            let sha256 = report["discovery"]["sha256"].as_str().map(str::to_string);
            let mut engine = Engine::open(root)?;
            let updated = engine.record_sync_snapshot_watch_result(
                id,
                true,
                None,
                message_id.as_deref(),
                sha256.as_deref(),
            )?;
            report["watch"] = serde_json::to_value(updated)?;
            Ok(report)
        }
        Err(error) => {
            let description = localized_text(error.as_ref(), locale);
            if let Ok(mut engine) = Engine::open(root) {
                let _ = engine.record_sync_snapshot_watch_result(
                    id,
                    false,
                    Some(&description),
                    None,
                    None,
                );
            }
            Err(error)
        }
    }
}

/// Pull every enabled snapshot watch whose interval has elapsed.
pub fn snapshot_watch_run_due(
    library: &Path,
    root: &Path,
    locale: Locale,
) -> Result<Value, Box<dyn Error>> {
    let due = {
        let engine = Engine::open(root)?;
        engine.due_sync_snapshot_watches(now_seconds())?
    };
    let mut reports = Vec::new();
    for watch in due {
        match snapshot_watch_run(library, root, watch.id, locale) {
            Ok(report) => reports.push(json!({
                "watch_id": watch.id,
                "name": watch.name,
                "report": report
            })),
            Err(error) => reports.push(json!({
                "watch_id": watch.id,
                "name": watch.name,
                "status": "failed",
                "error": localized_text(error.as_ref(), locale)
            })),
        }
    }
    Ok(json!({"status": "checked", "ran": reports}))
}

/// Fetch a confirmed snapshot receipt and validate its downloaded payload.
pub fn snapshot_fetch(
    library: &Path,
    root: &Path,
    receipt: &Path,
    output: &Path,
    locale: Locale,
) -> Result<Value, Box<dyn Error>> {
    let receipt_data: Value = serde_json::from_slice(&fs::read(receipt)?)?;
    if receipt_data["version"] != 2 || receipt_data["status"] != "uploaded" {
        return Err(message("error.recovery_package").into());
    }
    let chat = receipt_data["chat_id"]
        .as_str()
        .and_then(|value| value.parse::<i64>().ok())
        .filter(|value| *value != 0)
        .ok_or_else(|| message("error.recovery_package"))?;
    let message_id = receipt_data["message_id"]
        .as_str()
        .and_then(|value| value.parse::<i64>().ok())
        .filter(|value| *value > 0)
        .ok_or_else(|| message("error.recovery_package"))?;
    let digest = receipt_data["sha256"]
        .as_str()
        .ok_or_else(|| message("error.recovery_package"))?;
    if output.exists() {
        return Err(message("error.recovery_destination").into());
    }
    telegram::download_metadata(library, root, chat, message_id, digest, output, locale)?;
    if let Err(error) = Engine::load_sync_snapshot(output) {
        let _ = fs::remove_file(output);
        return Err(error.into());
    }
    Ok(json!({"status":"snapshot_fetched","output":output}))
}

fn move_to_sync_trash(
    root: &Path,
    profile_id: i64,
    run_id: i64,
    source: &Path,
    relative_path: &str,
) -> Result<std::path::PathBuf, Box<dyn Error>> {
    let destination = root
        .join("sync-trash")
        .join(profile_id.to_string())
        .join(run_id.to_string())
        .join(relative_path);
    if let Some(parent) = destination.parent() {
        fs::create_dir_all(parent)?;
    }
    if destination.exists() {
        let unique = destination.with_extension(format!(
            "conflict-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or_default()
        ));
        fs::rename(source, &unique)?;
        return Ok(unique);
    }
    match fs::rename(source, &destination) {
        Ok(()) => Ok(destination),
        Err(error) if error.kind() == std::io::ErrorKind::CrossesDevices => {
            fs::copy(source, &destination)?;
            fs::remove_file(source)?;
            Ok(destination)
        }
        Err(error) => Err(error.into()),
    }
}

fn space_ready_for_destination(root: &Path, destination_root: &str) -> Result<(), String> {
    let space = std::fs::read(root.join("telegram/space.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .ok_or_else(|| "space_missing".to_string())?;
    let top = destination_root
        .trim_start_matches('/')
        .split('/')
        .next()
        .unwrap_or_default();
    if space["status"] != "ready" || space["directories"][top.to_lowercase()]["status"] != "ready" {
        return Err(format!("topic_missing: {top}"));
    }
    Ok(())
}

/// Plan and execute a sync profile. Returns a JSON report containing the run
/// and all difference entries.
pub fn run_profile(
    library: &Path,
    root: &Path,
    profile_id: i64,
    force_mass_delete: bool,
    part_size: u64,
    key: Option<&[u8; 32]>,
    locale: Locale,
) -> Result<Value, Box<dyn Error>> {
    if part_size == 0 {
        return Err(message("error.multipart_size").into());
    }
    let upload_encryption = crate::encryption::upload_encryption_with_key(root, key)?;
    let mut engine = Engine::open(root)?;
    let plan = match engine.plan_sync(profile_id, force_mass_delete) {
        Ok(plan) => plan,
        Err(error) => {
            let description = localized_text(&error, locale);
            let _ = engine.record_sync_failure(profile_id, &description);
            return Err(error.into());
        }
    };
    if plan.run.status == SyncRunStatus::NeedsConfirmation {
        return Ok(json!({
            "status": "needs_confirmation",
            "run": plan.run,
            "entries": plan.entries
        }));
    }
    let profile = engine.sync_profile(profile_id)?;
    let run = engine.start_sync_run(plan.run.id)?;
    let run_id = run.id;
    drop(engine);

    if plan.run.uploads > 0
        && let Err(space_error) = space_ready_for_destination(root, &profile.destination_root)
    {
        let mut engine = Engine::open(root)?;
        for entry in &plan.entries {
            if entry.action == SyncDiffAction::Upload && entry.status == SyncDiffStatus::Planned {
                engine.update_sync_diff(entry.id, SyncDiffStatus::Failed, Some(&space_error))?;
            }
        }
        let run = engine.finish_sync_run(run_id)?;
        let entries = engine.sync_run_diffs(run_id)?;
        return Ok(json!({"status": run.status, "run": run, "entries": entries}));
    }

    let space_path = root.join("telegram/space.json");
    let catalogue_path = root.join("telegram/catalogue.json");
    let receipts = root.join("telegram/sync/receipts");
    fs::create_dir_all(&receipts)?;

    for entry in &plan.entries {
        if entry.status != SyncDiffStatus::Planned {
            continue;
        }
        {
            let mut engine = Engine::open(root)?;
            engine.update_sync_diff(entry.id, SyncDiffStatus::Running, None)?;
        }
        // A manually resolved conflict reuses the verified upload/download
        // execution paths instead of overwriting either side silently.
        let conflict_resolution = if entry.action == SyncDiffAction::Conflict {
            let engine = Engine::open(root)?;
            engine.sync_conflict_resolution(profile_id, &entry.relative_path)?
        } else {
            None
        };
        let effective_action = match (entry.action, conflict_resolution) {
            (SyncDiffAction::Conflict, Some(SyncConflictResolution::KeepLocal)) => {
                SyncDiffAction::Upload
            }
            (SyncDiffAction::Conflict, Some(SyncConflictResolution::KeepRemote)) => {
                SyncDiffAction::Download
            }
            (action, _) => action,
        };
        let result: Result<(), Box<dyn Error>> = match effective_action {
            SyncDiffAction::Upload => (|| {
                let local_path = entry
                    .local_path
                    .as_deref()
                    .ok_or_else(|| message("error.transfer_input"))?;
                let remote_path = entry
                    .remote_path
                    .as_deref()
                    .ok_or_else(|| message("error.transfer_input"))?;
                let expected_local = entry
                    .local_sha256
                    .as_deref()
                    .ok_or_else(|| message("error.transfer_input"))?;
                if sha256_file(Path::new(local_path))? != expected_local {
                    return Err(message("error.source_changed").into());
                }
                let receipt = receipts.join(format!("{profile_id}-{run_id}-{}.json", entry.id));
                recovery::store(
                    library,
                    root,
                    recovery::StoreRequest {
                        space: &space_path,
                        catalogue: &catalogue_path,
                        path: remote_path,
                        receipt: &receipt,
                        source: Path::new(local_path),
                        part_size,
                        encryption: upload_encryption.as_ref().map(|(key, chunk_size)| {
                            recovery::StoreEncryption {
                                key,
                                chunk_size: *chunk_size,
                            }
                        }),
                    },
                    locale,
                )?;
                let mut engine = Engine::open(root)?;
                let version = engine
                    .latest_remote_versions()?
                    .into_iter()
                    .find(|version| version.path.eq_ignore_ascii_case(remote_path))
                    .ok_or_else(|| message("error.transfer_response"))?;
                engine.record_sync_state(
                    profile_id,
                    &entry.relative_path,
                    expected_local,
                    &version.content_sha256,
                    remote_path,
                )?;
                let _ = engine.store_sync_base_file(expected_local, Path::new(local_path));
                Ok(())
            })(),
            SyncDiffAction::Download => (|| {
                let destination = entry
                    .local_path
                    .as_deref()
                    .ok_or_else(|| message("error.transfer_input"))?;
                let remote_path = entry
                    .remote_path
                    .as_deref()
                    .ok_or_else(|| message("error.transfer_input"))?;
                let expected_content = entry
                    .remote_content_sha256
                    .as_deref()
                    .ok_or_else(|| message("error.transfer_input"))?;
                let expected_sha = entry
                    .remote_sha256
                    .as_deref()
                    .ok_or_else(|| message("error.transfer_input"))?;
                let chat = entry
                    .remote_chat_id
                    .ok_or_else(|| message("error.transfer_input"))?;
                let message_id = entry
                    .remote_message_id
                    .ok_or_else(|| message("error.transfer_input"))?;
                let multipart = entry.remote_multipart.unwrap_or(false);
                let remote_encrypted = {
                    let engine = Engine::open(root)?;
                    let current = engine
                        .latest_remote_versions()?
                        .into_iter()
                        .find(|version| version.path.eq_ignore_ascii_case(remote_path));
                    match current {
                        Some(version)
                            if version.content_sha256 == expected_content
                                && version.message_id == message_id
                                && version.chat_id == chat =>
                        {
                            version.encrypted
                        }
                        _ => return Err(message("error.conflict").into()),
                    }
                };
                let destination = Path::new(destination);
                let parent = destination
                    .parent()
                    .filter(|path| !path.as_os_str().is_empty())
                    .unwrap_or_else(|| Path::new("."));
                fs::create_dir_all(parent)?;
                let temporary = tempfile::tempdir_in(parent)?;
                let temp_path = temporary.path().join("download.bin");
                if remote_encrypted {
                    let key = key.ok_or_else(|| message("error.vault_material"))?;
                    if multipart {
                        telegram::multipart_download_encrypted(
                            library,
                            root,
                            chat,
                            message_id,
                            expected_sha,
                            expected_content,
                            key,
                            &temp_path,
                            locale,
                        )?;
                    } else {
                        telegram::download_encrypted(
                            library,
                            root,
                            chat,
                            message_id,
                            expected_sha,
                            expected_content,
                            key,
                            &temp_path,
                            locale,
                        )?;
                    }
                } else if multipart {
                    telegram::multipart_download(
                        library,
                        root,
                        chat,
                        message_id,
                        expected_sha,
                        &temp_path,
                        locale,
                    )?;
                } else {
                    telegram::download(
                        library,
                        root,
                        chat,
                        message_id,
                        expected_sha,
                        &temp_path,
                        locale,
                    )?;
                }
                let actual = sha256_file(&temp_path)?;
                if !actual.eq_ignore_ascii_case(expected_content) {
                    return Err(message("error.integrity").into());
                }
                if destination.exists() {
                    move_to_sync_trash(
                        root,
                        profile_id,
                        run_id,
                        destination,
                        &entry.relative_path,
                    )?;
                }
                fs::rename(&temp_path, destination)?;
                let mut engine = Engine::open(root)?;
                engine.record_sync_state(
                    profile_id,
                    &entry.relative_path,
                    expected_content,
                    expected_content,
                    remote_path,
                )?;
                let _ = engine.store_sync_base_file(expected_content, destination);
                Ok(())
            })(),
            SyncDiffAction::DeleteRemote => (|| {
                let chat = entry
                    .remote_chat_id
                    .ok_or_else(|| message("error.transfer_input"))?;
                let message_id = entry
                    .remote_message_id
                    .ok_or_else(|| message("error.transfer_input"))?;
                let multipart = entry.remote_multipart.unwrap_or(false);
                telegram::delete_remote_message(
                    library, root, chat, message_id, multipart, locale,
                )?;
                let mut engine = Engine::open(root)?;
                engine.remove_sync_state(profile_id, &entry.relative_path)?;
                engine.record_sync_tombstone(
                    profile_id,
                    &entry.relative_path,
                    entry.remote_path.as_deref(),
                    TombstoneSide::Remote,
                    entry.remote_content_sha256.as_deref(),
                    run_id,
                    &entry.reason,
                )?;
                Ok(())
            })(),
            SyncDiffAction::DeleteLocal => (|| {
                let local_path = entry
                    .local_path
                    .as_deref()
                    .ok_or_else(|| message("error.transfer_input"))?;
                let local_path = Path::new(local_path);
                if local_path.exists() {
                    let expected = entry
                        .local_sha256
                        .as_deref()
                        .ok_or_else(|| message("error.transfer_input"))?;
                    if sha256_file(local_path)? != expected {
                        return Err(message("error.source_changed").into());
                    }
                    move_to_sync_trash(root, profile_id, run_id, local_path, &entry.relative_path)?;
                }
                let mut engine = Engine::open(root)?;
                engine.remove_sync_state(profile_id, &entry.relative_path)?;
                engine.record_sync_tombstone(
                    profile_id,
                    &entry.relative_path,
                    entry.remote_path.as_deref(),
                    TombstoneSide::Local,
                    entry.local_sha256.as_deref(),
                    run_id,
                    &entry.reason,
                )?;
                Ok(())
            })(),
            SyncDiffAction::Conflict => (|| {
                let profile = {
                    let engine = Engine::open(root)?;
                    engine.sync_profile(profile_id)?
                };
                space_ready_for_destination(root, &profile.destination_root)?;
                let local_path = Path::new(
                    entry
                        .local_path
                        .as_deref()
                        .ok_or_else(|| message("error.transfer_input"))?,
                );
                let local_sha = entry
                    .local_sha256
                    .as_deref()
                    .ok_or_else(|| message("error.transfer_input"))?;
                if !local_path.is_file() || sha256_file(local_path)? != local_sha {
                    return Err(message("error.source_changed").into());
                }
                let remote_path = entry
                    .remote_path
                    .as_deref()
                    .ok_or_else(|| message("error.transfer_input"))?;
                let chat = entry
                    .remote_chat_id
                    .ok_or_else(|| message("error.transfer_input"))?;
                let message_id = entry
                    .remote_message_id
                    .ok_or_else(|| message("error.transfer_input"))?;
                let multipart = entry.remote_multipart.unwrap_or(false);
                let remote_content = entry
                    .remote_content_sha256
                    .as_deref()
                    .ok_or_else(|| message("error.transfer_input"))?;
                let remote_sha = entry
                    .remote_sha256
                    .as_deref()
                    .ok_or_else(|| message("error.transfer_input"))?;
                let remote_encrypted = {
                    let engine = Engine::open(root)?;
                    let current = engine
                        .latest_remote_versions()?
                        .into_iter()
                        .find(|version| version.path.eq_ignore_ascii_case(remote_path));
                    match current {
                        Some(version)
                            if version.content_sha256 == remote_content
                                && version.message_id == message_id
                                && version.chat_id == chat =>
                        {
                            version.encrypted
                        }
                        _ => return Err(message("error.conflict").into()),
                    }
                };
                let (parent_rel, file_name) = match entry.relative_path.rsplit_once('/') {
                    Some((parent, name)) => (Some(parent), name),
                    None => (None, entry.relative_path.as_str()),
                };
                let (base, extension) = match file_name.rfind('.') {
                    Some(dot) if dot > 0 && file_name[dot..].encode_utf16().count() <= 64 => {
                        (&file_name[..dot], &file_name[dot..])
                    }
                    _ => (file_name, ""),
                };
                let conflict_base = format!("{base} (conflict {run_id}){extension}");
                let mut conflict_name = map_component(&conflict_base, "conflict").mapped;
                let remote_paths: BTreeSet<String> = {
                    let engine = Engine::open(root)?;
                    engine
                        .latest_remote_versions()?
                        .into_iter()
                        .map(|version| version.path.to_lowercase())
                        .collect()
                };
                let mut conflict_local_path = local_path
                    .parent()
                    .unwrap_or_else(|| Path::new("."))
                    .join(&conflict_name);
                let mut conflict_relative = match parent_rel {
                    Some(parent) => format!("{parent}/{conflict_name}"),
                    None => conflict_name.clone(),
                };
                let mut remote_conflict_path =
                    format!("{}/{}", profile.destination_root, conflict_relative);
                let mut suffix = 2_u32;
                while conflict_local_path.exists()
                    || remote_paths.contains(&remote_conflict_path.to_lowercase())
                {
                    if suffix > 10_000 {
                        return Err(message("error.conflict").into());
                    }
                    conflict_name = with_collision_suffix(&conflict_base, suffix);
                    conflict_local_path = local_path
                        .parent()
                        .unwrap_or_else(|| Path::new("."))
                        .join(&conflict_name);
                    conflict_relative = match parent_rel {
                        Some(parent) => format!("{parent}/{conflict_name}"),
                        None => conflict_name.clone(),
                    };
                    remote_conflict_path =
                        format!("{}/{}", profile.destination_root, conflict_relative);
                    suffix += 1;
                }
                let parent = local_path
                    .parent()
                    .filter(|path| !path.as_os_str().is_empty())
                    .unwrap_or_else(|| Path::new("."));
                let temporary = tempfile::tempdir_in(parent)?;
                let temp_path = temporary.path().join("remote-conflict.bin");
                if remote_encrypted {
                    let key = key.ok_or_else(|| message("error.vault_material"))?;
                    if multipart {
                        telegram::multipart_download_encrypted(
                            library,
                            root,
                            chat,
                            message_id,
                            remote_sha,
                            remote_content,
                            key,
                            &temp_path,
                            locale,
                        )?;
                    } else {
                        telegram::download_encrypted(
                            library,
                            root,
                            chat,
                            message_id,
                            remote_sha,
                            remote_content,
                            key,
                            &temp_path,
                            locale,
                        )?;
                    }
                } else if multipart {
                    telegram::multipart_download(
                        library, root, chat, message_id, remote_sha, &temp_path, locale,
                    )?;
                } else {
                    telegram::download(
                        library, root, chat, message_id, remote_sha, &temp_path, locale,
                    )?;
                }
                if !sha256_file(&temp_path)?.eq_ignore_ascii_case(remote_content) {
                    return Err(message("error.integrity").into());
                }
                if let Some(merged) = try_auto_merge_conflict(
                    root,
                    profile_id,
                    &entry.relative_path,
                    local_path,
                    &temp_path,
                    local_sha,
                    remote_content,
                )? {
                    let merged_sha = merged.sha256.clone();
                    let parent = local_path
                        .parent()
                        .filter(|path| !path.as_os_str().is_empty())
                        .unwrap_or_else(|| Path::new("."));
                    let temporary = tempfile::tempdir_in(parent)?;
                    let merged_path = temporary.path().join("merged.bin");
                    fs::write(&merged_path, &merged.bytes)?;
                    if merged_sha != remote_content {
                        let receipt = receipts
                            .join(format!("{profile_id}-{run_id}-merged-{}.json", entry.id));
                        let encryption = if let Some((key, chunk_size)) = upload_encryption {
                            Some((key, chunk_size))
                        } else if remote_encrypted {
                            Some((
                                *key.ok_or_else(|| message("error.vault_material"))?,
                                crate::encryption::configured_chunk_size(root)?
                                    .unwrap_or(1024 * 1024),
                            ))
                        } else {
                            None
                        };
                        let store_report = recovery::store(
                            library,
                            root,
                            recovery::StoreRequest {
                                space: &space_path,
                                catalogue: &catalogue_path,
                                path: remote_path,
                                receipt: &receipt,
                                source: &merged_path,
                                part_size,
                                encryption: encryption.as_ref().map(|(key, chunk_size)| {
                                    recovery::StoreEncryption {
                                        key,
                                        chunk_size: *chunk_size,
                                    }
                                }),
                            },
                            locale,
                        )?;
                        let uploaded_sha = if store_report["upload"]["encrypted"] == true {
                            store_report["upload"]["plaintext_sha256"].as_str()
                        } else {
                            store_report["upload"]["manifest"]["file_sha256"].as_str()
                        };
                        if uploaded_sha != Some(merged_sha.as_str()) {
                            return Err(message("error.integrity").into());
                        }
                    }
                    match fs::rename(&merged_path, local_path) {
                        Ok(()) => {}
                        Err(_) => fs::write(local_path, &merged.bytes)?,
                    }
                    let mut engine = Engine::open(root)?;
                    engine.record_sync_state(
                        profile_id,
                        &entry.relative_path,
                        &merged_sha,
                        &merged_sha,
                        remote_path,
                    )?;
                    engine.store_sync_base_bytes(&merged_sha, &merged.bytes)?;
                    let details = json!({
                        "strategy": merged.strategy,
                        "base_sha256": merged.base_sha256,
                        "local_sha256": local_sha,
                        "remote_sha256": remote_content,
                        "merged_sha256": merged_sha,
                    })
                    .to_string();
                    engine.record_sync_event(
                        profile_id,
                        "content_auto_merged",
                        Some(&entry.relative_path),
                        Some(&merged_sha),
                        Some(run_id),
                        &details,
                    )?;
                    return Ok(());
                }
                {
                    let engine = Engine::open(root)?;
                    let _ = engine.store_sync_base_file(local_sha, local_path);
                    let _ = engine.store_sync_base_file(remote_content, &temp_path);
                }
                // Preserve the local version as a conflict copy locally and
                // remotely before replacing the original with the remote one.
                fs::copy(local_path, &conflict_local_path)?;
                let receipt =
                    receipts.join(format!("{profile_id}-{run_id}-conflict-{}.json", entry.id));
                let encryption = if let Some((key, chunk_size)) = upload_encryption {
                    Some((key, chunk_size))
                } else if remote_encrypted {
                    Some((
                        *key.ok_or_else(|| message("error.vault_material"))?,
                        crate::encryption::configured_chunk_size(root)?.unwrap_or(1024 * 1024),
                    ))
                } else {
                    None
                };
                recovery::store(
                    library,
                    root,
                    recovery::StoreRequest {
                        space: &space_path,
                        catalogue: &catalogue_path,
                        path: &remote_conflict_path,
                        receipt: &receipt,
                        source: &conflict_local_path,
                        part_size,
                        encryption: encryption.as_ref().map(|(key, chunk_size)| {
                            recovery::StoreEncryption {
                                key,
                                chunk_size: *chunk_size,
                            }
                        }),
                    },
                    locale,
                )?;
                match fs::rename(&temp_path, local_path) {
                    Ok(()) => {}
                    Err(_) => {
                        let _ = fs::remove_file(local_path);
                        if let Err(error) = fs::rename(&temp_path, local_path) {
                            let _ = fs::copy(&conflict_local_path, local_path);
                            return Err(error.into());
                        }
                    }
                }
                let mut engine = Engine::open(root)?;
                engine.record_sync_state(
                    profile_id,
                    &entry.relative_path,
                    remote_content,
                    remote_content,
                    remote_path,
                )?;
                engine.record_sync_state(
                    profile_id,
                    &conflict_relative,
                    local_sha,
                    local_sha,
                    &remote_conflict_path,
                )?;
                let details = serde_json::json!({
                    "resolution": "keep_both",
                    "conflict_path": conflict_relative,
                    "conflict_remote_path": remote_conflict_path,
                })
                .to_string();
                engine.record_sync_event(
                    profile_id,
                    "conflict_kept_both",
                    Some(&entry.relative_path),
                    Some(local_sha),
                    Some(run_id),
                    &details,
                )?;
                Ok(())
            })(),
            SyncDiffAction::Skip => Ok(()),
        };
        let mut engine = Engine::open(root)?;
        match result {
            Ok(()) => {
                engine.update_sync_diff(entry.id, SyncDiffStatus::Done, None)?;
                if entry.action == SyncDiffAction::Conflict && conflict_resolution.is_some() {
                    engine.set_sync_conflict_resolution(profile_id, &entry.relative_path, None)?;
                    let resolution = if effective_action == SyncDiffAction::Upload {
                        "keep_local"
                    } else {
                        "keep_remote"
                    };
                    let details = json!({"resolution": resolution}).to_string();
                    engine.record_sync_event(
                        profile_id,
                        "conflict_resolved",
                        Some(&entry.relative_path),
                        entry
                            .local_sha256
                            .as_deref()
                            .or(entry.remote_content_sha256.as_deref()),
                        Some(run_id),
                        &details,
                    )?;
                }
            }
            Err(error) => {
                let description = localized_text(error.as_ref(), locale);
                engine.update_sync_diff(entry.id, SyncDiffStatus::Failed, Some(&description))?;
            }
        }
    }
    let mut engine = Engine::open(root)?;
    let run = engine.finish_sync_run(run_id)?;
    let entries = engine.sync_run_diffs(run_id)?;
    if run.status == SyncRunStatus::Completed
        && entries
            .iter()
            .all(|entry| entry.status == SyncDiffStatus::Done)
    {
        let cursor = run.id.to_string();
        engine.set_sync_cursor(profile_id, &cursor, &cursor, run.id)?;
    }
    Ok(json!({"status": run.status, "run": run, "entries": entries}))
}

/// Run every enabled profile whose interval has elapsed.
pub fn run_due(
    library: &Path,
    root: &Path,
    force_mass_delete: bool,
    part_size: u64,
    key: Option<&[u8; 32]>,
    locale: Locale,
) -> Result<Value, Box<dyn Error>> {
    let due: Vec<(i64, String)> = {
        let engine = Engine::open(root)?;
        let now = now_seconds();
        engine
            .sync_profiles()?
            .into_iter()
            .filter(|profile| profile.enabled && tele_drive_core::sync_profile_due(profile, now))
            .map(|profile| (profile.id, profile.name))
            .collect()
    };
    let mut reports = Vec::new();
    for (profile_id, name) in due {
        match run_profile(
            library,
            root,
            profile_id,
            force_mass_delete,
            part_size,
            key,
            locale,
        ) {
            Ok(report) => reports.push(json!({
                "profile_id": profile_id,
                "name": name,
                "report": report
            })),
            Err(error) => {
                let description = localized_text(error.as_ref(), locale);
                reports.push(json!({
                    "profile_id": profile_id,
                    "name": name,
                    "status": "failed",
                    "error": description
                }));
            }
        }
    }
    Ok(json!({"status": "checked", "ran": reports}))
}

/// Parse and return a persisted plan as a JSON value for callers that already
/// hold a plan value (used by desktop status helpers).
pub fn plan_value(plan: &SyncPlan) -> Result<Value, Box<dyn Error>> {
    Ok(serde_json::to_value(plan)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tele_drive_core::SyncMode;

    #[test]
    fn auto_merge_uses_stored_base_and_falls_back_on_overlap() -> Result<(), Box<dyn Error>> {
        let directory = tempfile::tempdir()?;
        let root = directory.path().join("repository");
        let mut engine = Engine::open(&root)?;
        let profile = engine.save_sync_profile(
            None,
            &SyncProfileInput {
                name: "merge-profile".into(),
                local_root: directory
                    .path()
                    .join("source")
                    .to_string_lossy()
                    .into_owned(),
                destination_root: "/Backup/Docs".into(),
                mode: SyncMode::TwoWay,
                allow_delete: true,
                allow_mass_delete: true,
                interval_seconds: None,
                schedule_time: None,
                schedule_cron: None,
                include_patterns: Vec::new(),
                exclude_patterns: Vec::new(),
                enabled: true,
            },
        )?;
        let base = b"a\nb\nc\n";
        let base_sha = sha256_bytes(base);
        engine.store_sync_base_bytes(&base_sha, base)?;
        engine.record_sync_state(
            profile.id,
            "note.txt",
            &base_sha,
            &base_sha,
            "/Backup/Docs/note.txt",
        )?;
        drop(engine);
        let local_path = directory.path().join("local.txt");
        let remote_path = directory.path().join("remote.txt");
        let local = b"A\nb\nc\n";
        let remote = b"a\nb\nC\n";
        fs::write(&local_path, local)?;
        fs::write(&remote_path, remote)?;
        let merged = try_auto_merge_conflict(
            &root,
            profile.id,
            "note.txt",
            &local_path,
            &remote_path,
            &sha256_bytes(local),
            &sha256_bytes(remote),
        )?
        .ok_or("expected clean merge")?;
        assert_eq!(merged.bytes, b"A\nb\nC\n");
        assert_eq!(merged.sha256, sha256_bytes(b"A\nb\nC\n"));
        assert_eq!(merged.base_sha256, base_sha);
        assert_eq!(merged.strategy, "three_way_line_merge");

        let conflicting_local = b"X\nb\nc\n";
        let conflicting_remote = b"Y\nb\nc\n";
        fs::write(&local_path, conflicting_local)?;
        fs::write(&remote_path, conflicting_remote)?;
        let result = try_auto_merge_conflict(
            &root,
            profile.id,
            "note.txt",
            &local_path,
            &remote_path,
            &sha256_bytes(conflicting_local),
            &sha256_bytes(conflicting_remote),
        )?;
        assert!(result.is_none());
        Ok(())
    }

    #[test]
    fn auto_merge_uses_json_object_merge_for_structured_conflicts() -> Result<(), Box<dyn Error>> {
        let directory = tempfile::tempdir()?;
        let root = directory.path().join("repository");
        let mut engine = Engine::open(&root)?;
        let profile = engine.save_sync_profile(
            None,
            &SyncProfileInput {
                name: "json-merge-profile".into(),
                local_root: directory
                    .path()
                    .join("source")
                    .to_string_lossy()
                    .into_owned(),
                destination_root: "/Backup/Docs".into(),
                mode: SyncMode::TwoWay,
                allow_delete: true,
                allow_mass_delete: true,
                interval_seconds: None,
                schedule_time: None,
                schedule_cron: None,
                include_patterns: Vec::new(),
                exclude_patterns: Vec::new(),
                enabled: true,
            },
        )?;
        let base = br#"{"title":"doc","count":1,"nested":{"a":1,"b":2}}"#;
        let base_sha = sha256_bytes(base);
        engine.store_sync_base_bytes(&base_sha, base)?;
        engine.record_sync_state(
            profile.id,
            "config.json",
            &base_sha,
            &base_sha,
            "/Backup/Docs/config.json",
        )?;
        drop(engine);
        let local_path = directory.path().join("local.json");
        let remote_path = directory.path().join("remote.json");
        let local = br#"{"title":"local","count":1,"nested":{"a":10,"b":2}}"#;
        let remote = br#"{"title":"doc","count":2,"nested":{"a":1,"b":20}}"#;
        fs::write(&local_path, local)?;
        fs::write(&remote_path, remote)?;
        let merged = try_auto_merge_conflict(
            &root,
            profile.id,
            "config.json",
            &local_path,
            &remote_path,
            &sha256_bytes(local),
            &sha256_bytes(remote),
        )?
        .ok_or("expected clean JSON merge")?;
        assert_eq!(merged.strategy, "three_way_json_merge");
        let expected = br#"{"count":2,"nested":{"a":10,"b":20},"title":"local"}"#;
        assert_eq!(merged.bytes, expected);
        assert_eq!(merged.sha256, sha256_bytes(expected));
        assert_eq!(merged.base_sha256, base_sha);

        let conflict_local = br#"{"title":"local","count":1,"nested":{"a":10,"b":2}}"#;
        let conflict_remote = br#"{"title":"remote","count":2,"nested":{"a":1,"b":20}}"#;
        fs::write(&local_path, conflict_local)?;
        fs::write(&remote_path, conflict_remote)?;
        let result = try_auto_merge_conflict(
            &root,
            profile.id,
            "config.json",
            &local_path,
            &remote_path,
            &sha256_bytes(conflict_local),
            &sha256_bytes(conflict_remote),
        )?;
        assert!(result.is_none());
        Ok(())
    }
}
