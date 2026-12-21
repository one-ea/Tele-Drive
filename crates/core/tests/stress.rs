use std::{error::Error as StdError, fs};

use tele_drive_core::{
    Engine, MaintenancePolicy, RemoteVersion, StagingState, SyncMode, SyncProfileInput,
    SyncRunStatus,
};

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[test]
fn many_staged_and_trashed_entries_maintain_under_budget_without_losing_pending_work()
-> Result<(), Box<dyn StdError>> {
    let directory = tempfile::tempdir()?;
    let root = directory.path().join("repository");
    let mut engine = Engine::open(&root)?;
    let mut expected_pending = 0_u64;
    let mut expected_failed = 0_u64;
    let mut expected_dirty = 0_u64;
    for index in 0..120_u32 {
        let path = format!("/Docs/file-{index:03}.txt");
        let content = format!("payload-{index:03}-{}", "x".repeat(48));
        engine.write_staged(&path, 0, content.as_bytes())?;
        match index % 4 {
            0 => {
                let flushed = engine.flush_staged(&path)?;
                let digest = flushed.sha256.ok_or("missing digest")?;
                engine.mark_staged_uploaded(&path, &digest)?;
            }
            1 => {
                engine.flush_staged(&path)?;
                expected_pending += 1;
            }
            2 => {
                let flushed = engine.flush_staged(&path)?;
                let digest = flushed.sha256.ok_or("missing digest")?;
                engine.mark_staged_uploading(&path)?;
                engine.mark_staged_failed(&path, &digest)?;
                expected_failed += 1;
            }
            _ => {
                assert_eq!(
                    engine.staged_file(&path)?.ok_or("missing")?.state,
                    StagingState::Dirty
                );
                expected_dirty += 1;
            }
        }
        if index % 6 == 0 {
            engine.delete_writable(&path)?;
            if index % 4 == 0 {
                // Deleted uploaded entries live in trash, not active staging.
            } else if index % 4 == 1 {
                expected_pending -= 1;
            } else if index % 4 == 2 {
                expected_failed -= 1;
            } else {
                expected_dirty -= 1;
            }
        }
    }
    for index in 0..50_u32 {
        fs::write(
            root.join("staging").join(format!("9000{index}.bin")),
            b"orphan",
        )?;
    }
    let report = engine.maintain(&MaintenancePolicy {
        upload_staging_budget_bytes: Some(128),
        trash_max_bytes: Some(256),
        ..MaintenancePolicy::default()
    })?;
    assert_eq!(report.status, "maintained");
    assert!(report.orphan_staging_files >= 50);
    assert_eq!(report.orphan_staging_bytes, 50 * 6);
    let workspace = engine.workspace()?;
    let pending = workspace
        .iter()
        .filter(|entry| entry.state == StagingState::Pending)
        .count() as u64;
    let failed = workspace
        .iter()
        .filter(|entry| entry.state == StagingState::Failed)
        .count() as u64;
    let dirty = workspace
        .iter()
        .filter(|entry| entry.state == StagingState::Dirty)
        .count() as u64;
    let uploaded: Vec<_> = workspace
        .iter()
        .filter(|entry| entry.state == StagingState::Uploaded)
        .collect();
    assert_eq!(pending, expected_pending);
    assert_eq!(failed, expected_failed);
    assert_eq!(dirty, expected_dirty);
    assert!(uploaded.iter().map(|entry| entry.size).sum::<u64>() <= 128);
    let trash = engine.trash()?;
    assert!(trash.iter().map(|entry| entry.size).sum::<u64>() <= 256);
    // Reopening the repository still sees consistent state after bulk cleanup.
    drop(engine);
    let engine = Engine::open(&root)?;
    assert_eq!(engine.workspace()?.len(), workspace.len());
    Ok(())
}

#[test]
fn many_file_sync_plan_counts_uploads_deletes_and_requires_bulk_delete_confirmation()
-> Result<(), Box<dyn StdError>> {
    let directory = tempfile::tempdir()?;
    let root = directory.path().join("repository");
    let source = directory.path().join("source");
    for index in 0..150_u32 {
        let folder = source.join(format!("dir{}", index % 5));
        fs::create_dir_all(&folder)?;
        fs::write(
            folder.join(format!("file-{index:03}.txt")),
            format!("local-content-{index:03}"),
        )?;
    }
    let mut engine = Engine::open(&root)?;
    let mut versions = Vec::new();
    for index in 0..80_u32 {
        let path = format!("/Backup/Many/dir{}/file-{index:03}.txt", index % 5);
        let content = format!("local-content-{index:03}");
        let digest = sha256_hex(content.as_bytes());
        versions.push(RemoteVersion {
            path,
            version: 1,
            chat_id: -100,
            message_id: 1000 + i64::from(index),
            sha256: digest.clone(),
            content_sha256: digest,
            multipart: false,
            encrypted: false,
        });
    }
    for index in 0..20_u32 {
        let path = format!("/Backup/Many/extra-{index:02}.txt");
        let content = format!("remote-extra-{index:02}");
        let digest = sha256_hex(content.as_bytes());
        versions.push(RemoteVersion {
            path,
            version: 1,
            chat_id: -100,
            message_id: 2000 + i64::from(index),
            sha256: digest.clone(),
            content_sha256: digest,
            multipart: false,
            encrypted: false,
        });
    }
    engine.import_remote_index(&[], &versions)?;
    let profile = engine.save_sync_profile(
        None,
        &SyncProfileInput {
            name: "stress-mirror".into(),
            local_root: source.to_string_lossy().into_owned(),
            destination_root: "/Backup/Many".into(),
            mode: SyncMode::Mirror,
            allow_delete: true,
            allow_mass_delete: false,
            interval_seconds: None,
            schedule_time: None,
            schedule_cron: None,
            include_patterns: Vec::new(),
            exclude_patterns: Vec::new(),
            enabled: true,
        },
    )?;
    let plan = engine.plan_sync(profile.id, false)?;
    assert_eq!(plan.run.status, SyncRunStatus::NeedsConfirmation);
    assert_eq!(plan.run.local_files, 150);
    assert_eq!(plan.run.remote_files, 100);
    assert_eq!(plan.run.uploads, 70);
    assert_eq!(plan.run.deletes_remote, 20);
    assert_eq!(plan.entries.len(), 90);
    assert!(plan.entries.iter().all(|entry| entry.remote_path.is_some()));
    let forced = engine.plan_sync(profile.id, true)?;
    assert_eq!(forced.run.status, SyncRunStatus::Planned);
    assert_eq!(forced.entries.len(), 90);
    Ok(())
}
