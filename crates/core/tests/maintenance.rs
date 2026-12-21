use std::{error::Error as StdError, fs};

use tele_drive_core::{Engine, MaintenancePolicy, StagingState};

fn upload_staged(engine: &mut Engine, path: &str, bytes: &[u8]) -> Result<(), Box<dyn StdError>> {
    engine.write_staged(path, 0, bytes)?;
    let flushed = engine.flush_staged(path)?;
    let digest = flushed.sha256.ok_or("missing staged digest")?;
    let uploaded = engine.mark_staged_uploaded(path, &digest)?;
    assert_eq!(uploaded.state, StagingState::Uploaded);
    Ok(())
}

#[test]
fn uploaded_staging_retention_keeps_pending_overlays_and_honors_budget()
-> Result<(), Box<dyn StdError>> {
    let directory = tempfile::tempdir()?;
    let root = directory.path().join("repository");
    let source = directory.path().join("source.bin");
    fs::write(&source, b"original")?;
    let mut engine = Engine::open(&root)?;
    let task = engine.enqueue(&source, "/Docs/report.bin", 4)?;
    engine.run(task.id, None)?;

    upload_staged(&mut engine, "/Docs/a.txt", b"aaaaa")?;
    upload_staged(&mut engine, "/Docs/b.txt", b"bbbb")?;
    engine.write_staged("/Docs/pending.txt", 0, b"pending")?;
    engine.flush_staged("/Docs/pending.txt")?;
    engine.write_staged("/Docs/dirty.txt", 0, b"dirty")?;
    upload_staged(&mut engine, "/Docs/report.bin", b"UPDATED!")?;
    let a_file = engine.staging_file_path("/Docs/a.txt")?;
    let b_file = engine.staging_file_path("/Docs/b.txt")?;
    let pending_file = engine.staging_file_path("/Docs/pending.txt")?;
    let dirty_file = engine.staging_file_path("/Docs/dirty.txt")?;
    let overlay_file = engine.staging_file_path("/Docs/report.bin")?;

    // Budget 4 removes the oldest 5-byte uploaded entry and keeps b.txt.
    let report = engine.maintain(&MaintenancePolicy {
        upload_staging_budget_bytes: Some(4),
        ..MaintenancePolicy::default()
    })?;
    assert_eq!(report.status, "maintained");
    assert_eq!(report.removed_staging_entries, 1);
    assert_eq!(report.removed_staging_bytes, 5);
    assert_eq!(report.skipped_staging_entries, 1);
    assert!(!a_file.exists());
    assert!(b_file.exists());
    assert!(pending_file.exists());
    assert!(dirty_file.exists());
    assert!(overlay_file.exists());
    assert!(engine.staged_file("/Docs/a.txt")?.is_none());
    assert!(engine.staged_file("/Docs/b.txt")?.is_some());
    assert_eq!(
        engine.read_writable("/Docs/report.bin", 0, 100)?,
        b"UPDATED!"
    );

    // Age 0 removes remaining uploaded eligible entries only.
    let report = engine.maintain(&MaintenancePolicy {
        upload_staging_max_age_seconds: Some(0),
        ..MaintenancePolicy::default()
    })?;
    assert_eq!(report.removed_staging_entries, 1);
    assert_eq!(report.removed_staging_bytes, 4);
    assert_eq!(report.skipped_staging_entries, 1);
    assert!(!b_file.exists());
    assert!(pending_file.exists());
    assert!(dirty_file.exists());
    assert!(overlay_file.exists());
    assert!(engine.staged_file("/Docs/b.txt")?.is_none());
    assert!(engine.staged_file("/Docs/pending.txt")?.is_some());
    assert!(engine.staged_file("/Docs/dirty.txt")?.is_some());
    assert!(engine.staged_file("/Docs/report.bin")?.is_some());
    Ok(())
}

#[test]
fn trash_retention_prunes_oldest_entries_and_cleans_backing_files() -> Result<(), Box<dyn StdError>>
{
    let directory = tempfile::tempdir()?;
    let root = directory.path().join("repository");
    let mut engine = Engine::open(&root)?;
    engine.write_staged("/Docs/a.bin", 0, b"0123456789")?;
    engine.flush_staged("/Docs/a.bin")?;
    engine.write_staged("/Docs/b.bin", 0, b"abcd")?;
    engine.flush_staged("/Docs/b.bin")?;
    engine.write_staged("/Docs/c.bin", 0, b"xyz")?;
    engine.flush_staged("/Docs/c.bin")?;
    let a_file = engine.staging_file_path("/Docs/a.bin")?;
    let b_file = engine.staging_file_path("/Docs/b.bin")?;
    let c_file = engine.staging_file_path("/Docs/c.bin")?;
    engine.delete_writable("/Docs/a.bin")?;
    engine.delete_writable("/Docs/b.bin")?;
    engine.delete_writable("/Docs/c.bin")?;
    assert_eq!(engine.trash()?.len(), 3);

    // Capacity 4 removes the 10-byte then 4-byte entries, keeping 3-byte c.
    let report = engine.maintain(&MaintenancePolicy {
        trash_max_bytes: Some(4),
        ..MaintenancePolicy::default()
    })?;
    assert_eq!(report.removed_trash_entries, 2);
    assert_eq!(report.removed_trash_staging_bytes, 14);
    assert!(!a_file.exists());
    assert!(!b_file.exists());
    assert!(c_file.exists());
    let trash = engine.trash()?;
    assert_eq!(trash.len(), 1);
    assert_eq!(trash[0].original_path, "/Docs/c.bin");
    engine.restore_trash(trash[0].id, None)?;
    assert_eq!(engine.read_writable("/Docs/c.bin", 0, 100)?, b"xyz");

    // Age 0 removes all remaining entries.
    engine.delete_writable("/Docs/c.bin")?;
    let report = engine.maintain(&MaintenancePolicy {
        trash_max_age_seconds: Some(0),
        ..MaintenancePolicy::default()
    })?;
    assert_eq!(report.removed_trash_entries, 1);
    assert_eq!(report.removed_trash_staging_bytes, 3);
    assert!(engine.trash()?.is_empty());
    assert!(!c_file.exists());
    Ok(())
}

#[test]
fn orphan_cleanup_removes_unreferenced_tasks_chunks_blobs_and_staging_files()
-> Result<(), Box<dyn StdError>> {
    let directory = tempfile::tempdir()?;
    let root = directory.path().join("repository");
    let first = directory.path().join("first.bin");
    let second = directory.path().join("second.bin");
    let partial = directory.path().join("partial.bin");
    fs::write(&first, b"first content")?;
    fs::write(&second, b"second content!")?;
    fs::write(&partial, b"partial content")?;
    let mut engine = Engine::open(&root)?;
    let task = engine.enqueue(&first, "/Docs/first.bin", 4)?;
    engine.run(task.id, None)?;
    let task = engine.enqueue(&second, "/Docs/second.bin", 4)?;
    engine.run(task.id, None)?;
    let task = engine.enqueue(&partial, "/Docs/partial.bin", 4)?;
    engine.run(task.id, Some(1))?;
    let partial_id = task.id;
    engine.cancel(partial_id)?;

    // Write a stray staging file and an unknown blob file.
    let stray = root.join("staging/999999.bin");
    fs::write(&stray, b"stray")?;
    let unknown_blob = root.join("blobs/not-a-blob.txt");
    fs::write(&unknown_blob, b"keep")?;

    // While first.bin is in trash its task, chunks and blobs must survive GC.
    engine.delete_writable("/Docs/first.bin")?;
    let report = engine.maintain(&MaintenancePolicy::default())?;
    assert_eq!(report.removed_trash_entries, 0);
    assert_eq!(report.garbage_collected_tasks, 1, "cancelled task only");
    assert!(report.garbage_collected_chunks >= 1);
    assert!(report.garbage_collected_blobs >= 1);
    assert!(report.garbage_collected_bytes >= 4);
    assert_eq!(report.orphan_staging_files, 1);
    assert_eq!(report.orphan_staging_bytes, 5);
    assert!(!stray.exists());
    assert!(unknown_blob.exists());
    assert!(engine.trash()?.len() == 1);
    assert_eq!(
        engine.read_writable("/Docs/second.bin", 0, 100)?,
        b"second content!"
    );
    let blob_dir = root.join("blobs");
    let blobs_before_empty = fs::read_dir(&blob_dir)?.count();

    // Emptying trash makes the completed task orphaned; GC removes it and its blobs.
    let trash = engine.trash()?;
    engine.empty_trash(Some(trash[0].id))?;
    let report = engine.maintain(&MaintenancePolicy::default())?;
    assert_eq!(report.removed_trash_entries, 0);
    assert_eq!(report.garbage_collected_tasks, 1);
    assert!(report.garbage_collected_chunks >= 1);
    assert!(report.garbage_collected_blobs >= 1);
    assert!(report.garbage_collected_bytes >= 13);
    assert!(fs::read_dir(&blob_dir)?.count() < blobs_before_empty);
    assert_eq!(
        engine.read_writable("/Docs/second.bin", 0, 100)?,
        b"second content!"
    );
    // Only the second completed task remains.
    let tasks = engine.tasks()?;
    assert_eq!(tasks.len(), 1);
    assert_eq!(tasks[0].path, "/Docs/second.bin");
    // A second pass is a no-op.
    let report = engine.maintain(&MaintenancePolicy::default())?;
    assert_eq!(report.garbage_collected_tasks, 0);
    assert_eq!(report.garbage_collected_blobs, 0);
    assert_eq!(report.removed_staging_entries, 0);
    assert_eq!(report.removed_trash_entries, 0);
    Ok(())
}
