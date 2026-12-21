use std::{error::Error as StdError, fs};

use tele_drive_core::{
    BackupAuditScheduleInput, Engine, Error, RemoteVersion, SyncDiffAction, SyncMode,
    SyncProfileInput, SyncSnapshotWatchInput, TombstoneSide,
};

fn digest(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn profile(root: &std::path::Path, name: &str) -> SyncProfileInput {
    SyncProfileInput {
        name: name.into(),
        local_root: root.to_string_lossy().into_owned(),
        destination_root: "/Backup/Docs".into(),
        mode: SyncMode::TwoWay,
        allow_delete: true,
        allow_mass_delete: true,
        interval_seconds: None,
        schedule_time: None,
        schedule_cron: None,
        include_patterns: Vec::new(),
        exclude_patterns: Vec::new(),
        enabled: false,
    }
}

#[test]
fn tombstones_prevent_old_deletions_from_being_resurrected_and_cursors_persist()
-> Result<(), Box<dyn StdError>> {
    let directory = tempfile::tempdir()?;
    let repository = directory.path().join("repository");
    let source = directory.path().join("source");
    fs::create_dir_all(&source)?;
    fs::write(source.join("deleted-remotely.txt"), b"old remote content")?;
    let mut engine = Engine::open(&repository)?;
    let saved = engine.save_sync_profile(None, &profile(&source, "tombstones-local"))?;
    let planned = engine.plan_sync(saved.id, false)?;
    let content_sha = digest(b"old remote content");
    engine.record_sync_tombstone(
        saved.id,
        "deleted-remotely.txt",
        Some("/Backup/Docs/deleted-remotely.txt"),
        TombstoneSide::Remote,
        Some(&content_sha),
        planned.run.id,
        "remote_deleted",
    )?;
    let planned_again = engine.plan_sync(saved.id, false)?;
    assert_eq!(planned_again.entries.len(), 1);
    assert_eq!(planned_again.entries[0].action, SyncDiffAction::Skip);
    assert_eq!(planned_again.entries[0].reason, "remote_tombstone");
    assert_eq!(planned_again.run.uploads, 0);
    assert_eq!(planned_again.run.downloads, 0);
    assert_eq!(engine.sync_tombstones(saved.id)?.len(), 1);

    let cursor = engine.set_sync_cursor(
        saved.id,
        &planned.run.id.to_string(),
        "remote-snapshot-1",
        planned.run.id,
    )?;
    assert_eq!(cursor.profile_id, saved.id);
    assert_eq!(cursor.remote_cursor, "remote-snapshot-1");
    drop(engine);
    let engine = Engine::open(&repository)?;
    let cursor = engine.sync_cursor(saved.id)?.ok_or("missing cursor")?;
    assert_eq!(cursor.local_cursor, planned.run.id.to_string());
    assert_eq!(
        engine.sync_tombstones(saved.id)?[0].side,
        TombstoneSide::Remote
    );
    Ok(())
}

#[test]
fn local_tombstone_prevents_remote_only_content_from_returning() -> Result<(), Box<dyn StdError>> {
    let directory = tempfile::tempdir()?;
    let repository = directory.path().join("repository");
    let source = directory.path().join("source");
    fs::create_dir_all(&source)?;
    let mut engine = Engine::open(&repository)?;
    engine.import_remote_index(
        &[],
        &[RemoteVersion {
            path: "/Backup/Docs/deleted-locally.txt".into(),
            version: 1,
            chat_id: -100,
            message_id: 10,
            sha256: digest(b"remote content"),
            content_sha256: digest(b"remote content"),
            multipart: false,
            encrypted: false,
        }],
    )?;
    let saved = engine.save_sync_profile(None, &profile(&source, "tombstones-remote"))?;
    let planned = engine.plan_sync(saved.id, false)?;
    let remote_sha = digest(b"remote content");
    engine.record_sync_tombstone(
        saved.id,
        "deleted-locally.txt",
        Some("/Backup/Docs/deleted-locally.txt"),
        TombstoneSide::Local,
        Some(&remote_sha),
        planned.run.id,
        "local_deleted",
    )?;
    let planned_again = engine.plan_sync(saved.id, false)?;
    assert_eq!(planned_again.entries.len(), 1);
    assert_eq!(planned_again.entries[0].action, SyncDiffAction::Skip);
    assert_eq!(planned_again.entries[0].reason, "local_tombstone");
    assert_eq!(planned_again.run.downloads, 0);
    assert_eq!(planned_again.run.deletes_remote, 0);
    Ok(())
}

#[test]
fn remote_history_retention_keeps_newest_versions_per_path() -> Result<(), Box<dyn StdError>> {
    let directory = tempfile::tempdir()?;
    let repository = directory.path().join("repository");
    let mut engine = Engine::open(&repository)?;
    let mut versions = Vec::new();
    for version in 1..=5_u64 {
        versions.push(RemoteVersion {
            path: "/Docs/history.bin".into(),
            version,
            chat_id: -100,
            message_id: 10 + version as i64,
            sha256: digest(format!("history-{version}").as_bytes()),
            content_sha256: digest(format!("history-{version}").as_bytes()),
            multipart: false,
            encrypted: false,
        });
    }
    for version in 1..=2_u64 {
        versions.push(RemoteVersion {
            path: "/Docs/other.bin".into(),
            version,
            chat_id: -100,
            message_id: 100 + version as i64,
            sha256: digest(format!("other-{version}").as_bytes()),
            content_sha256: digest(format!("other-{version}").as_bytes()),
            multipart: false,
            encrypted: false,
        });
    }
    engine.import_remote_index(&[], &versions)?;
    assert!(matches!(
        engine.prune_remote_history(0),
        Err(Error::Invalid(_))
    ));
    let removed = engine.prune_remote_history(2)?;
    assert_eq!(removed, 3);
    let remaining = engine.remote_versions()?;
    let history: Vec<_> = remaining
        .iter()
        .filter(|entry| entry.path == "/Docs/history.bin")
        .map(|entry| entry.version)
        .collect();
    assert_eq!(history, vec![4, 5]);
    let other: Vec<_> = remaining
        .iter()
        .filter(|entry| entry.path == "/Docs/other.bin")
        .map(|entry| entry.version)
        .collect();
    assert_eq!(other, vec![1, 2]);
    let latest = engine.latest_remote_versions()?;
    assert_eq!(
        latest
            .iter()
            .find(|entry| entry.path == "/Docs/history.bin")
            .ok_or("missing latest")?
            .version,
        5
    );
    Ok(())
}

#[test]
fn sync_snapshot_roundtrips_metadata_and_rejects_profile_identity_conflicts()
-> Result<(), Box<dyn StdError>> {
    let directory = tempfile::tempdir()?;
    let source = directory.path().join("source");
    let source_two = directory.path().join("source-two");
    fs::create_dir_all(&source)?;
    fs::create_dir_all(&source_two)?;
    fs::write(source.join("kept.txt"), b"snapshot content")?;
    let repository = directory.path().join("repository");
    let snapshot_path = directory.path().join("sync-snapshot.json");
    let profile_id;
    {
        let mut engine = Engine::open(&repository)?;
        profile_id = engine
            .save_sync_profile(None, &profile(&source, "snapshot-profile"))?
            .id;
        let plan = engine.plan_sync(profile_id, false)?;
        let digest = digest(b"snapshot content");
        engine.record_sync_state(
            profile_id,
            "kept.txt",
            &digest,
            &digest,
            "/Backup/Docs/kept.txt",
        )?;
        engine.record_sync_tombstone(
            profile_id,
            "removed.txt",
            Some("/Backup/Docs/removed.txt"),
            TombstoneSide::Local,
            Some(&digest),
            plan.run.id,
            "offline_delete",
        )?;
        engine.set_sync_cursor(profile_id, "local-42", "remote-42", plan.run.id)?;
        let snapshot = engine.export_sync_snapshot(&snapshot_path)?;
        assert_eq!(snapshot.format, "tele-drive-sync-snapshot");
        assert_eq!(snapshot.profiles.len(), 1);
        assert_eq!(snapshot.states.len(), 1);
        assert_eq!(snapshot.tombstones.len(), 1);
        assert_eq!(snapshot.cursors.len(), 1);
        assert!(!snapshot.events.is_empty());
        let event_keys: Vec<_> = snapshot
            .events
            .iter()
            .map(|event| event.event_key.clone())
            .collect();
        assert!(event_keys.iter().all(|key| key.len() == 32));
    }
    let restored_root = directory.path().join("restored");
    {
        let mut engine = Engine::open(&restored_root)?;
        let snapshot = engine.import_sync_snapshot(&snapshot_path)?;
        assert_eq!(snapshot.profiles[0].input.name, "snapshot-profile");
        let restored_profile = engine.sync_profiles()?.pop().ok_or("profile missing")?;
        assert_eq!(engine.sync_states(restored_profile.id)?.len(), 1);
        assert_eq!(engine.sync_tombstones(restored_profile.id)?.len(), 1);
        assert_eq!(
            engine
                .sync_cursor(restored_profile.id)?
                .ok_or("cursor missing")?
                .remote_cursor,
            "remote-42"
        );
        let events = engine.sync_events(restored_profile.id, 0)?;
        assert!(!events.is_empty());
        let imported_keys: std::collections::BTreeSet<_> =
            events.iter().map(|event| event.event_key.clone()).collect();
        // Importing the same snapshot is idempotent, including event identity.
        engine.import_sync_snapshot(&snapshot_path)?;
        assert_eq!(engine.sync_profiles()?.len(), 1);
        assert_eq!(engine.sync_tombstones(restored_profile.id)?.len(), 1);
        let after = engine.sync_events(restored_profile.id, 0)?;
        assert_eq!(after.len(), events.len());
        assert_eq!(
            after
                .iter()
                .map(|event| event.event_key.clone())
                .collect::<std::collections::BTreeSet<_>>(),
            imported_keys
        );
    }
    let override_root = directory.path().join("override-root");
    fs::create_dir_all(&override_root)?;
    let override_repository = directory.path().join("override-repository");
    {
        let mut engine = Engine::open(&override_repository)?;
        engine.import_sync_snapshot_with_local_root(&snapshot_path, Some(&override_root))?;
        let profile = engine.sync_profiles()?.pop().ok_or("profile missing")?;
        assert_eq!(
            profile.local_root,
            override_root.canonicalize()?.to_string_lossy()
        );
    }
    let conflicting_root = directory.path().join("conflicting");
    {
        let mut engine = Engine::open(&conflicting_root)?;
        let mut conflicting = profile(&source_two, "snapshot-profile");
        conflicting.destination_root = "/OtherDestination".into();
        engine.save_sync_profile(None, &conflicting)?;
        assert!(matches!(
            engine.import_sync_snapshot(&snapshot_path),
            Err(Error::Conflict(_))
        ));
    }
    Ok(())
}

#[test]
fn sync_version_vectors_track_causal_merges_and_reject_invalid_replicas()
-> Result<(), Box<dyn StdError>> {
    let directory = tempfile::tempdir()?;
    let source = directory.path().join("source");
    fs::create_dir_all(&source)?;
    let repository_a = directory.path().join("repository-a");
    let repository_b = directory.path().join("repository-b");
    let snapshot_a1 = directory.path().join("snapshot-a1.json");
    let snapshot_b1 = directory.path().join("snapshot-b1.json");
    let replica_a;
    let profile_a_id;
    {
        let mut engine = Engine::open(&repository_a)?;
        profile_a_id = engine
            .save_sync_profile(None, &profile(&source, "vector-profile"))?
            .id;
        let run = engine.plan_sync(profile_a_id, false)?.run.id;
        engine.set_sync_cursor(profile_a_id, "a-1", "remote-a-1", run)?;
        replica_a = engine.sync_replica_id()?;
        assert_eq!(replica_a.len(), 32);
        assert!(replica_a.bytes().all(|byte| byte.is_ascii_hexdigit()));
        let vector = engine.sync_version_vector(profile_a_id)?;
        assert_eq!(vector.get(&replica_a), Some(&1));
        let snapshot = engine.export_sync_snapshot(&snapshot_a1)?;
        assert_eq!(
            snapshot
                .version_vectors
                .iter()
                .find(|vector| vector.replica_id == replica_a)
                .map(|vector| vector.counter),
            Some(1)
        );
    }
    let replica_b;
    {
        let mut engine = Engine::open(&repository_b)?;
        engine.import_sync_snapshot(&snapshot_a1)?;
        replica_b = engine.sync_replica_id()?;
        assert_ne!(replica_a, replica_b);
        let profile_b = engine.sync_profiles()?.pop().ok_or("profile missing")?;
        let vector = engine.sync_version_vector(profile_b.id)?;
        assert_eq!(vector.get(&replica_a), Some(&1));
        assert_eq!(vector.get(&replica_b), Some(&1));
        let events = engine.sync_events(profile_b.id, 0)?;
        let merge_event = events
            .iter()
            .find(|event| event.kind == "version_vector_merge")
            .ok_or("version vector merge event missing")?;
        let details: serde_json::Value = serde_json::from_str(&merge_event.details)?;
        assert_eq!(details["relation"], "fast_forward");
        let event_count = events.len();
        engine.import_sync_snapshot(&snapshot_a1)?;
        assert_eq!(engine.sync_events(profile_b.id, 0)?.len(), event_count);
        assert_eq!(
            engine.sync_version_vector(profile_b.id)?.get(&replica_b),
            Some(&1)
        );
        let run_b = engine.plan_sync(profile_b.id, false)?.run.id;
        engine.set_sync_cursor(profile_b.id, "b-2", "remote-b-2", run_b)?;
        assert_eq!(
            engine.sync_version_vector(profile_b.id)?.get(&replica_b),
            Some(&2)
        );
        engine.export_sync_snapshot(&snapshot_b1)?;
    }
    {
        let mut engine = Engine::open(&repository_a)?;
        let run_a = engine.plan_sync(profile_a_id, false)?.run.id;
        engine.set_sync_cursor(profile_a_id, "a-2", "remote-a-2", run_a)?;
        assert_eq!(
            engine.sync_version_vector(profile_a_id)?.get(&replica_a),
            Some(&2)
        );
        engine.import_sync_snapshot(&snapshot_b1)?;
        let vector = engine.sync_version_vector(profile_a_id)?;
        assert_eq!(vector.get(&replica_a), Some(&3));
        assert_eq!(vector.get(&replica_b), Some(&2));
        let events = engine.sync_events(profile_a_id, 0)?;
        let concurrent = events
            .iter()
            .rev()
            .find(|event| event.kind == "version_vector_merge")
            .ok_or("concurrent merge event missing")?;
        let details: serde_json::Value = serde_json::from_str(&concurrent.details)?;
        assert_eq!(details["relation"], "concurrent");
        assert_eq!(details["local_replica_id"], replica_a.as_str());

        let snapshot_path = directory.path().join("snapshot-a3.json");
        let mut snapshot = engine.export_sync_snapshot(&snapshot_path)?;
        snapshot.version_vectors[0].replica_id = "not-hex".into();
        let invalid_path = directory.path().join("invalid-vector.json");
        fs::write(&invalid_path, serde_json::to_vec(&snapshot)?)?;
        assert!(matches!(
            Engine::load_sync_snapshot(&invalid_path),
            Err(Error::Integrity(_))
        ));
    }
    Ok(())
}

#[test]
fn sync_event_retention_keeps_newest_events_and_rejects_zero_keep() -> Result<(), Box<dyn StdError>>
{
    let directory = tempfile::tempdir()?;
    let source = directory.path().join("source");
    fs::create_dir_all(&source)?;
    let mut engine = Engine::open(directory.path())?;
    let profile_id = engine
        .save_sync_profile(None, &profile(&source, "event-retention"))?
        .id;
    for index in 0..5_u32 {
        engine.record_sync_event(
            profile_id,
            "test_event",
            Some("file.txt"),
            None,
            None,
            &format!("{{\"index\":{index}}}"),
        )?;
    }
    assert!(matches!(
        engine.prune_sync_events(0),
        Err(Error::Invalid(_))
    ));
    let removed = engine.prune_sync_events(2)?;
    assert_eq!(removed, 3);
    let remaining = engine.sync_events(profile_id, 0)?;
    assert_eq!(remaining.len(), 2);
    assert_eq!(remaining[0].sequence, 4);
    assert_eq!(remaining[1].sequence, 5);
    Ok(())
}

#[test]
fn snapshot_watch_configuration_persists_due_state_and_results() -> Result<(), Box<dyn StdError>> {
    let directory = tempfile::tempdir()?;
    let repository = directory.path().join("repository");
    let mut engine = Engine::open(&repository)?;
    let input = SyncSnapshotWatchInput {
        name: "remote-snapshots".into(),
        chat_id: -100123,
        local_root: Some("C:/Users/example/Docs".into()),
        interval_seconds: 60,
        max_pages: 5,
        enabled: true,
    };
    let saved = engine.save_sync_snapshot_watch(None, &input)?;
    assert_eq!(saved.name, "remote-snapshots");
    assert_eq!(saved.chat_id, -100123);
    assert_eq!(saved.max_pages, 5);
    assert!(saved.last_pull_at.is_none());
    assert_eq!(engine.due_sync_snapshot_watches(0)?.len(), 1);
    assert!(matches!(
        engine.save_sync_snapshot_watch(
            None,
            &SyncSnapshotWatchInput {
                interval_seconds: 0,
                ..input.clone()
            }
        ),
        Err(Error::Invalid(_))
    ));
    assert!(matches!(
        engine.save_sync_snapshot_watch(
            None,
            &SyncSnapshotWatchInput {
                max_pages: 101,
                ..input.clone()
            }
        ),
        Err(Error::Invalid(_))
    ));
    assert!(matches!(
        engine.save_sync_snapshot_watch(
            None,
            &SyncSnapshotWatchInput {
                chat_id: 0,
                ..input.clone()
            }
        ),
        Err(Error::Invalid(_))
    ));
    let digest = digest(b"snapshot content");
    assert!(matches!(
        engine.record_sync_snapshot_watch_result(saved.id, true, None, Some("42"), Some("bad")),
        Err(Error::Invalid(_))
    ));
    let completed = engine.record_sync_snapshot_watch_result(
        saved.id,
        true,
        None,
        Some("42"),
        Some(&digest),
    )?;
    assert_eq!(completed.last_status.as_deref(), Some("completed"));
    assert_eq!(completed.last_message_id.as_deref(), Some("42"));
    assert_eq!(
        completed.last_snapshot_sha256.as_deref(),
        Some(digest.as_str())
    );
    let pulled_at = completed.last_pull_at.ok_or("missing pull time")?;
    assert!(engine.due_sync_snapshot_watches(pulled_at + 59)?.is_empty());
    assert_eq!(engine.due_sync_snapshot_watches(pulled_at + 60)?.len(), 1);
    let failed = engine.record_sync_snapshot_watch_result(
        saved.id,
        false,
        Some("network timeout"),
        None,
        None,
    )?;
    assert_eq!(failed.last_status.as_deref(), Some("failed"));
    assert_eq!(failed.last_error.as_deref(), Some("network timeout"));
    // A failed attempt preserves the last successful snapshot identity.
    assert_eq!(failed.last_message_id.as_deref(), Some("42"));
    assert_eq!(
        failed.last_snapshot_sha256.as_deref(),
        Some(digest.as_str())
    );
    let disabled = engine.save_sync_snapshot_watch(
        Some(saved.id),
        &SyncSnapshotWatchInput {
            enabled: false,
            interval_seconds: 120,
            ..input
        },
    )?;
    assert!(!disabled.enabled);
    assert_eq!(disabled.interval_seconds, 120);
    assert!(engine.due_sync_snapshot_watches(u64::MAX)?.is_empty());
    assert_eq!(engine.sync_snapshot_watches()?.len(), 1);
    engine.delete_sync_snapshot_watch(saved.id)?;
    assert!(matches!(
        engine.sync_snapshot_watch(saved.id),
        Err(Error::NotFound(_))
    ));
    drop(engine);
    let reopened = Engine::open(&repository)?;
    assert!(reopened.sync_snapshot_watches()?.is_empty());
    Ok(())
}

#[test]
fn audit_schedule_history_and_alerts_persist_combined_audit_results()
-> Result<(), Box<dyn StdError>> {
    let directory = tempfile::tempdir()?;
    let repository = directory.path().join("repository");
    let mut engine = Engine::open(&repository)?;
    engine.write_staged("/Docs/local.txt", 0, b"local content")?;
    engine.import_remote_index(
        &[],
        &[RemoteVersion {
            path: "/Docs/missing.txt".into(),
            version: 1,
            chat_id: -100,
            message_id: 10,
            sha256: digest(b"remote only"),
            content_sha256: digest(b"remote only"),
            multipart: false,
            encrypted: false,
        }],
    )?;
    let coverage = engine.content_backup_coverage()?;
    assert_eq!(coverage.coverage_basis_points, 0);
    let alerts = tele_drive_core::backup::audit_alerts(&coverage, true, Some(false));
    assert_eq!(alerts.len(), 2);
    assert!(
        alerts
            .iter()
            .any(|alert| alert.code == "remote_only_content")
    );
    assert!(
        alerts
            .iter()
            .any(|alert| alert.code == "second_administrator_not_manager"
                && alert.severity == "critical")
    );
    let schedule = engine.save_backup_audit_schedule(
        None,
        &BackupAuditScheduleInput {
            name: "nightly-audit".into(),
            chat_id: -100123,
            user_id: 42,
            interval_seconds: 3600,
            enabled: true,
        },
    )?;
    assert_eq!(engine.due_backup_audit_schedules(0)?.len(), 1);
    assert!(matches!(
        engine.save_backup_audit_schedule(
            None,
            &BackupAuditScheduleInput {
                name: "invalid".into(),
                chat_id: -100123,
                user_id: 0,
                interval_seconds: 3600,
                enabled: true,
            },
        ),
        Err(Error::Invalid(_))
    ));
    let run =
        engine.record_backup_audit_run(Some(schedule.id), &coverage, true, Some(false), &alerts)?;
    assert_eq!(run.status, "warning");
    assert_eq!(run.alerts.len(), 2);
    assert_eq!(run.coverage_basis_points, 0);
    let updated = engine.backup_audit_schedule(schedule.id)?;
    assert_eq!(updated.last_status.as_deref(), Some("warning"));
    assert_eq!(updated.last_alert_count, Some(2));
    assert_eq!(updated.last_coverage_basis_points, Some(0));
    let pulled_at = updated.last_run_at.ok_or("missing audit run time")?;
    assert!(
        engine
            .due_backup_audit_schedules(pulled_at + 3599)?
            .is_empty()
    );
    assert_eq!(
        engine.due_backup_audit_schedules(pulled_at + 3600)?.len(),
        1
    );
    let failed = engine.record_backup_audit_failure(schedule.id, "admin check failed")?;
    assert_eq!(failed.last_status.as_deref(), Some("failed"));
    assert_eq!(failed.last_error.as_deref(), Some("admin check failed"));
    assert_eq!(failed.last_alert_count, Some(2));
    let history = engine.backup_audit_runs(10)?;
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].id, run.id);
    assert!(matches!(
        engine.backup_audit_runs(0),
        Err(Error::Invalid(_))
    ));
    assert!(matches!(
        engine.backup_audit_runs(1001),
        Err(Error::Invalid(_))
    ));
    engine.delete_backup_audit_schedule(schedule.id)?;
    let history = engine.backup_audit_runs(10)?;
    assert_eq!(history.len(), 1);
    assert!(history[0].schedule_id.is_none());
    Ok(())
}

#[test]
fn sync_events_have_stable_identity_and_conflicting_replays_are_rejected()
-> Result<(), Box<dyn StdError>> {
    let directory = tempfile::tempdir()?;
    let source = directory.path().join("source");
    fs::create_dir_all(&source)?;
    let mut engine = Engine::open(directory.path())?;
    let profile_id = engine
        .save_sync_profile(None, &profile(&source, "events"))?
        .id;
    let content_sha = digest(b"event content");
    let event = engine.record_sync_event(
        profile_id,
        "remote_change",
        Some("file.txt"),
        Some(&content_sha),
        None,
        "{\"version\":1}",
    )?;
    assert_eq!(event.sequence, 1);
    assert_eq!(event.event_key.len(), 32);
    assert!(!engine.merge_sync_event(profile_id, &event)?);
    assert_eq!(engine.sync_events(profile_id, 0)?.len(), 1);
    let mut conflicting = event.clone();
    conflicting.details = "{\"version\":2}".into();
    assert!(matches!(
        engine.merge_sync_event(profile_id, &conflicting),
        Err(Error::Conflict(_))
    ));
    let mut wrong_profile = event;
    wrong_profile.profile_id += 1;
    assert!(matches!(
        engine.merge_sync_event(profile_id, &wrong_profile),
        Err(Error::Invalid(_))
    ));
    Ok(())
}
