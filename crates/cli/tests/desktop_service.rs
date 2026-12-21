//! Verification harness for the shared desktop service entry points.
//!
//! The real-network test is ignored by default and reads its credentials from
//! the environment so no secrets live in the repository. It exercises the same
//! code paths the Tauri commands call: non-terminal session resume, space
//! topic reuse, multipart upload with progress, verified download, bounded
//! remote range read, recovery package export/restore, remote catalogue fetch
//! and read-only second-administrator checks.

use std::{
    error::Error,
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use serde_json::Value;
use tele_drive_cli::{desktop, i18n::Locale, recovery, telegram};

fn sha256_file(path: &Path) -> Result<String, Box<dyn Error>> {
    use sha2::{Digest, Sha256};
    let mut file = fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = [0_u8; 65536];
    loop {
        use std::io::Read;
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

fn test_credentials() -> Result<desktop::Credentials, Box<dyn Error>> {
    Ok(desktop::Credentials {
        api_id: std::env::var("TELE_DRIVE_API_ID")?.trim().parse()?,
        api_hash: std::env::var("TELE_DRIVE_API_HASH")?,
        passphrase: std::env::var("TELE_DRIVE_TEST_PASSPHRASE")?,
    })
}

#[test]
#[ignore = "Requires a real Telegram session, proxy and TELE_DRIVE_TEST_* variables"]
fn desktop_session_real_flow() -> Result<(), Box<dyn Error>> {
    let library = PathBuf::from(std::env::var("TELE_DRIVE_TEST_TDLIB")?);
    let root = PathBuf::from(std::env::var("TELE_DRIVE_TEST_ROOT")?);
    let credentials = test_credentials()?;
    let locale = Locale::ZhCn;

    // 1. Resume the existing encrypted session without a terminal.
    let login = desktop::login(
        &library,
        &root,
        false,
        locale,
        &credentials,
        |kind: &str| -> Result<String, Box<dyn Error>> {
            Err(format!("unexpected prompt {kind}").into())
        },
        |_| -> Result<(), Box<dyn Error>> { Err("unexpected QR request".into()) },
        Some(Arc::new(AtomicBool::new(false))),
    )?;
    assert_eq!(login["authenticated"], true);
    let user_id = login["user_id"].as_i64().ok_or("missing user_id")?;
    assert!(user_id > 0);

    // 2. Reuse the existing top-level directory topic without creating another.
    let space_path = root.join("telegram/space.json");
    let space: Value = serde_json::from_slice(&fs::read(&space_path)?)?;
    let chat_id: i64 = space["chat_id"]
        .as_str()
        .ok_or("missing chat_id")?
        .parse()?;
    let directory = space["directories"]
        .as_object()
        .and_then(|directories| {
            directories
                .values()
                .find(|mapping| mapping["status"] == "ready")
                .and_then(|mapping| mapping["name"].as_str())
                .map(str::to_string)
        })
        .ok_or("missing ready directory topic")?;
    let topic = desktop::ensure_space_topic(
        &library,
        &root,
        &credentials,
        &space_path,
        &directory,
        locale,
        None,
        None,
    )?;
    assert_eq!(topic["status"], "ready");
    assert_eq!(topic["name"], directory.as_str());
    assert_eq!(
        topic["forum_topic_id"],
        space["directories"][directory.to_lowercase()]["forum_topic_id"]
    );
    telegram::sync_receipt_bindings(&root, &space)?;
    let engine = tele_drive_core::Engine::open(&root)?;
    assert!(!engine.remote_spaces()?.is_empty());
    drop(engine);

    // 3. Upload a 9 MiB file as two remote parts with progress observation.
    let source = root.join("m2-source.bin");
    let source_size = 9 * 1024 * 1024 + 4321;
    {
        use std::io::Write;
        let mut file = fs::File::create(&source)?;
        let mut block = vec![0_u8; 1024 * 1024];
        let mut written = 0_usize;
        let mut seed = 7_u32;
        while written < source_size {
            for byte in &mut block {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                *byte = (seed >> 24) as u8;
            }
            let take = (source_size - written).min(block.len());
            file.write_all(&block[..take])?;
            written += take;
        }
        file.sync_all()?;
    }
    let source_sha = sha256_file(&source)?;
    let logical = format!(
        "/{directory}/m2-real-{}.bin",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_millis()
    );
    let uploads = root.join("telegram/uploads");
    fs::create_dir_all(&uploads)?;
    let receipt = uploads.join("m2-real-upload.json");
    let catalogue = root.join("telegram/catalogue.json");
    // Simulate a drive write: content is persisted in the local staging overlay
    // and survives closing the repository before the network returns.
    let staging_source = {
        let mut engine = tele_drive_core::Engine::open(&root)?;
        engine.create_staged_file(&logical)?;
        let bytes = fs::read(&source)?;
        engine.write_staged(&logical, 0, &bytes)?;
        let flushed = engine.flush_staged(&logical)?;
        assert_eq!(flushed.state, tele_drive_core::StagingState::Pending);
        assert_eq!(flushed.sha256.as_deref(), Some(source_sha.as_str()));
        drop(engine);
        // Reopen after the offline period and resume from the persisted staging file.
        let engine = tele_drive_core::Engine::open(&root)?;
        let staged = engine.staged_file(&logical)?.ok_or("missing staged file")?;
        assert_eq!(staged.state, tele_drive_core::StagingState::Pending);
        engine.staging_file_path(&logical)?
    };
    let progress_events = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let upload_bytes = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let counter = progress_events.clone();
    let byte_counter = upload_bytes.clone();
    let observer: desktop::Observer = Arc::new(move |response: &Value| {
        if response["@type"] == "updateFile" {
            counter.fetch_add(1, Ordering::Relaxed);
            let file = &response["file"];
            let uploaded = file["remote"]["uploaded_size"].as_u64().unwrap_or(0);
            let downloaded = file["local"]["downloaded_size"].as_u64().unwrap_or(0);
            let current = uploaded.max(downloaded);
            let _ = byte_counter.fetch_max(current, Ordering::Relaxed);
        }
    });
    let stored = desktop::store(
        &library,
        &root,
        &credentials,
        &space_path,
        &catalogue,
        &logical,
        &receipt,
        &staging_source,
        8 * 1024 * 1024,
        None,
        locale,
        Some(observer),
        Some(Arc::new(AtomicBool::new(false))),
    )?;
    assert_eq!(stored["status"], "stored");
    assert_eq!(stored["upload"]["status"], "uploaded");
    assert!(progress_events.load(Ordering::Relaxed) > 0);
    assert!(
        upload_bytes.load(Ordering::Relaxed) > 0,
        "expected TDLib upload byte progress"
    );
    let manifest_message_id: i64 = stored["upload"]["manifest_message_id"]
        .as_str()
        .ok_or("missing manifest_message_id")?
        .parse()?;
    let manifest_sha = stored["upload"]["manifest_sha256"]
        .as_str()
        .ok_or("missing manifest_sha256")?
        .to_string();
    let content_sha = stored["upload"]["manifest"]["file_sha256"]
        .as_str()
        .ok_or("missing file_sha256")?
        .to_string();
    assert_eq!(content_sha, source_sha);
    let mut engine = tele_drive_core::Engine::open(&root)?;
    assert!(
        engine
            .latest_remote_versions()?
            .iter()
            .any(|version| version.path == logical && version.content_sha256 == content_sha)
    );
    let uploaded = engine.mark_staged_uploaded(&logical, &content_sha)?;
    assert_eq!(uploaded.state, tele_drive_core::StagingState::Uploaded);
    assert_eq!(
        uploaded.uploaded_sha256.as_deref(),
        Some(content_sha.as_str())
    );
    drop(engine);

    // 4. Download and verify the uploaded version.
    let restored = root.join("downloads/restored.bin");
    fs::create_dir_all(root.join("downloads"))?;
    let download_bytes = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let download_counter = download_bytes.clone();
    let download_observer: desktop::Observer = Arc::new(move |response: &Value| {
        if response["@type"] == "updateFile" {
            let file = &response["file"];
            let downloaded = file["local"]["downloaded_size"].as_u64().unwrap_or(0);
            let _ = download_counter.fetch_max(downloaded, Ordering::Relaxed);
        }
    });
    let downloaded = desktop::download_version(
        &library,
        &root,
        &credentials,
        chat_id,
        manifest_message_id,
        &manifest_sha,
        &content_sha,
        true,
        false,
        None,
        &restored,
        locale,
        Some(download_observer),
        Some(Arc::new(AtomicBool::new(false))),
    )?;
    assert_eq!(downloaded["status"], "verified");
    assert!(
        download_bytes.load(Ordering::Relaxed) > 0,
        "expected TDLib download byte progress"
    );
    assert_eq!(sha256_file(&restored)?, source_sha);

    // 5. Read a range that only covers the second remote part.
    let offset = 8 * 1024 * 1024 + 1000;
    let length = 4096_u32;
    let range = desktop::remote_range(
        &library,
        &root,
        &credentials,
        telegram::RemoteRangeRequest {
            chat: chat_id,
            message_id: manifest_message_id,
            sha256: &manifest_sha,
            content_sha256: &content_sha,
            multipart: true,
            encrypted: false,
            key: None,
            offset,
            length,
        },
        locale,
        None,
        Some(Arc::new(AtomicBool::new(false))),
    )?;
    let mut expected = vec![0_u8; length as usize];
    {
        use std::io::{Read, Seek, SeekFrom};
        let mut file = fs::File::open(&source)?;
        file.seek(SeekFrom::Start(offset))?;
        file.read_exact(&mut expected)?;
    }
    assert_eq!(range.bytes, expected);
    assert_eq!(range.report["parts_touched"], serde_json::json!([1]));
    assert_eq!(range.report["parts_downloaded"], 1);
    assert_eq!(range.report["whole_file_downloaded"], false);
    assert_eq!(range.report["part_hashes_verified"], true);

    // 6. Export and restore a recovery package from the local SQLite index.
    let export_catalogue = root.join("telegram/export-catalogue.json");
    recovery::catalogue_export_local(&root, &export_catalogue)?;
    let package = root.join("telegram/export-package.json");
    recovery::catalogue_export(&export_catalogue, &package)?;
    let restore_dir = root.join("restored-files");
    let report = desktop::restore(
        &library,
        &root,
        &credentials,
        &package,
        &restore_dir,
        None,
        locale,
        None,
        Some(Arc::new(AtomicBool::new(false))),
    )?;
    assert_eq!(report["status"], "restored");
    let restored_relative = logical.trim_start_matches('/');
    assert_eq!(
        sha256_file(&restore_dir.join(restored_relative))?,
        source_sha
    );

    // 7. Fetch and import the previously published catalogue snapshot.
    let publication = root.join("telegram/catalogue-publication.json");
    if publication.is_file() {
        let fetched = root.join("telegram/fetched-catalogue.json");
        desktop::fetch_catalogue(
            &library,
            &root,
            &credentials,
            &publication,
            &fetched,
            locale,
            None,
            Some(Arc::new(AtomicBool::new(false))),
        )?;
        let imported = recovery::catalogue_import_local(&fetched, &root)?;
        assert_eq!(imported["status"], "imported");
    }

    // 8. Read-only second-administrator check for the own account.
    let admin = desktop::check_admin(
        &library,
        &root,
        &credentials,
        chat_id,
        user_id,
        locale,
        None,
        Some(Arc::new(AtomicBool::new(false))),
    )?;
    assert_eq!(admin["is_member"], true);
    assert_eq!(admin["can_manage_space"], true);
    assert_eq!(admin["remote_mutations_performed"], false);

    // 9. Cancellation aborts before any remote mutation.
    let cancelled = desktop::check_admin(
        &library,
        &root,
        &credentials,
        chat_id,
        user_id,
        locale,
        None,
        Some(Arc::new(AtomicBool::new(true))),
    );
    let error = cancelled.err().ok_or("expected cancellation")?;
    assert_eq!(locale.error_json(error.as_ref())["code"], "error.cancelled");
    Ok(())
}

#[test]
#[ignore = "Requires a real Telegram session, proxy and TELE_DRIVE_TEST_* variables"]
fn desktop_import_real_flow() -> Result<(), Box<dyn Error>> {
    let library = PathBuf::from(std::env::var("TELE_DRIVE_TEST_TDLIB")?);
    let root = PathBuf::from(std::env::var("TELE_DRIVE_TEST_ROOT")?);
    let credentials = test_credentials()?;
    let locale = Locale::ZhCn;
    let request = telegram::ImportRequest {
        chat_ids: Vec::new(),
        saved: true,
        groups: false,
        channels: false,
        destination: "/Imported".into(),
        max_chats: 1,
        max_messages: 50,
    };
    let report = desktop::scan_imports(
        &library,
        &root,
        &credentials,
        &request,
        locale,
        None,
        Some(Arc::new(AtomicBool::new(false))),
    )?;
    assert_eq!(report["status"], "scanned");
    assert_eq!(report["remote_mutations_performed"], false);
    let chats = report["chats"].as_array().ok_or("missing chats")?;
    assert!(!chats.is_empty());
    assert_eq!(chats[0]["source_kind"], "saved");
    assert_eq!(chats[0]["status"], "ok");
    let inserted = report["inserted"].as_u64().unwrap_or_default();

    // A second scan refreshes existing references without duplicating rows.
    let second = desktop::scan_imports(
        &library,
        &root,
        &credentials,
        &request,
        locale,
        None,
        Some(Arc::new(AtomicBool::new(false))),
    )?;
    assert_eq!(second["remote_mutations_performed"], false);
    assert_eq!(second["inserted"], 0);
    let engine = tele_drive_core::Engine::open(&root)?;
    let files = engine.imported_files()?;
    assert_eq!(files.len() as u64, inserted);
    for file in &files {
        assert!(file.mapped_path.starts_with("/Imported/"));
        assert_eq!(file.status, tele_drive_core::ImportStatus::Available);
    }
    drop(engine);
    if let Some(file) = files.first() {
        let destination = root.join("imported-download.bin");
        let download = desktop::download_imported(
            &library,
            &root,
            &credentials,
            file.id,
            &destination,
            locale,
            None,
            Some(Arc::new(AtomicBool::new(false))),
        )?;
        assert_eq!(download["status"], "verified");
        assert_eq!(download["size"], file.size);
        assert_eq!(fs::metadata(&destination)?.len(), file.size);
        assert_eq!(download["sha256"].as_str().map(str::len), Some(64));
        let engine = tele_drive_core::Engine::open(&root)?;
        let updated = engine.imported_file(file.id)?;
        assert_eq!(
            updated.content_sha256,
            download["sha256"].as_str().map(str::to_string)
        );
        assert!(updated.downloaded_at.is_some());
    }
    Ok(())
}

#[test]
#[ignore = "Requires a real Telegram session, proxy and TELE_DRIVE_TEST_* variables"]
fn desktop_sync_real_flow() -> Result<(), Box<dyn Error>> {
    let library = PathBuf::from(std::env::var("TELE_DRIVE_TEST_TDLIB")?);
    let root = PathBuf::from(std::env::var("TELE_DRIVE_TEST_ROOT")?);
    let credentials = test_credentials()?;
    let locale = Locale::ZhCn;
    let space: Value = serde_json::from_slice(&fs::read(root.join("telegram/space.json"))?)?;
    let directory = space["directories"]
        .as_object()
        .and_then(|directories| {
            directories
                .values()
                .find(|mapping| mapping["status"] == "ready")
                .and_then(|mapping| mapping["name"].as_str())
                .map(str::to_string)
        })
        .ok_or("missing ready directory topic")?;
    let source_directory = tempfile::tempdir()?;
    let source = source_directory.path().to_path_buf();
    let bytes = format!(
        "sync real flow {}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_millis()
    );
    let local = source.join("sync-test.txt");
    fs::write(&local, &bytes)?;
    let expected = sha256_file(&local)?;
    let profile_id = {
        let mut engine = tele_drive_core::Engine::open(&root)?;
        let profile = engine.save_sync_profile(
            None,
            &tele_drive_core::SyncProfileInput {
                name: "real-backup".into(),
                local_root: source.to_string_lossy().into_owned(),
                destination_root: format!("/{directory}/SyncTest"),
                mode: tele_drive_core::SyncMode::Backup,
                allow_delete: false,
                allow_mass_delete: false,
                interval_seconds: None,
                schedule_time: None,
                schedule_cron: None,
                include_patterns: Vec::new(),
                exclude_patterns: Vec::new(),
                enabled: false,
            },
        )?;
        profile.id
    };
    let report = desktop::run_sync(
        &library,
        &root,
        &credentials,
        profile_id,
        false,
        8 * 1024 * 1024,
        None,
        locale,
        None,
        Some(Arc::new(AtomicBool::new(false))),
    )?;
    assert_eq!(report["status"], "completed");
    assert_eq!(report["run"]["uploads"], 1);
    assert_eq!(report["entries"][0]["action"], "upload");
    assert_eq!(report["entries"][0]["status"], "done");
    let remote_path = format!("/{directory}/SyncTest/sync-test.txt");
    {
        let mut engine = tele_drive_core::Engine::open(&root)?;
        assert!(
            engine
                .latest_remote_versions()?
                .iter()
                .any(|version| version.path == remote_path && version.content_sha256 == expected)
        );
        let states = engine.sync_states(profile_id)?;
        assert_eq!(states.len(), 1);
        assert_eq!(states[0].relative_path, "sync-test.txt");
        let plan = engine.plan_sync(profile_id, false)?;
        assert_eq!(plan.run.status, tele_drive_core::SyncRunStatus::Planned);
        assert_eq!(plan.run.uploads, 0);
        assert!(plan.entries.is_empty());
    }

    // Two-way conflict: change the remote version and the local file after the
    // baseline, then verify keep-both convergence preserves both contents.
    let remote_source_directory = tempfile::tempdir()?;
    let remote_source = remote_source_directory.path().join("remote-version.txt");
    let remote_bytes = format!("remote conflict version {expected}");
    fs::write(&remote_source, &remote_bytes)?;
    let remote_sha = sha256_file(&remote_source)?;
    let uploads = root.join("telegram/uploads");
    fs::create_dir_all(&uploads)?;
    let conflict_receipt = uploads.join("sync-conflict-remote.json");
    let space_path = root.join("telegram/space.json");
    let catalogue_path = root.join("telegram/catalogue.json");
    let stored = desktop::store(
        &library,
        &root,
        &credentials,
        &space_path,
        &catalogue_path,
        &remote_path,
        &conflict_receipt,
        &remote_source,
        8 * 1024 * 1024,
        None,
        locale,
        None,
        Some(Arc::new(AtomicBool::new(false))),
    )?;
    assert_eq!(stored["status"], "stored");
    let local_conflict_bytes = format!("local conflict version {expected}");
    fs::write(&local, &local_conflict_bytes)?;
    let local_conflict_sha = sha256_file(&local)?;
    {
        let mut engine = tele_drive_core::Engine::open(&root)?;
        engine.save_sync_profile(
            Some(profile_id),
            &tele_drive_core::SyncProfileInput {
                name: "real-backup".into(),
                local_root: source.to_string_lossy().into_owned(),
                destination_root: format!("/{directory}/SyncTest"),
                mode: tele_drive_core::SyncMode::TwoWay,
                allow_delete: true,
                allow_mass_delete: true,
                interval_seconds: None,
                schedule_time: None,
                schedule_cron: None,
                include_patterns: Vec::new(),
                exclude_patterns: Vec::new(),
                enabled: false,
            },
        )?;
    }
    let conflict_report = desktop::run_sync(
        &library,
        &root,
        &credentials,
        profile_id,
        false,
        8 * 1024 * 1024,
        None,
        locale,
        None,
        Some(Arc::new(AtomicBool::new(false))),
    )?;
    assert_eq!(conflict_report["status"], "completed");
    assert_eq!(conflict_report["run"]["conflicts"], 1);
    assert_eq!(conflict_report["entries"][0]["action"], "conflict");
    assert_eq!(conflict_report["entries"][0]["status"], "done");
    assert_eq!(fs::read(&local)?, remote_bytes.as_bytes());
    let conflict_copy = fs::read_dir(&source)?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .find(|path| path != &local)
        .ok_or("missing local conflict copy")?;
    assert_eq!(fs::read(&conflict_copy)?, local_conflict_bytes.as_bytes());
    {
        let mut engine = tele_drive_core::Engine::open(&root)?;
        let versions = engine.latest_remote_versions()?;
        assert!(
            versions
                .iter()
                .any(|version| version.path == remote_path && version.content_sha256 == remote_sha)
        );
        assert!(versions.iter().any(|version| {
            version.path.starts_with(&format!("/{directory}/SyncTest/"))
                && version.path != remote_path
                && version.content_sha256 == local_conflict_sha
        }));
        let states = engine.sync_states(profile_id)?;
        assert_eq!(states.len(), 2);
        let plan = engine.plan_sync(profile_id, false)?;
        assert_eq!(plan.run.status, tele_drive_core::SyncRunStatus::Planned);
        assert_eq!(plan.run.uploads, 0);
        assert_eq!(plan.run.downloads, 0);
        assert_eq!(plan.run.conflicts, 0);
        assert!(plan.entries.is_empty());
    }
    Ok(())
}

#[cfg(all(windows, target_arch = "x86_64", feature = "mount"))]
#[test]
#[ignore = "Requires WinFsp and a free drive letter; run explicitly with --ignored"]
fn desktop_mount_serves_until_stop() -> Result<(), Box<dyn Error>> {
    use std::io::{Seek, SeekFrom, Write};
    use tele_drive_core::{Engine, TrashKind};
    let directory = tempfile::tempdir()?;
    let root = directory.path().join("repository");
    let source = directory.path().join("mount-source.bin");
    fs::write(&source, b"original content")?;
    {
        let mut engine = Engine::open(&root)?;
        let task = engine.enqueue(&source, "/Docs/demo.bin", 1024)?;
        engine.run(task.id, None)?;
    }
    let mountpoint = (b'T'..=b'Z')
        .map(|letter| format!("{}:", char::from(letter)))
        .find(|drive| !Path::new(&format!("{drive}\\")).exists())
        .ok_or("no free test drive letter")?;
    let engine = Engine::open(&root)?;
    let stop = Arc::new(AtomicBool::new(false));
    let stop_thread = stop.clone();
    let mountpoint_thread = mountpoint.clone();
    let (ready_tx, ready_rx) = std::sync::mpsc::sync_channel::<Result<(), String>>(1);
    let handle = std::thread::spawn(move || {
        tele_drive_cli::mount::serve_until(
            engine,
            &mountpoint_thread,
            || {
                let _ = ready_tx.send(Ok(()));
            },
            || stop_thread.load(Ordering::Relaxed),
        )
        .map_err(|error| error.to_string())
    });
    ready_rx
        .recv_timeout(std::time::Duration::from_secs(20))
        .map_err(|_| "mount timed out")??;
    let mounted = PathBuf::from(format!("{mountpoint}\\"));
    assert_eq!(
        fs::read(mounted.join("Docs/demo.bin"))?,
        b"original content"
    );

    // Create, random write with a gap, truncate and flush a new file.
    let new_file = mounted.join("Docs/new.txt");
    fs::write(&new_file, b"hello")?;
    assert_eq!(fs::read(&new_file)?, b"hello");
    {
        let mut file = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&new_file)?;
        file.seek(SeekFrom::Start(10))?;
        file.write_all(b"world")?;
        file.sync_all()?;
    }
    assert_eq!(fs::read(&new_file)?, b"hello\0\0\0\0\0world");
    {
        let file = fs::OpenOptions::new().write(true).open(&new_file)?;
        file.set_len(5)?;
    }
    assert_eq!(fs::read(&new_file)?, b"hello");

    // Editor-style temp file renamed over the target.
    fs::write(mounted.join("Docs/doc.txt"), b"old")?;
    fs::write(mounted.join("Docs/.doc.tmp"), b"new")?;
    fs::rename(mounted.join("Docs/.doc.tmp"), mounted.join("Docs/doc.txt"))?;
    assert_eq!(fs::read(mounted.join("Docs/doc.txt"))?, b"new");
    {
        let file = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(mounted.join("Docs/doc.txt"))?;
        file.sync_all()?;
    }

    // Overwrite an existing completed file through the staging overlay.
    fs::write(mounted.join("Docs/demo.bin"), b"changed content")?;
    assert_eq!(fs::read(mounted.join("Docs/demo.bin"))?, b"changed content");
    {
        let file = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(mounted.join("Docs/demo.bin"))?;
        file.sync_all()?;
    }

    // Explorer-style copy, cancel and name collision semantics.
    let copy_source = mounted.join("Docs/copy-source.bin");
    let payload: Vec<u8> = (0..131072).map(|index| (index % 251) as u8).collect();
    fs::write(&copy_source, &payload)?;
    let copy_target = mounted.join("Docs/copy-target.bin");
    fs::copy(&copy_source, &copy_target)?;
    assert_eq!(fs::read(&copy_target)?, payload);
    // "Don't replace" / create-new collision must fail and keep the target.
    assert!(
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&copy_target)
            .is_err()
    );
    assert_eq!(fs::read(&copy_target)?, payload);
    // Explorer "keep both" creates a distinct numbered destination.
    let copy_second = mounted.join("Docs/copy-target (2).bin");
    fs::copy(&copy_source, &copy_second)?;
    assert_eq!(fs::read(&copy_second)?, payload);
    // Cancelling a copy removes the partial destination and preserves source.
    let cancelled = mounted.join("Docs/cancel-copy.bin");
    {
        let mut file = fs::File::create(&cancelled)?;
        file.write_all(&payload[..4096])?;
    }
    fs::remove_file(&cancelled)?;
    assert!(!cancelled.exists());
    assert_eq!(fs::read(&copy_source)?, payload);
    // "Replace" overwrites the target content.
    fs::write(&copy_target, b"replaced")?;
    assert_eq!(fs::read(&copy_target)?, b"replaced");

    // Directory create, nested file, directory rename, file delete and
    // empty directory delete.
    fs::create_dir(mounted.join("NewFolder"))?;
    assert!(mounted.join("NewFolder").is_dir());
    fs::write(mounted.join("NewFolder/a.txt"), b"nested")?;
    fs::rename(mounted.join("NewFolder"), mounted.join("RenamedFolder"))?;
    assert_eq!(fs::read(mounted.join("RenamedFolder/a.txt"))?, b"nested");
    fs::remove_file(mounted.join("RenamedFolder/a.txt"))?;
    assert!(!mounted.join("RenamedFolder/a.txt").exists());
    fs::remove_dir(mounted.join("RenamedFolder"))?;
    assert!(!mounted.join("RenamedFolder").exists());
    fs::remove_file(&new_file)?;
    assert!(!new_file.exists());

    stop.store(true, Ordering::Relaxed);
    handle
        .join()
        .map_err(|_| "mount thread panicked")?
        .map_err(|error| -> Box<dyn Error> { error.into() })?;
    assert!(!Path::new(&format!("{mountpoint}\\")).exists());

    // Reopen the repository: original completed content is intact, while the
    // staged overlay keeps the flushed pending uploads.
    let engine = Engine::open(&root)?;
    assert_eq!(
        engine.read_range("/Docs/demo.bin", 0, 100)?,
        b"original content"
    );
    assert_eq!(
        engine.read_writable("/Docs/demo.bin", 0, 100)?,
        b"changed content"
    );
    let workspace = engine.workspace()?;
    assert_eq!(workspace.len(), 5, "unexpected staging: {workspace:?}");
    assert_eq!(
        engine.read_writable("/Docs/copy-source.bin", 0, 131072)?,
        payload
    );
    assert_eq!(
        engine.read_writable("/Docs/copy-target (2).bin", 0, 131072)?,
        payload
    );
    assert_eq!(
        engine.read_writable("/Docs/copy-target.bin", 0, 100)?,
        b"replaced"
    );
    let demo = engine
        .staged_file("/Docs/demo.bin")?
        .ok_or("missing demo staging")?;
    assert_eq!(demo.state, tele_drive_core::StagingState::Pending);
    assert_eq!(
        demo.sha256.as_deref(),
        Some(sha256_bytes(b"changed content").as_str())
    );
    let doc = engine
        .staged_file("/Docs/doc.txt")?
        .ok_or("missing doc staging")?;
    assert_eq!(doc.state, tele_drive_core::StagingState::Pending);
    assert_eq!(doc.sha256.as_deref(), Some(sha256_bytes(b"new").as_str()));

    // Drive deletions and editor replacements land in the recycle bin.
    let trash = engine.trash()?;
    assert_eq!(trash.len(), 5, "unexpected trash: {trash:?}");
    assert!(
        trash
            .iter()
            .any(|entry| entry.original_path == "/Docs/cancel-copy.bin")
    );
    assert!(
        trash
            .iter()
            .any(|entry| entry.original_path == "/Docs/new.txt" && entry.kind == TrashKind::File)
    );
    assert!(
        trash
            .iter()
            .any(|entry| entry.original_path == "/Docs/doc.txt" && entry.size == 3)
    );
    assert!(
        trash
            .iter()
            .any(|entry| entry.original_path == "/RenamedFolder/a.txt")
    );
    assert!(
        trash
            .iter()
            .any(|entry| entry.original_path == "/RenamedFolder"
                && entry.kind == TrashKind::Directory)
    );

    let mut engine = engine;
    let new_entry = trash
        .iter()
        .find(|entry| entry.original_path == "/Docs/new.txt")
        .ok_or("missing trashed new.txt")?;
    let restored = engine.restore_trash(new_entry.id, None)?;
    assert_eq!(restored.path, "/Docs/new.txt");
    assert_eq!(engine.read_writable("/Docs/new.txt", 0, 100)?, b"hello");
    let old_doc = trash
        .iter()
        .find(|entry| entry.original_path == "/Docs/doc.txt")
        .ok_or("missing replaced doc.txt")?;
    let restored = engine.restore_trash(old_doc.id, Some("/Docs/old-doc.txt"))?;
    assert_eq!(restored.path, "/Docs/old-doc.txt");
    assert_eq!(engine.read_writable("/Docs/old-doc.txt", 0, 100)?, b"old");
    assert_eq!(engine.trash()?.len(), 3);
    Ok(())
}

#[cfg(all(windows, target_arch = "x86_64", feature = "mount"))]
fn sha256_bytes(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}
