use std::{error::Error as StdError, fs};

use tele_drive_core::{
    Engine, Error, RemoteVersion, SyncDiffAction, SyncDiffStatus, SyncMode, SyncProfileInput,
    SyncRunStatus,
};

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn remote_version(path: &str, content: &str) -> RemoteVersion {
    let digest = sha256_hex(content.as_bytes());
    RemoteVersion {
        path: path.into(),
        version: 1,
        chat_id: -100,
        message_id: 10,
        sha256: digest.clone(),
        content_sha256: digest,
        multipart: false,
        encrypted: false,
    }
}

fn profile(
    local_root: &std::path::Path,
    mode: SyncMode,
    allow_delete: bool,
    allow_mass_delete: bool,
) -> SyncProfileInput {
    SyncProfileInput {
        name: format!("test-{mode:?}-{allow_delete}-{allow_mass_delete}"),
        local_root: local_root.to_string_lossy().into_owned(),
        destination_root: "/Backup/Docs".into(),
        mode,
        allow_delete,
        allow_mass_delete,
        interval_seconds: None,
        schedule_time: None,
        schedule_cron: None,
        include_patterns: Vec::new(),
        exclude_patterns: Vec::new(),
        enabled: true,
    }
}

#[test]
fn sync_baseline_content_is_stored_for_unchanged_paths_and_verified()
-> Result<(), Box<dyn StdError>> {
    let directory = tempfile::tempdir()?;
    let root = directory.path().join("repository");
    let source = directory.path().join("source");
    fs::create_dir_all(&source)?;
    fs::write(source.join("note.txt"), b"base\ncontent\n")?;
    let base_sha = sha256_hex(b"base\ncontent\n");
    let mut engine = Engine::open(&root)?;
    engine.import_remote_index(
        &[],
        &[remote_version("/Backup/Docs/note.txt", "base\ncontent\n")],
    )?;
    let saved = engine.save_sync_profile(None, &profile(&source, SyncMode::TwoWay, true, true))?;
    let plan = engine.plan_sync(saved.id, false)?;
    assert_eq!(plan.run.conflicts, 0);
    assert_eq!(
        engine.load_sync_base(&base_sha)?,
        Some(b"base\ncontent\n".to_vec())
    );
    assert!(matches!(
        engine.load_sync_base("not-a-digest"),
        Err(Error::Invalid(_))
    ));
    assert!(matches!(
        engine.store_sync_base_bytes(&base_sha, b"wrong content"),
        Err(Error::Integrity(_))
    ));
    assert!(!engine.store_sync_base_bytes(&base_sha, b"base\ncontent\n")?);
    let extra = b"new base\n";
    let extra_sha = sha256_hex(extra);
    assert!(engine.store_sync_base_bytes(&extra_sha, extra)?);
    assert_eq!(engine.load_sync_base(&extra_sha)?, Some(extra.to_vec()));
    drop(engine);
    let reopened = Engine::open(&root)?;
    assert_eq!(
        reopened.load_sync_base(&base_sha)?,
        Some(b"base\ncontent\n".to_vec())
    );
    Ok(())
}

#[test]
fn daily_wall_clock_schedule_runs_once_after_local_time() -> Result<(), Box<dyn StdError>> {
    use tele_drive_core::{schedule_due_at, sync_profile_due};
    let offset = 8 * 3600_i64;
    let local_day = 20_000_i64 * 86_400;
    let at = |hour: i64, minute: i64| (local_day + hour * 3600 + minute * 60 - offset) as u64;
    assert!(!schedule_due_at("03:00", None, at(2, 59), offset));
    assert!(schedule_due_at("03:00", None, at(3, 0), offset));
    assert!(!schedule_due_at(
        "03:00",
        Some(at(3, 0)),
        at(23, 59),
        offset
    ));
    let next_day = at(3, 0) + 86_400;
    assert!(!schedule_due_at(
        "03:00",
        Some(at(3, 0)),
        next_day - 60,
        offset
    ));
    assert!(schedule_due_at("03:00", Some(at(3, 0)), next_day, offset));
    assert!(!schedule_due_at("24:00", None, at(12, 0), offset));
    assert!(!schedule_due_at("03:60", None, at(12, 0), offset));
    assert!(!schedule_due_at("3:00", None, at(12, 0), offset));

    let directory = tempfile::tempdir()?;
    let repository = directory.path().join("repository");
    let source = directory.path().join("source");
    fs::create_dir_all(&source)?;
    fs::write(source.join("file.txt"), b"schedule content")?;
    let mut engine = Engine::open(&repository)?;
    let mut input = profile(&source, SyncMode::Backup, false, false);
    input.interval_seconds = None;
    input.schedule_time = Some("3:00".into());
    assert!(matches!(
        engine.save_sync_profile(None, &input),
        Err(Error::Invalid(_))
    ));
    input.schedule_time = Some("03:05".into());
    let saved = engine.save_sync_profile(None, &input)?;
    assert_eq!(saved.schedule_time.as_deref(), Some("03:05"));
    assert_eq!(
        sync_profile_due(&saved, saved.created_at),
        schedule_due_at(
            "03:05",
            None,
            saved.created_at,
            i64::from(chrono::Local::now().offset().local_minus_utc()),
        )
    );
    // A midnight schedule is already reached today; after a run it is not
    // due again on the same local day.
    input.name = "midnight".into();
    input.schedule_time = Some("00:00".into());
    let midnight = engine.save_sync_profile(None, &input)?;
    assert!(sync_profile_due(&midnight, midnight.created_at));
    let plan = engine.plan_sync(midnight.id, false)?;
    assert!(plan.run.id > 0);
    let after_plan = engine.sync_profile(midnight.id)?;
    assert!(!sync_profile_due(&after_plan, after_plan.created_at + 10));
    Ok(())
}

#[test]
fn cron_schedules_validate_and_evaluate_local_time() -> Result<(), Box<dyn StdError>> {
    let at = |year: i32, month: u32, day: u32, hour: u32, minute: u32| {
        chrono::NaiveDate::from_ymd_opt(year, month, day)
            .and_then(|date| date.and_hms_opt(hour, minute, 0))
            .map(|date| date.and_utc().timestamp() as u64)
            .unwrap_or(0)
    };
    // 2026-01-05 is a Monday.
    let monday_0900 = at(2026, 1, 5, 9, 0);
    assert!(tele_drive_core::cron_due_at(
        "0 9 * * 1-5",
        None,
        monday_0900,
        0
    ));
    assert!(!tele_drive_core::cron_due_at(
        "0 9 * * 1-5",
        None,
        monday_0900 - 60,
        0
    ));
    assert!(tele_drive_core::cron_due_at(
        "0 9 * * 1-5",
        None,
        monday_0900 + 120,
        0
    ));
    // A run inside the same minute prevents running again until the next slot.
    assert!(!tele_drive_core::cron_due_at(
        "*/15 * * * *",
        Some(at(2026, 1, 5, 10, 0)),
        at(2026, 1, 5, 10, 7),
        0
    ));
    assert!(tele_drive_core::cron_due_at(
        "*/15 * * * *",
        Some(at(2026, 1, 5, 10, 0)),
        at(2026, 1, 5, 10, 15),
        0
    ));
    // Weekend days do not match weekday schedules when there is no history.
    assert!(!tele_drive_core::cron_due_at(
        "0 9 * * 1-5",
        None,
        at(2026, 1, 3, 10, 0),
        0
    ));
    // A previous run enables catch-up of a missed slot from the same/earlier day.
    assert!(tele_drive_core::cron_due_at(
        "0 9 * * 1-5",
        Some(at(2026, 1, 4, 9, 0)),
        at(2026, 1, 5, 10, 0),
        0
    ));
    // Day-of-month and day-of-week use standard cron OR semantics when both restricted.
    assert!(tele_drive_core::cron_due_at(
        "0 9 1 * 1",
        None,
        at(2026, 1, 5, 9, 0),
        0
    ));
    // Local offsets shift wall-clock evaluation.
    assert!(tele_drive_core::cron_due_at(
        "0 9 * * *",
        None,
        at(2026, 1, 5, 1, 0),
        8 * 3600
    ));
    // Invalid expressions are rejected when saving profiles.
    let directory = tempfile::tempdir()?;
    let repository = directory.path().join("repository");
    let source = directory.path().join("source");
    fs::create_dir_all(&source)?;
    let mut engine = Engine::open(&repository)?;
    let mut input = profile(&source, SyncMode::Backup, false, false);
    for invalid in [
        "0 9 * *",
        "60 9 * * *",
        "0 9 * * 8",
        "*/0 * * * *",
        "a b c d e",
    ] {
        input.schedule_cron = Some(invalid.into());
        assert!(matches!(
            engine.save_sync_profile(None, &input),
            Err(Error::Invalid(_))
        ));
    }
    input.schedule_cron = Some("  0   9 * * 1-5 ".into());
    let saved = engine.save_sync_profile(None, &input)?;
    assert_eq!(saved.schedule_cron.as_deref(), Some("0 9 * * 1-5"));
    Ok(())
}

#[test]
fn sync_filter_patterns_select_local_and_remote_paths() -> Result<(), Box<dyn StdError>> {
    let directory = tempfile::tempdir()?;
    let root = directory.path().join("repository");
    let source = directory.path().join("source");
    fs::create_dir_all(source.join("docs"))?;
    fs::create_dir_all(source.join("logs"))?;
    fs::write(source.join("keep.txt"), b"keep")?;
    fs::write(source.join("skip.tmp"), b"skip")?;
    fs::write(source.join("docs/readme.md"), b"readme")?;
    fs::write(source.join("docs/draft.txt"), b"draft")?;
    fs::write(source.join("logs/app.log"), b"log")?;
    let mut engine = Engine::open(&root)?;
    engine.import_remote_index(
        &[],
        &[
            remote_version("/Backup/Docs/keep.txt", "keep"),
            remote_version("/Backup/Docs/remote-only.tmp", "remote tmp"),
            remote_version("/Backup/Docs/remote-keep.txt", "remote keep"),
        ],
    )?;
    let mut input = profile(&source, SyncMode::Backup, false, false);
    input.include_patterns = vec!["*.txt".into(), "docs/**".into()];
    input.exclude_patterns = vec!["*.tmp".into(), "docs/draft.*".into()];
    let saved = engine.save_sync_profile(None, &input)?;
    assert_eq!(
        saved.include_patterns,
        vec!["*.txt".to_string(), "docs/**".to_string()]
    );
    let plan = engine.plan_sync(saved.id, false)?;
    let mut uploaded: Vec<&str> = plan
        .entries
        .iter()
        .filter(|entry| entry.action == SyncDiffAction::Upload)
        .map(|entry| entry.relative_path.as_str())
        .collect();
    uploaded.sort();
    assert_eq!(uploaded, vec!["docs/readme.md"]);
    // Mirror mode must not delete excluded remote files.
    input.name = "mirror-filtered".into();
    input.mode = SyncMode::Mirror;
    input.allow_delete = true;
    input.allow_mass_delete = true;
    let mirror = engine.save_sync_profile(None, &input)?;
    let plan = engine.plan_sync(mirror.id, false)?;
    assert!(
        plan.entries
            .iter()
            .all(|entry| entry.relative_path != "remote-only.tmp")
    );
    assert!(plan.entries.iter().any(|entry| {
        entry.action == SyncDiffAction::DeleteRemote && entry.relative_path == "remote-keep.txt"
    }));
    // Invalid patterns are rejected.
    input.name = "invalid-filter".into();
    input.include_patterns = vec!["   ".into()];
    assert!(matches!(
        engine.save_sync_profile(None, &input),
        Err(Error::Invalid(_))
    ));
    Ok(())
}

#[test]
fn backup_uploads_new_and_changed_files_and_records_baseline() -> Result<(), Box<dyn StdError>> {
    let directory = tempfile::tempdir()?;
    let root = directory.path().join("repository");
    let source = directory.path().join("source");
    fs::create_dir_all(&source)?;
    fs::write(source.join("same.txt"), b"same content")?;
    fs::write(source.join("new.txt"), b"new content")?;
    let mut engine = Engine::open(&root)?;
    engine.import_remote_index(
        &[],
        &[
            remote_version("/Backup/Docs/same.txt", "same content"),
            remote_version("/Backup/Docs/remote-only.txt", "remote only"),
        ],
    )?;
    let saved =
        engine.save_sync_profile(None, &profile(&source, SyncMode::Backup, false, false))?;
    let plan = engine.plan_sync(saved.id, false)?;
    assert_eq!(plan.run.status, SyncRunStatus::Planned);
    assert_eq!(plan.run.local_files, 2);
    assert_eq!(plan.run.remote_files, 2);
    assert_eq!(plan.run.uploads, 1);
    assert_eq!(plan.run.downloads, 0);
    assert_eq!(plan.run.deletes_remote, 0);
    assert_eq!(plan.entries.len(), 1);
    assert_eq!(plan.entries[0].action, SyncDiffAction::Upload);
    assert_eq!(plan.entries[0].relative_path, "new.txt");
    assert_eq!(
        plan.entries[0].remote_path.as_deref(),
        Some("/Backup/Docs/new.txt")
    );
    // Equal local/remote content establishes baseline state without a diff entry.
    let states = engine.sync_states(saved.id)?;
    assert_eq!(states.len(), 1);
    assert_eq!(states[0].relative_path, "same.txt");
    assert_eq!(states[0].remote_path, "/Backup/Docs/same.txt");

    // Changing the local file after planning is observed on the next plan.
    fs::write(source.join("same.txt"), b"changed local")?;
    let plan = engine.plan_sync(saved.id, false)?;
    assert_eq!(plan.run.uploads, 2);
    assert!(
        plan.entries
            .iter()
            .any(|entry| entry.action == SyncDiffAction::Upload
                && entry.relative_path == "same.txt"
                && entry.reason == "local_changed")
    );

    // Running state helpers update the persisted run and profile.
    let run = engine.start_sync_run(plan.run.id)?;
    assert_eq!(run.status, SyncRunStatus::Running);
    assert!(engine.start_sync_run(plan.run.id).is_err());
    for entry in &plan.entries {
        engine.update_sync_diff(entry.id, SyncDiffStatus::Done, None)?;
        engine.record_sync_state(
            saved.id,
            &entry.relative_path,
            entry.local_sha256.as_deref().ok_or("missing local sha")?,
            entry.local_sha256.as_deref().ok_or("missing local sha")?,
            entry.remote_path.as_deref().ok_or("missing remote path")?,
        )?;
    }
    let run = engine.finish_sync_run(plan.run.id)?;
    assert_eq!(run.status, SyncRunStatus::Completed);
    assert_eq!(
        engine.sync_profile(saved.id)?.last_status.as_deref(),
        Some("completed")
    );
    Ok(())
}

#[test]
fn mirror_deletion_requires_permission_and_mass_delete_confirmation()
-> Result<(), Box<dyn StdError>> {
    let directory = tempfile::tempdir()?;
    let root = directory.path().join("repository");
    let source = directory.path().join("source");
    fs::create_dir_all(&source)?;
    fs::write(source.join("keep.txt"), b"keep")?;
    let mut engine = Engine::open(&root)?;
    engine.import_remote_index(
        &[],
        &[
            remote_version("/Backup/Docs/keep.txt", "keep"),
            remote_version("/Backup/Docs/extra.txt", "extra"),
        ],
    )?;
    let saved =
        engine.save_sync_profile(None, &profile(&source, SyncMode::Mirror, false, false))?;
    let plan = engine.plan_sync(saved.id, false)?;
    assert_eq!(plan.run.status, SyncRunStatus::Planned);
    assert_eq!(plan.run.deletes_remote, 0);
    assert!(
        plan.entries
            .iter()
            .any(|entry| entry.action == SyncDiffAction::Skip && entry.reason == "delete_disabled")
    );

    let mut input = profile(&source, SyncMode::Mirror, true, false);
    input.name = "mirror-delete".into();
    let delete_profile = engine.save_sync_profile(None, &input)?;
    let plan = engine.plan_sync(delete_profile.id, false)?;
    // One of two remote files deleted is 50% and triggers the mass-delete gate.
    assert_eq!(plan.run.status, SyncRunStatus::NeedsConfirmation);
    assert_eq!(plan.run.deletes_remote, 1);
    assert!(matches!(
        engine.start_sync_run(plan.run.id),
        Err(Error::Invalid(_))
    ));
    assert_eq!(engine.sync_run_diffs(plan.run.id)?.len(), 1);
    let forced = engine.plan_sync(delete_profile.id, true)?;
    assert_eq!(forced.run.status, SyncRunStatus::Planned);
    assert_eq!(forced.entries[0].action, SyncDiffAction::DeleteRemote);
    let run = engine.start_sync_run(forced.run.id)?;
    assert_eq!(run.status, SyncRunStatus::Running);
    engine.update_sync_diff(forced.entries[0].id, SyncDiffStatus::Done, None)?;
    assert_eq!(
        engine.finish_sync_run(forced.run.id)?.status,
        SyncRunStatus::Completed
    );

    // A missing source root fails planning and produces no new run/deletes.
    let runs_before = engine.sync_runs(Some(delete_profile.id))?.len();
    fs::remove_dir_all(&source)?;
    assert!(matches!(
        engine.plan_sync(delete_profile.id, true),
        Err(Error::NotFound(_))
    ));
    assert_eq!(
        engine.sync_runs(Some(delete_profile.id))?.len(),
        runs_before
    );
    Ok(())
}

#[test]
fn two_way_plan_handles_upload_download_conflict_and_deletions() -> Result<(), Box<dyn StdError>> {
    let directory = tempfile::tempdir()?;
    let root = directory.path().join("repository");
    let source = directory.path().join("source");
    fs::create_dir_all(&source)?;
    fs::write(source.join("local-changed.txt"), b"local new")?;
    fs::write(source.join("remote-changed.txt"), b"local old")?;
    fs::write(source.join("both-changed.txt"), b"local changed")?;
    fs::write(source.join("local-deleted.txt"), b"local keeps")?;
    fs::write(source.join("local-modified.txt"), b"local modified")?;
    let mut engine = Engine::open(&root)?;
    engine.import_remote_index(
        &[],
        &[
            remote_version("/Backup/Docs/local-changed.txt", "local old"),
            remote_version("/Backup/Docs/remote-changed.txt", "remote new"),
            remote_version("/Backup/Docs/both-changed.txt", "remote changed"),
            remote_version("/Backup/Docs/remote-deleted.txt", "remote old"),
        ],
    )?;
    let mut input = profile(&source, SyncMode::TwoWay, true, true);
    input.name = "two-way".into();
    let saved = engine.save_sync_profile(None, &input)?;
    // Baseline: local-changed local old -> remote old; remote-changed local old -> remote old;
    // both-changed old/old; local-deleted baseline had remote; remote-deleted baseline had local.
    engine.record_sync_state(
        saved.id,
        "local-changed.txt",
        &sha256_hex(b"local old"),
        &sha256_hex(b"local old"),
        "/Backup/Docs/local-changed.txt",
    )?;
    engine.record_sync_state(
        saved.id,
        "remote-changed.txt",
        &sha256_hex(b"local old"),
        &sha256_hex(b"local old"),
        "/Backup/Docs/remote-changed.txt",
    )?;
    engine.record_sync_state(
        saved.id,
        "both-changed.txt",
        &sha256_hex(b"both old"),
        &sha256_hex(b"both old"),
        "/Backup/Docs/both-changed.txt",
    )?;
    engine.record_sync_state(
        saved.id,
        "local-deleted.txt",
        &sha256_hex(b"local keeps"),
        &sha256_hex(b"remote old"),
        "/Backup/Docs/local-deleted.txt",
    )?;
    engine.record_sync_state(
        saved.id,
        "remote-deleted.txt",
        &sha256_hex(b"local old"),
        &sha256_hex(b"remote old"),
        "/Backup/Docs/remote-deleted.txt",
    )?;
    engine.record_sync_state(
        saved.id,
        "local-modified.txt",
        &sha256_hex(b"local old"),
        &sha256_hex(b"remote old"),
        "/Backup/Docs/local-modified.txt",
    )?;
    let plan = engine.plan_sync(saved.id, false)?;
    let find = |path: &str| {
        plan.entries
            .iter()
            .find(|entry| entry.relative_path == path)
            .ok_or_else(|| format!("missing entry {path}"))
    };
    assert_eq!(find("local-changed.txt")?.action, SyncDiffAction::Upload);
    assert_eq!(find("remote-changed.txt")?.action, SyncDiffAction::Download);
    assert_eq!(find("both-changed.txt")?.action, SyncDiffAction::Conflict);
    assert_eq!(find("both-changed.txt")?.status, SyncDiffStatus::Planned);
    assert_eq!(
        find("local-deleted.txt")?.action,
        SyncDiffAction::DeleteLocal
    );
    assert_eq!(find("local-modified.txt")?.action, SyncDiffAction::Upload);
    assert_eq!(
        find("local-modified.txt")?.reason,
        "local_modified_remote_deleted"
    );
    assert_eq!(
        find("remote-deleted.txt")?.action,
        SyncDiffAction::DeleteRemote
    );
    assert_eq!(plan.run.conflicts, 1);
    assert_eq!(plan.run.uploads, 2);
    assert_eq!(plan.run.downloads, 1);
    assert_eq!(plan.run.deletes_remote, 1);
    assert_eq!(plan.run.deletes_local, 1);
    Ok(())
}

#[test]
fn two_way_skips_deletions_without_permission_and_rejects_repo_source()
-> Result<(), Box<dyn StdError>> {
    let directory = tempfile::tempdir()?;
    let root = directory.path().join("repository");
    let source = directory.path().join("source");
    fs::create_dir_all(&source)?;
    let mut engine = Engine::open(&root)?;
    engine.import_remote_index(
        &[],
        &[remote_version("/Backup/Docs/remote-only.txt", "remote")],
    )?;
    let mut input = profile(&source, SyncMode::TwoWay, false, false);
    input.name = "two-way-safe".into();
    let saved = engine.save_sync_profile(None, &input)?;
    engine.record_sync_state(
        saved.id,
        "remote-only.txt",
        &sha256_hex(b"local old"),
        &sha256_hex(b"remote"),
        "/Backup/Docs/remote-only.txt",
    )?;
    let plan = engine.plan_sync(saved.id, false)?;
    assert_eq!(plan.run.deletes_remote, 0);
    assert_eq!(plan.entries[0].action, SyncDiffAction::Skip);
    assert_eq!(plan.entries[0].reason, "local_deleted_delete_disabled");

    let mut inside = profile(&root, SyncMode::Backup, false, false);
    inside.name = "inside-repo".into();
    let inside_profile = engine.save_sync_profile(None, &inside)?;
    assert!(matches!(
        engine.plan_sync(inside_profile.id, false),
        Err(Error::Invalid(_))
    ));
    Ok(())
}

#[test]
fn conflict_resolution_persists_and_new_preview_supersedes_old_plan()
-> Result<(), Box<dyn StdError>> {
    let directory = tempfile::tempdir()?;
    let root = directory.path().join("repository");
    let source = directory.path().join("source");
    fs::create_dir_all(&source)?;
    fs::write(source.join("both.txt"), b"local changed")?;
    let mut engine = Engine::open(&root)?;
    engine.import_remote_index(
        &[],
        &[remote_version("/Backup/Docs/both.txt", "remote changed")],
    )?;
    let mut input = profile(&source, SyncMode::TwoWay, true, true);
    input.name = "conflict-center".into();
    let saved = engine.save_sync_profile(None, &input)?;
    engine.record_sync_state(
        saved.id,
        "both.txt",
        &sha256_hex(b"baseline"),
        &sha256_hex(b"baseline"),
        "/Backup/Docs/both.txt",
    )?;
    let first = engine.plan_sync(saved.id, false)?;
    assert_eq!(first.entries.len(), 1);
    assert_eq!(first.entries[0].action, SyncDiffAction::Conflict);
    assert_eq!(engine.sync_conflict_resolution(saved.id, "both.txt")?, None);
    engine.set_sync_conflict_resolution(
        saved.id,
        "both.txt",
        Some(tele_drive_core::SyncConflictResolution::KeepLocal),
    )?;
    assert_eq!(
        engine.sync_conflict_resolution(saved.id, "BOTH.TXT")?,
        Some(tele_drive_core::SyncConflictResolution::KeepLocal)
    );
    let stored = engine.sync_conflict_resolutions(saved.id)?;
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0].relative_path, "both.txt");
    assert_eq!(
        stored[0].resolution,
        tele_drive_core::SyncConflictResolution::KeepLocal
    );
    // A stored resolution never rewrites the plan silently; the conflict entry
    // stays visible and the chosen resolution is applied only when executed.
    let second = engine.plan_sync(saved.id, false)?;
    assert_eq!(second.entries.len(), 1);
    assert_eq!(second.entries[0].action, SyncDiffAction::Conflict);
    assert_eq!(
        engine.sync_run(first.run.id)?.status,
        SyncRunStatus::Cancelled
    );
    engine.set_sync_conflict_resolution(saved.id, "both.txt", None)?;
    assert!(engine.sync_conflict_resolutions(saved.id)?.is_empty());
    assert_eq!(engine.sync_conflict_resolution(saved.id, "both.txt")?, None);
    Ok(())
}
