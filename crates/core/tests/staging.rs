use std::{error::Error as StdError, fs};

use tele_drive_core::{Engine, Error, StagingState};

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[test]
fn staging_supports_create_random_write_truncate_flush_and_overlay_reads()
-> Result<(), Box<dyn StdError>> {
    let directory = tempfile::tempdir()?;
    let root = directory.path().join("repository");
    let mut engine = Engine::open(&root)?;
    let created = engine.create_staged_file("/Docs/new.bin")?;
    assert_eq!(created.size, 0);
    assert_eq!(created.state, StagingState::Dirty);
    let written = engine.write_staged("/Docs/new.bin", 0, b"hello")?;
    assert_eq!(written.size, 5);
    // Random write past EOF leaves a zero-filled gap.
    let sparse = engine.write_staged("/Docs/new.bin", 10, b"world")?;
    assert_eq!(sparse.size, 15);
    assert_eq!(
        engine.read_writable("/Docs/new.bin", 0, 15)?,
        b"hello\0\0\0\0\0world"
    );
    let flushed = engine.flush_staged("/Docs/new.bin")?;
    assert_eq!(flushed.state, StagingState::Pending);
    assert_eq!(
        flushed.sha256.as_deref(),
        Some(sha256_hex(b"hello\0\0\0\0\0world").as_str())
    );
    let truncated = engine.truncate_staged("/Docs/new.bin", 5)?;
    assert_eq!(truncated.size, 5);
    assert_eq!(truncated.state, StagingState::Dirty);
    assert_eq!(engine.read_writable("/Docs/new.bin", 0, 100)?, b"hello");
    let flushed = engine.flush_staged("/Docs/new.bin")?;
    assert_eq!(
        flushed.sha256.as_deref(),
        Some(sha256_hex(b"hello").as_str())
    );
    Ok(())
}

#[test]
fn first_write_materializes_completed_file_without_changing_immutable_content()
-> Result<(), Box<dyn StdError>> {
    let directory = tempfile::tempdir()?;
    let root = directory.path().join("repository");
    let source = directory.path().join("source.bin");
    fs::write(&source, b"original content")?;
    let mut engine = Engine::open(&root)?;
    let task = engine.enqueue(&source, "/Docs/report.bin", 4)?;
    engine.run(task.id, None)?;
    assert_eq!(
        engine.read_writable("/Docs/report.bin", 0, 100)?,
        b"original content"
    );
    // Writing through the overlay must not mutate the completed file.
    let staged = engine.write_staged("/Docs/report.bin", 0, b"ORIGINAL")?;
    assert_eq!(staged.size, 16);
    assert_eq!(staged.state, StagingState::Dirty);
    assert_eq!(
        engine.read_writable("/Docs/report.bin", 0, 100)?,
        b"ORIGINAL content"
    );
    assert_eq!(
        engine.read_range("/Docs/report.bin", 0, 100)?,
        b"original content"
    );
    let flushed = engine.flush_staged("/Docs/report.bin")?;
    assert_eq!(
        flushed.sha256.as_deref(),
        Some(sha256_hex(b"ORIGINAL content").as_str())
    );
    // Truncating a completed file also works through a staging copy.
    let truncated = engine.truncate_staged("/Docs/report.bin", 8)?;
    assert_eq!(truncated.size, 8);
    assert_eq!(
        engine.read_writable("/Docs/report.bin", 0, 100)?,
        b"ORIGINAL"
    );
    assert_eq!(
        engine.read_range("/Docs/report.bin", 0, 100)?,
        b"original content"
    );
    Ok(())
}

#[test]
fn editor_style_temp_rename_replaces_target_atomically() -> Result<(), Box<dyn StdError>> {
    let directory = tempfile::tempdir()?;
    let root = directory.path().join("repository");
    let mut engine = Engine::open(&root)?;
    engine.write_staged("/Docs/doc.txt", 0, b"old version")?;
    engine.flush_staged("/Docs/doc.txt")?;
    engine.write_staged("/Docs/.doc.tmp", 0, b"new version")?;
    engine.flush_staged("/Docs/.doc.tmp")?;
    assert!(
        engine
            .rename_writable("/Docs/.doc.tmp", "/Docs/doc.txt", false)
            .is_err()
    );
    engine.rename_writable("/Docs/.doc.tmp", "/Docs/doc.txt", true)?;
    assert_eq!(
        engine.read_writable("/Docs/doc.txt", 0, 100)?,
        b"new version"
    );
    assert!(engine.staged_file("/Docs/.doc.tmp")?.is_none());
    assert_eq!(engine.workspace()?.len(), 1);
    assert_eq!(engine.workspace()?[0].state, StagingState::Pending);
    Ok(())
}

#[test]
fn rename_and_delete_handle_completed_files_case_changes_and_directories()
-> Result<(), Box<dyn StdError>> {
    let directory = tempfile::tempdir()?;
    let root = directory.path().join("repository");
    let source = directory.path().join("source.bin");
    fs::write(&source, b"completed bytes")?;
    let mut engine = Engine::open(&root)?;
    let task = engine.enqueue(&source, "/Docs/old.bin", 4)?;
    engine.run(task.id, None)?;
    // Rename a completed file without creating a staging copy.
    engine.rename_writable("/Docs/old.bin", "/Docs/renamed.bin", false)?;
    assert!(engine.staged_file("/Docs/renamed.bin")?.is_none());
    assert_eq!(
        engine.read_writable("/Docs/renamed.bin", 0, 100)?,
        b"completed bytes"
    );
    // Case-only rename keeps content and updates the display path.
    engine.rename_writable("/Docs/renamed.bin", "/Docs/Renamed.BIN", false)?;
    assert_eq!(engine.files()?[0].path, "/Docs/Renamed.BIN");
    // Staged files move with their directory.
    engine.write_staged("/Docs/sub/file.txt", 0, b"nested")?;
    engine.rename_directory("/Docs", "/Archive/Docs")?;
    assert_eq!(
        engine.read_writable("/Archive/Docs/sub/file.txt", 0, 100)?,
        b"nested"
    );
    assert!(engine.staged_file("/Archive/Docs/sub/file.txt")?.is_some());
    // Non-empty directories cannot be deleted; empty ones can.
    assert!(engine.delete_writable("/Archive/Docs").is_err());
    engine.delete_writable("/Archive/Docs/sub/file.txt")?;
    assert!(engine.staged_file("/Archive/Docs/sub/file.txt")?.is_none());
    engine.delete_writable("/Archive/Docs/sub")?;
    assert!(
        engine
            .directories()?
            .iter()
            .all(|entry| entry.path != "/Archive/Docs/sub")
    );
    // Deleting a completed file removes the catalogue row.
    engine.delete_writable("/Archive/Docs/Renamed.BIN")?;
    assert!(engine.files()?.is_empty());
    Ok(())
}

#[test]
fn staging_conflicts_and_upload_state_transitions_are_enforced() -> Result<(), Box<dyn StdError>> {
    let directory = tempfile::tempdir()?;
    let root = directory.path().join("repository");
    let mut engine = Engine::open(&root)?;
    engine.create_directory("/Docs")?;
    assert!(matches!(
        engine.create_staged_file("/Docs"),
        Err(Error::Conflict(_))
    ));
    engine.create_staged_file("/Docs/file.bin")?;
    assert!(matches!(
        engine.create_staged_file("/Docs/file.bin"),
        Err(Error::Conflict(_))
    ));
    assert!(matches!(
        engine.create_staged_file("/Docs/file.bin/child.bin"),
        Err(Error::Conflict(_))
    ));
    engine.write_staged("/Docs/file.bin", 0, b"payload")?;
    let pending = engine.flush_staged("/Docs/file.bin")?;
    assert_eq!(pending.state, StagingState::Pending);
    let digest = pending.sha256.ok_or("missing digest")?;
    assert!(
        engine
            .mark_staged_uploaded("/Docs/file.bin", &"0".repeat(64))
            .is_err()
    );
    assert_eq!(
        engine.mark_staged_uploading("/Docs/file.bin")?.state,
        StagingState::Uploading
    );
    assert_eq!(
        engine
            .mark_staged_failed("/Docs/file.bin", "offline")?
            .state,
        StagingState::Failed
    );
    assert_eq!(
        engine
            .staged_file("/Docs/file.bin")?
            .ok_or("missing")?
            .last_error
            .as_deref(),
        Some("offline")
    );
    let uploaded = engine.mark_staged_uploaded("/Docs/file.bin", &digest)?;
    assert_eq!(uploaded.state, StagingState::Uploaded);
    assert_eq!(uploaded.uploaded_sha256.as_deref(), Some(digest.as_str()));
    // A new write invalidates the uploaded digest and returns to dirty.
    let dirty = engine.write_staged("/Docs/file.bin", 0, b"PAYLOAD")?;
    assert_eq!(dirty.state, StagingState::Dirty);
    assert!(dirty.sha256.is_none());
    let flushed = engine.flush_staged("/Docs/file.bin")?;
    assert_eq!(flushed.state, StagingState::Pending);
    assert_ne!(
        flushed.uploaded_sha256.as_deref(),
        flushed.sha256.as_deref()
    );
    Ok(())
}
