use std::{error::Error, fs};

use sha2::{Digest, Sha256};
use tele_drive_core::{Engine, Error as StorageError, TaskState};

type TestResult = Result<(), Box<dyn Error>>;

#[test]
fn resumes_after_reopen_and_reads_across_every_chunk_boundary() -> TestResult {
    let directory = tempfile::tempdir()?;
    let root = directory.path().join("repository");
    let source = directory.path().join("source");
    let bytes: Vec<u8> = (0..1031).map(|index| (index % 251) as u8).collect();
    fs::write(&source, &bytes)?;
    let mut engine = Engine::open(&root)?;
    let task = engine.enqueue(&source, "/文档/data.bin", 64)?;
    let partial = engine.run(task.id, Some(3))?;
    assert_eq!(partial.task.state, TaskState::Paused);
    assert_eq!(partial.task.completed_chunks, 3);
    assert!(engine.files()?.is_empty());
    drop(engine);

    let mut engine = Engine::open(&root)?;
    let report = engine.run(task.id, None)?;
    assert_eq!(report.reused_chunks, 3);
    assert_eq!(report.written_chunks, 14);
    assert_eq!(report.task.state, TaskState::Completed);
    for offset in [0, 1, 63, 64, 65, 127, 1000, 1030, 1031, u64::MAX] {
        for length in [0, 1, 2, 64, 193, 2048] {
            let start = offset.min(bytes.len() as u64) as usize;
            let end = (start + length as usize).min(bytes.len());
            assert_eq!(
                engine.read_range("/文档/data.bin", offset, length)?,
                bytes[start..end]
            );
        }
    }
    fs::remove_file(&source)?;
    let output = directory.path().join("export.bin");
    engine.export("/文档/data.bin", &output)?;
    assert_eq!(fs::read(&output)?, bytes);
    assert_eq!(engine.run(task.id, None)?.written_chunks, 0);
    Ok(())
}

#[test]
fn detects_same_length_source_changes_and_can_retry_original_bytes() -> TestResult {
    let directory = tempfile::tempdir()?;
    let source = directory.path().join("source");
    fs::write(&source, b"abcdefghijk")?;
    let mut engine = Engine::open(directory.path().join("repository"))?;
    let task = engine.enqueue(&source, "/file", 4)?;
    engine.run(task.id, Some(1))?;
    fs::write(&source, b"abcdXfghijk")?;
    assert!(matches!(
        engine.run(task.id, None),
        Err(StorageError::SourceChanged)
    ));
    assert_eq!(engine.task(task.id)?.state, TaskState::Failed);
    assert!(engine.files()?.is_empty());
    fs::write(&source, b"abcdefghijk")?;
    assert_eq!(engine.run(task.id, None)?.task.state, TaskState::Completed);
    assert_eq!(engine.read_range("/file", 0, 30)?, b"abcdefghijk");
    Ok(())
}

#[test]
fn builds_remote_manifest_and_streams_each_part_from_verified_local_blobs() -> TestResult {
    let directory = tempfile::tempdir()?;
    let root = directory.path().join("repository");
    let source = directory.path().join("source");
    let bytes = b"abcdefghijklmnop";
    fs::write(&source, bytes)?;
    let mut engine = Engine::open(&root)?;
    let task = engine.enqueue(&source, "/remote.bin", 4)?;
    engine.run(task.id, None)?;

    let manifest = engine.remote_manifest("/remote.bin", "a".repeat(64), 8)?;
    assert_eq!(manifest.parts.len(), 2);
    assert_eq!(manifest.parts[0].local_chunks.len(), 2);
    assert_eq!(manifest.parts[0].size, 8);
    assert_eq!(manifest.parts[1].offset, 8);
    assert!(manifest.parts.iter().all(|part| part.sha256.is_some()));
    assert!(manifest.validate().is_ok());

    let expected_first = hex_digest(&bytes[..8]);
    let expected_second = hex_digest(&bytes[8..]);
    assert_eq!(
        manifest.parts[0].sha256.as_deref(),
        Some(expected_first.as_str())
    );
    assert_eq!(
        manifest.parts[1].sha256.as_deref(),
        Some(expected_second.as_str())
    );

    let first_path = directory.path().join("part-0.bin");
    let second_path = directory.path().join("part-1.bin");
    engine.write_remote_part("/remote.bin", &manifest, 0, &first_path)?;
    engine.write_remote_part("/remote.bin", &manifest, 1, &second_path)?;
    assert_eq!(fs::read(first_path)?, &bytes[..8]);
    assert_eq!(fs::read(second_path)?, &bytes[8..]);
    Ok(())
}

#[test]
fn remote_part_materialization_refuses_manifest_digest_mismatch_and_overwrite() -> TestResult {
    let directory = tempfile::tempdir()?;
    let root = directory.path().join("repository");
    let source = directory.path().join("source");
    fs::write(&source, b"abcdefgh")?;
    let mut engine = Engine::open(&root)?;
    let task = engine.enqueue(&source, "/remote.bin", 4)?;
    engine.run(task.id, None)?;
    let mut manifest = engine.remote_manifest("/remote.bin", "b".repeat(64), 8)?;
    manifest.parts[0].sha256 = Some("c".repeat(64));
    let destination = directory.path().join("part.bin");
    assert!(matches!(
        engine.write_remote_part("/remote.bin", &manifest, 0, &destination),
        Err(StorageError::Integrity(_))
    ));

    let manifest = engine.remote_manifest("/remote.bin", "b".repeat(64), 8)?;
    fs::write(&destination, b"keep")?;
    assert!(matches!(
        engine.write_remote_part("/remote.bin", &manifest, 0, &destination),
        Err(StorageError::Conflict(_))
    ));
    assert_eq!(fs::read(destination)?, b"keep");
    Ok(())
}

fn hex_digest(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[test]
fn repairs_corrupted_partial_chunks_and_rejects_corrupted_complete_files() -> TestResult {
    let directory = tempfile::tempdir()?;
    let root = directory.path().join("repository");
    let source = directory.path().join("source");
    fs::write(&source, b"abcdefghijk")?;
    let mut engine = Engine::open(&root)?;
    let task = engine.enqueue(&source, "/file", 4)?;
    engine.run(task.id, Some(1))?;
    let chunk = fs::read_dir(root.join("blobs"))?
        .next()
        .ok_or("chunk missing")??;
    fs::write(chunk.path(), b"BAD!")?;
    let report = engine.run(task.id, None)?;
    assert_eq!(report.written_chunks, 3);
    assert_eq!(engine.read_range("/file", 0, 30)?, b"abcdefghijk");
    fs::write(chunk.path(), b"BAD!")?;
    assert!(matches!(
        engine.read_range("/file", 0, 2),
        Err(StorageError::Integrity(_))
    ));
    let output = directory.path().join("export");
    assert!(engine.export("/file", &output).is_err());
    assert!(!output.exists());
    Ok(())
}

#[test]
fn cancellation_releases_destination_without_publishing_partial_file() -> TestResult {
    let directory = tempfile::tempdir()?;
    let source = directory.path().join("source");
    fs::write(&source, b"abcdefghijk")?;
    let mut engine = Engine::open(directory.path().join("repository"))?;
    let task = engine.enqueue(&source, "/file", 4)?;
    engine.run(task.id, Some(1))?;
    assert_eq!(engine.cancel(task.id)?.state, TaskState::Cancelled);
    assert!(engine.run(task.id, None).is_err());
    assert!(engine.files()?.is_empty());
    let replacement = engine.enqueue(&source, "/file", 4)?;
    engine.run(replacement.id, None)?;
    assert!(engine.cancel(replacement.id).is_err());
    Ok(())
}

#[test]
fn preserves_empty_files_known_digest_and_existing_export_targets() -> TestResult {
    let directory = tempfile::tempdir()?;
    let source = directory.path().join("empty");
    fs::write(&source, [])?;
    let mut engine = Engine::open(directory.path().join("repository"))?;
    let task = engine.enqueue(&source, "/empty", 4)?;
    assert_eq!(
        task.sha256,
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    let report = engine.run(task.id, None)?;
    assert_eq!(report.task.state, TaskState::Completed);
    assert_eq!(report.task.completed_chunks, 0);
    let output = directory.path().join("export");
    engine.export("/empty", &output)?;
    assert!(fs::read(&output)?.is_empty());
    fs::write(&output, b"keep me")?;
    assert!(engine.export("/empty", &output).is_err());
    assert_eq!(fs::read(&output)?, b"keep me");
    Ok(())
}

#[test]
fn metadata_rename_preserves_id_and_rejects_case_and_parent_collisions() -> TestResult {
    let directory = tempfile::tempdir()?;
    let root = directory.path().join("repository");
    let source = directory.path().join("source");
    fs::write(&source, b"abc")?;
    let mut engine = Engine::open(&root)?;
    let task = engine.enqueue(&source, "/A/file", 2)?;
    assert!(matches!(
        engine.enqueue(&source, "/a/FILE", 2),
        Err(StorageError::Conflict(_))
    ));
    assert!(engine.enqueue(&source, "/a/file/child", 2).is_err());
    assert!(engine.enqueue(&source, "/a", 2).is_err());
    engine.run(task.id, None)?;
    let count = fs::read_dir(root.join("blobs"))?.count();
    let renamed = engine.rename("/a/FILE", "/A/FILE")?;
    assert_eq!(renamed.id, task.id);
    let renamed = engine.rename("/A/FILE", "/B/moved")?;
    assert_eq!(renamed.id, task.id);
    assert_eq!(fs::read_dir(root.join("blobs"))?.count(), count);
    assert_eq!(engine.read_range("/b/MOVED", 0, 3)?, b"abc");
    assert!(engine.read_range("/A/file", 0, 3).is_err());
    Ok(())
}

#[test]
fn rejects_invalid_paths_chunk_sizes_and_simultaneous_repository_owners() -> TestResult {
    let directory = tempfile::tempdir()?;
    let root = directory.path().join("repository");
    let source = directory.path().join("source");
    fs::write(&source, b"abc")?;
    let mut engine = Engine::open(&root)?;
    assert!(matches!(Engine::open(&root), Err(StorageError::Busy)));
    for path in [
        "/", "../file", "/a/../b", "/a//b", "/a/", "/a\\b", "/CON.txt", "/lpt1", "/a.", "/a ",
        "/a:b",
    ] {
        assert!(engine.enqueue(&source, path, 2).is_err(), "accepted {path}");
    }
    assert!(engine.enqueue(&source, "/file", 0).is_err());
    assert!(engine.enqueue(&source, "/file", u32::MAX).is_err());
    assert!(
        engine
            .enqueue(&source, &format!("/{}", "字".repeat(256)), 2)
            .is_err()
    );
    drop(engine);
    let _engine = Engine::open(&root)?;
    Ok(())
}

#[test]
fn process_exit_worker() -> TestResult {
    let Some(root) = std::env::var_os("TELE_DRIVE_CRASH_TEST_ROOT") else {
        return Ok(());
    };
    let after: u64 = std::env::var("TELE_DRIVE_CRASH_TEST_AFTER")?.parse()?;
    let mut engine = Engine::open(root)?;
    engine.run_with_progress(1, None, |progress| {
        if progress.processed_chunks == after {
            // Exit without destructors or SQLite connection cleanup.
            std::process::exit(91);
        }
    })?;
    Err("worker did not exit at the requested boundary".into())
}

#[test]
fn abrupt_process_exit_releases_lock_and_never_publishes_a_partial_file() -> TestResult {
    for after in 1..=3 {
        let directory = tempfile::tempdir()?;
        let root = directory.path().join("repository");
        let source = directory.path().join("source");
        fs::write(&source, b"abcdefghijk")?;
        let mut engine = Engine::open(&root)?;
        engine.enqueue(&source, "/file", 4)?;
        drop(engine);
        let status = std::process::Command::new(std::env::current_exe()?)
            .args(["--exact", "process_exit_worker"])
            .env("TELE_DRIVE_CRASH_TEST_ROOT", &root)
            .env("TELE_DRIVE_CRASH_TEST_AFTER", after.to_string())
            .stdout(std::process::Stdio::null())
            .status()?;
        assert_eq!(status.code(), Some(91));
        let mut engine = Engine::open(&root)?;
        assert_eq!(engine.task(1)?.state, TaskState::Uploading);
        assert_eq!(engine.task(1)?.completed_chunks, after);
        assert!(engine.files()?.is_empty());
        let report = engine.run(1, None)?;
        assert_eq!(report.reused_chunks, after);
        assert_eq!(engine.read_range("/file", 0, 100)?, b"abcdefghijk");
    }
    Ok(())
}
