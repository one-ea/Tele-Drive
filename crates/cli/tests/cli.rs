use std::{
    error::Error,
    fs,
    process::{Command, Output},
};

use serde_json::Value;

fn run(root: &std::path::Path, args: &[&str]) -> Result<Output, Box<dyn Error>> {
    Ok(Command::new(env!("CARGO_BIN_EXE_tele-drive"))
        .env("TELE_DRIVE_LANG", "en")
        .arg("--data-dir")
        .arg(root)
        .args(args)
        .output()?)
}

fn successful_json(output: Output) -> Result<Value, Box<dyn Error>> {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(serde_json::from_slice(&output.stdout)?)
}

#[test]
fn sqlite_catalogue_roundtrip_account_state_and_cache_policy_survive_processes()
-> Result<(), Box<dyn Error>> {
    let directory = tempfile::tempdir()?;
    let root = directory.path().join("repository");
    let unknown = successful_json(run(&root, &["account-state"])?)?;
    assert_eq!(unknown["authorization"], "unknown");
    assert!(!root.exists());
    let policy = successful_json(run(
        &root,
        &[
            "cache-policy",
            "--download-budget-bytes",
            "0",
            "--tdlib-budget-bytes",
            "1024",
        ],
    )?)?;
    assert_eq!(policy["download_budget_bytes"], 0);
    let saved: Value = serde_json::from_slice(&fs::read(root.join("cache-policy.json"))?)?;
    assert_eq!(saved, policy);
    let catalogue = directory.path().join("catalogue.json");
    fs::write(
        &catalogue,
        serde_json::to_vec(
            &serde_json::json!({"format":"tele-drive-catalogue","version":1,
        "directories":["/Documents/Empty"],"entries":[{"path":"/Documents/file.bin","version":1,
            "reference":{"name":"file.bin","chat_id":"-100","message_id":"123","sha256":"a".repeat(64),"content_sha256":"a".repeat(64),"multipart":false}}]}),
        )?,
    )?;
    successful_json(run(
        &root,
        &[
            "catalogue-import-local",
            catalogue.to_str().ok_or("catalogue")?,
        ],
    )?)?;
    successful_json(run(&root, &["move-directory", "/Documents", "/Archive"])?)?;
    let output = directory.path().join("export.json");
    successful_json(run(
        &root,
        &["catalogue-export-local", output.to_str().ok_or("output")?],
    )?)?;
    let index: Value = serde_json::from_slice(&fs::read(output)?)?;
    assert_eq!(index["entries"][0]["path"], "/Archive/file.bin");
    assert_eq!(index["entries"][0]["reference"]["message_id"], "123");
    assert!(
        index["directories"]
            .as_array()
            .ok_or("directories")?
            .contains(&Value::from("/Archive/Empty"))
    );
    Ok(())
}

#[test]
fn cli_trash_lists_restores_and_empties_entries() -> Result<(), Box<dyn Error>> {
    let directory = tempfile::tempdir()?;
    let root = directory.path().join("repository");
    {
        let mut engine = tele_drive_core::Engine::open(&root)?;
        engine.write_staged("/Docs/note.txt", 0, b"staged bytes")?;
        engine.flush_staged("/Docs/note.txt")?;
        engine.write_staged("/Docs/other.txt", 0, b"second payload")?;
        engine.flush_staged("/Docs/other.txt")?;
        engine.delete_writable("/Docs/note.txt")?;
        engine.delete_writable("/Docs/other.txt")?;
    }
    let trash = successful_json(run(&root, &["trash"])?)?;
    let entries = trash.as_array().ok_or("trash array")?;
    assert_eq!(entries.len(), 2);
    let note = entries
        .iter()
        .find(|entry| entry["original_path"] == "/Docs/note.txt")
        .ok_or("missing note trash entry")?;
    let other = entries
        .iter()
        .find(|entry| entry["original_path"] == "/Docs/other.txt")
        .ok_or("missing other trash entry")?;
    let note_id = note["id"].as_i64().ok_or("note id")?.to_string();
    let other_id = other["id"].as_i64().ok_or("other id")?.to_string();

    let restored = successful_json(run(&root, &["restore-trash", &note_id])?)?;
    assert_eq!(restored["kind"], "file");
    assert_eq!(restored["path"], "/Docs/note.txt");
    let missing = run(&root, &["restore-trash", &note_id])?;
    assert!(!missing.status.success());

    let moved = successful_json(run(
        &root,
        &[
            "restore-trash",
            &other_id,
            "--destination",
            "/Archive/other.txt",
        ],
    )?)?;
    assert_eq!(moved["path"], "/Archive/other.txt");
    let empty = successful_json(run(&root, &["trash"])?)?;
    assert_eq!(empty.as_array().map(Vec::len), Some(0));

    {
        let mut engine = tele_drive_core::Engine::open(&root)?;
        assert_eq!(
            engine.read_writable("/Docs/note.txt", 0, 100)?,
            b"staged bytes"
        );
        assert_eq!(
            engine.read_writable("/Archive/other.txt", 0, 100)?,
            b"second payload"
        );
        engine.write_staged("/Docs/temp.txt", 0, b"temp")?;
        engine.delete_writable("/Docs/temp.txt")?;
    }
    let emptied = successful_json(run(&root, &["empty-trash"])?)?;
    assert_eq!(emptied["removed"], 1);
    let empty = successful_json(run(&root, &["trash"])?)?;
    assert_eq!(empty.as_array().map(Vec::len), Some(0));
    Ok(())
}

#[test]
fn cache_policy_extended_fields_and_maintain_prune_repository() -> Result<(), Box<dyn Error>> {
    let directory = tempfile::tempdir()?;
    let root = directory.path().join("repository");
    {
        let mut engine = tele_drive_core::Engine::open(&root)?;
        engine.write_staged("/Docs/uploaded.txt", 0, b"uploaded")?;
        let flushed = engine.flush_staged("/Docs/uploaded.txt")?;
        let digest = flushed.sha256.ok_or("missing digest")?;
        engine.mark_staged_uploaded("/Docs/uploaded.txt", &digest)?;
        engine.write_staged("/Docs/pending.txt", 0, b"pending")?;
        engine.flush_staged("/Docs/pending.txt")?;
        engine.write_staged("/Docs/deleted.txt", 0, b"deleted")?;
        engine.flush_staged("/Docs/deleted.txt")?;
        engine.delete_writable("/Docs/deleted.txt")?;
        engine.import_remote_index(
            &[],
            &[
                tele_drive_core::RemoteVersion {
                    path: "/Docs/history.bin".into(),
                    version: 1,
                    chat_id: -100,
                    message_id: 10,
                    sha256: "a".repeat(64),
                    content_sha256: "a".repeat(64),
                    multipart: false,
                    encrypted: false,
                },
                tele_drive_core::RemoteVersion {
                    path: "/Docs/history.bin".into(),
                    version: 2,
                    chat_id: -100,
                    message_id: 11,
                    sha256: "b".repeat(64),
                    content_sha256: "b".repeat(64),
                    multipart: false,
                    encrypted: false,
                },
            ],
        )?;
    }
    let policy = successful_json(run(
        &root,
        &[
            "cache-policy",
            "--download-budget-bytes",
            "0",
            "--upload-staging-max-age-seconds",
            "0",
            "--upload-staging-budget-bytes",
            "0",
            "--trash-max-age-seconds",
            "0",
            "--trash-max-bytes",
            "0",
            "--history-keep-versions",
            "1",
            "--refresh-recovery-package",
        ],
    )?)?;
    assert_eq!(policy["upload_staging_budget_bytes"], 0);
    assert_eq!(policy["trash_max_age_seconds"], 0);
    assert_eq!(policy["trash_max_bytes"], 0);
    assert_eq!(policy["history_keep_versions"], 1);
    assert_eq!(policy["refresh_recovery_package"], true);
    let invalid = run(
        &root,
        &["cache-policy", "--trash-max-age-seconds", "999999999"],
    )?;
    assert!(!invalid.status.success());
    let invalid_history = run(&root, &["cache-policy", "--history-keep-versions", "0"])?;
    assert!(!invalid_history.status.success());

    let report = successful_json(run(&root, &["maintain"])?)?;
    assert_eq!(report["status"], "maintained");
    assert_eq!(report["repository"]["removed_staging_entries"], 1);
    assert_eq!(report["repository"]["removed_trash_entries"], 1);
    assert_eq!(report["history"]["keep_versions"], 1);
    assert_eq!(report["history"]["removed_versions"], 1);
    assert_eq!(report["recovery_package"]["status"], "exported");
    assert_eq!(report["recovery_package"]["files"], 1);
    assert_eq!(report["downloads"]["budget_bytes"], 0);
    assert!(report["multipart_staging"].is_object());
    let package: Value =
        serde_json::from_slice(&fs::read(root.join("telegram/recovery-package.json"))?)?;
    assert_eq!(package["files"][0]["name"], "Docs/history.bin");
    assert_eq!(package["files"][0]["message_id"], "11");
    let repeated = successful_json(run(&root, &["maintain"])?)?;
    assert_eq!(repeated["recovery_package"]["status"], "exported");
    assert_eq!(repeated["history"]["removed_versions"], 0);

    let engine = tele_drive_core::Engine::open(&root)?;
    assert!(engine.staged_file("/Docs/uploaded.txt")?.is_none());
    assert!(engine.staged_file("/Docs/deleted.txt")?.is_none());
    assert!(engine.staged_file("/Docs/pending.txt")?.is_some());
    assert!(engine.trash()?.is_empty());
    Ok(())
}

#[test]
fn cli_imported_list_and_telegram_import_validation() -> Result<(), Box<dyn Error>> {
    let directory = tempfile::tempdir()?;
    let root = directory.path().join("repository");
    {
        let mut engine = tele_drive_core::Engine::open(&root)?;
        engine.import_candidates(
            "/Imported",
            &[tele_drive_core::ImportCandidate {
                source_kind: tele_drive_core::ImportSourceKind::Saved,
                source_title: "Saved Messages".into(),
                chat_id: 42,
                message_id: 10,
                file_id: 100,
                original_name: "CON.txt".into(),
                size: 12,
                source_date: Some(1_760_000_000),
                status: tele_drive_core::ImportStatus::Available,
                last_error: None,
            }],
        )?;
    }
    let list = successful_json(run(&root, &["imported-list"])?)?;
    let entries = list.as_array().ok_or("imported list")?;
    assert_eq!(entries.len(), 1);
    assert_eq!(
        entries[0]["mapped_path"],
        "/Imported/Saved Messages/_CON.txt"
    );
    assert_eq!(entries[0]["original_name"], "CON.txt");
    assert_eq!(entries[0]["status"], "available");
    let relinked = successful_json(run(
        &root,
        &[
            "imported-relink",
            "1",
            "--chat",
            "-100",
            "--message",
            "11",
            "--file-id",
            "101",
        ],
    )?)?;
    assert_eq!(relinked["chat_id"], -100);
    assert_eq!(relinked["message_id"], 11);
    assert_eq!(relinked["file_id"], 101);
    assert_eq!(relinked["mapped_path"], "/Imported/Saved Messages/_CON.txt");
    assert_eq!(relinked["status"], "available");
    let invalid = run(
        &root,
        &[
            "telegram-import",
            "--tdlib",
            "missing-tdlib.dll",
            "--saved",
            "--destination",
            "relative",
        ],
    )?;
    assert!(!invalid.status.success());
    let existing = directory.path().join("existing.bin");
    fs::write(&existing, b"keep")?;
    let conflict = run(
        &root,
        &[
            "imported-download",
            "--tdlib",
            "missing-tdlib.dll",
            "1",
            existing.to_str().ok_or("existing path")?,
        ],
    )?;
    assert!(!conflict.status.success());
    assert_eq!(fs::read(&existing)?, b"keep");
    let bad_id = run(
        &root,
        &[
            "imported-download",
            "--tdlib",
            "missing-tdlib.dll",
            "0",
            directory
                .path()
                .join("new.bin")
                .to_str()
                .ok_or("new path")?,
        ],
    )?;
    assert!(!bad_id.status.success());
    Ok(())
}

#[test]
fn cli_sync_profiles_plan_runs_and_remove() -> Result<(), Box<dyn Error>> {
    let directory = tempfile::tempdir()?;
    let root = directory.path().join("repository");
    let source = directory.path().join("source");
    fs::create_dir_all(&source)?;
    fs::write(source.join("new.txt"), b"hello sync")?;
    fs::write(source.join("skip.tmp"), b"excluded by filter")?;
    {
        let mut engine = tele_drive_core::Engine::open(&root)?;
        engine.import_remote_index(
            &[],
            &[tele_drive_core::RemoteVersion {
                path: "/Backup/Docs/remote.txt".into(),
                version: 1,
                chat_id: -100,
                message_id: 10,
                sha256: "a".repeat(64),
                content_sha256: "a".repeat(64),
                multipart: false,
                encrypted: false,
            }],
        )?;
    }
    let profile = successful_json(run(
        &root,
        &[
            "sync-profile-set",
            "--name",
            "backup-docs",
            "--local-root",
            source.to_str().ok_or("source path")?,
            "--destination",
            "/Backup/Docs",
            "--mode",
            "backup",
            "--schedule-time",
            "03:30",
            "--schedule-cron",
            "0 3 * * 1-5",
            "--include",
            "*.txt",
            "--exclude",
            "*.tmp",
        ],
    )?)?;
    assert_eq!(profile["mode"], "backup");
    assert_eq!(profile["destination_root"], "/Backup/Docs");
    assert_eq!(profile["schedule_time"], "03:30");
    assert_eq!(profile["schedule_cron"], "0 3 * * 1-5");
    assert_eq!(profile["include_patterns"], serde_json::json!(["*.txt"]));
    assert_eq!(profile["exclude_patterns"], serde_json::json!(["*.tmp"]));
    let invalid_schedule = run(
        &root,
        &[
            "sync-profile-set",
            "--name",
            "invalid-schedule",
            "--local-root",
            source.to_str().ok_or("source path")?,
            "--destination",
            "/Backup/Docs",
            "--mode",
            "backup",
            "--schedule-time",
            "25:00",
        ],
    )?;
    assert!(!invalid_schedule.status.success());
    let invalid_cron = run(
        &root,
        &[
            "sync-profile-set",
            "--name",
            "invalid-cron",
            "--local-root",
            source.to_str().ok_or("source path")?,
            "--destination",
            "/Backup/Docs",
            "--mode",
            "backup",
            "--schedule-cron",
            "61 3 * * *",
        ],
    )?;
    assert!(!invalid_cron.status.success());
    let id = profile["id"].as_i64().ok_or("profile id")?;
    let profiles = successful_json(run(&root, &["sync-profiles"])?)?;
    assert_eq!(profiles.as_array().map(Vec::len), Some(1));
    let plan = successful_json(run(&root, &["sync-plan", &id.to_string()])?)?;
    assert_eq!(plan["run"]["status"], "planned");
    assert_eq!(plan["run"]["uploads"], 1);
    let entries = plan["entries"].as_array().ok_or("entries")?;
    assert!(
        entries
            .iter()
            .any(|entry| entry["action"] == "upload" && entry["relative_path"] == "new.txt")
    );
    assert!(
        entries
            .iter()
            .all(|entry| entry["relative_path"] != "skip.tmp")
    );
    let runs = successful_json(run(&root, &["sync-runs", "--profile", &id.to_string()])?)?;
    assert_eq!(runs.as_array().map(Vec::len), Some(1));
    let removed = successful_json(run(&root, &["sync-profile-remove", &id.to_string()])?)?;
    assert_eq!(removed["status"], "deleted");
    let profiles = successful_json(run(&root, &["sync-profiles"])?)?;
    assert_eq!(profiles.as_array().map(Vec::len), Some(0));
    Ok(())
}

#[test]
fn cli_crypto_vault_encrypt_range_decrypt_export_and_rotate() -> Result<(), Box<dyn Error>> {
    let directory = tempfile::tempdir()?;
    let root = directory.path().join("data");
    let key = directory.path().join("vault.json");
    let exported = directory.path().join("recovery.json");
    let source = directory.path().join("source.bin");
    let encrypted = directory.path().join("source.enc");
    let decrypted = directory.path().join("decrypted.bin");
    let range_out = directory.path().join("range.bin");
    let plaintext: Vec<u8> = (0..5000_u32).map(|index| (index % 251) as u8).collect();
    fs::write(&source, &plaintext)?;
    let run_crypto = |args: &[&str], extra: &[(&str, &str)]| -> Result<Output, Box<dyn Error>> {
        let mut command = Command::new(env!("CARGO_BIN_EXE_tele-drive"));
        command
            .env("TELE_DRIVE_LANG", "en")
            .env("TELE_DRIVE_VAULT_PASSPHRASE", "test passphrase")
            .arg("--data-dir")
            .arg(&root)
            .args(args);
        for (name, value) in extra {
            command.env(name, value);
        }
        Ok(command.output()?)
    };
    let key_text = key.to_string_lossy().to_string();
    let exported_text = exported.to_string_lossy().to_string();
    let source_text = source.to_string_lossy().to_string();
    let encrypted_text = encrypted.to_string_lossy().to_string();
    let decrypted_text = decrypted.to_string_lossy().to_string();
    let range_text = range_out.to_string_lossy().to_string();
    let created = successful_json(run_crypto(&["crypto-init", &key_text], &[])?)?;
    assert_eq!(created["status"], "created");
    assert!(!fs::read_to_string(&key)?.contains("test passphrase"));
    let report = successful_json(run_crypto(
        &[
            "crypto-encrypt",
            &key_text,
            "--chunk-size",
            "1024",
            &source_text,
            &encrypted_text,
        ],
        &[],
    )?)?;
    assert_eq!(report["chunk_count"], 5);
    assert_eq!(report["original_size"], 5000);
    successful_json(run_crypto(
        &[
            "crypto-range",
            &key_text,
            &encrypted_text,
            "1000",
            "100",
            "--output",
            &range_text,
        ],
        &[],
    )?)?;
    assert_eq!(fs::read(&range_out)?, plaintext[1000..1100]);
    successful_json(run_crypto(
        &[
            "crypto-decrypt",
            &key_text,
            &encrypted_text,
            &decrypted_text,
        ],
        &[],
    )?)?;
    assert_eq!(fs::read(&decrypted)?, plaintext);
    successful_json(run_crypto(
        &["crypto-export", &key_text, &exported_text],
        &[],
    )?)?;
    assert!(exported.exists());
    successful_json(run_crypto(
        &["crypto-change-passphrase", &key_text],
        &[("TELE_DRIVE_NEW_VAULT_PASSPHRASE", "new passphrase")],
    )?)?;
    let old_pass = run_crypto(
        &[
            "crypto-decrypt",
            &key_text,
            &encrypted_text,
            &directory.path().join("old.bin").to_string_lossy(),
        ],
        &[],
    )?;
    assert!(!old_pass.status.success());
    let new_decrypted = directory.path().join("new.bin");
    let new_decrypted_text = new_decrypted.to_string_lossy().to_string();
    successful_json(run_crypto(
        &[
            "crypto-decrypt",
            &key_text,
            &encrypted_text,
            &new_decrypted_text,
        ],
        &[("TELE_DRIVE_VAULT_PASSPHRASE", "new passphrase")],
    )?)?;
    assert_eq!(fs::read(&new_decrypted)?, plaintext);
    let mut tampered = fs::read(&encrypted)?;
    let last = tampered.len() - 1;
    tampered[last] ^= 0xff;
    fs::write(&encrypted, &tampered)?;
    let failed = run_crypto(
        &[
            "crypto-decrypt",
            &key_text,
            &encrypted_text,
            &directory.path().join("bad.bin").to_string_lossy(),
        ],
        &[("TELE_DRIVE_VAULT_PASSPHRASE", "new passphrase")],
    )?;
    assert!(!failed.status.success());
    Ok(())
}

#[test]
fn cli_content_backup_export_verify_and_restore() -> Result<(), Box<dyn Error>> {
    let directory = tempfile::tempdir()?;
    let root = directory.path().join("repository");
    let backup = directory.path().join("content-backup");
    {
        let mut engine = tele_drive_core::Engine::open(&root)?;
        engine.write_staged("/Docs/note.txt", 0, b"independent backup bytes")?;
    }
    let exported = successful_json(run(
        &root,
        &[
            "content-backup-export",
            backup.to_str().ok_or("backup path")?,
        ],
    )?)?;
    assert_eq!(exported["files"], 1);
    assert_eq!(exported["bytes"], 24);
    let coverage = successful_json(run(&root, &["content-backup-coverage"])?)?;
    assert_eq!(coverage["local_files"], 1);
    assert_eq!(coverage["local_bytes"], 24);
    assert_eq!(coverage["remote_references"], 0);
    assert_eq!(coverage["coverage_basis_points"], 10_000);
    let audit = successful_json(run(&root, &["backup-audit"])?)?;
    assert_eq!(audit["coverage"]["local_files"], 1);
    assert!(audit["second_administrator"].is_null());
    assert_eq!(audit["remote_mutations_performed"], false);
    assert_eq!(audit["status"], "ok");
    let empty_history = successful_json(run(&root, &["backup-audit-history"])?)?;
    assert_eq!(empty_history.as_array().map(Vec::len), Some(0));
    let recorded = successful_json(run(&root, &["backup-audit", "--record"])?)?;
    assert_eq!(recorded["run"]["status"], "ok");
    let history = successful_json(run(&root, &["backup-audit-history"])?)?;
    assert_eq!(history.as_array().map(Vec::len), Some(1));
    assert_eq!(history[0]["local_files"], 1);
    let schedule = successful_json(run(
        &root,
        &[
            "backup-audit-schedule-set",
            "--name",
            "nightly-audit",
            "--chat",
            "-100123",
            "--user-id",
            "42",
            "--interval-seconds",
            "3600",
        ],
    )?)?;
    assert_eq!(schedule["id"], 1);
    assert_eq!(schedule["enabled"], true);
    let schedules = successful_json(run(&root, &["backup-audit-schedule-list"])?)?;
    assert_eq!(schedules.as_array().map(Vec::len), Some(1));
    let invalid_schedule = run(
        &root,
        &[
            "backup-audit-schedule-set",
            "--name",
            "invalid",
            "--chat",
            "-100123",
            "--user-id",
            "0",
        ],
    )?;
    assert!(!invalid_schedule.status.success());
    let removed = successful_json(run(&root, &["backup-audit-schedule-remove", "1"])?)?;
    assert_eq!(removed["status"], "deleted");
    let verified = successful_json(run(
        &directory.path().join("empty-data"),
        &[
            "content-backup-verify",
            backup.to_str().ok_or("backup path")?,
        ],
    )?)?;
    assert_eq!(verified["valid"], true);
    let restored_root = directory.path().join("restored");
    let restored = successful_json(run(
        &restored_root,
        &[
            "content-backup-restore",
            backup.to_str().ok_or("backup path")?,
        ],
    )?)?;
    assert_eq!(restored["restored"], 1);
    let engine = tele_drive_core::Engine::open(&restored_root)?;
    assert_eq!(
        engine.read_writable("/Docs/note.txt", 0, 100)?,
        b"independent backup bytes"
    );
    Ok(())
}

#[test]
fn cli_encrypted_content_backup_export_verify_and_restore() -> Result<(), Box<dyn Error>> {
    let directory = tempfile::tempdir()?;
    let root = directory.path().join("repository");
    let restored_root = directory.path().join("restored");
    let backup = directory.path().join("encrypted-backup");
    let key = directory.path().join("vault.json");
    {
        let mut engine = tele_drive_core::Engine::open(&root)?;
        engine.write_staged("/Docs/secret.txt", 0, b"encrypted cli backup content")?;
    }
    let run_with_vault =
        |data_dir: &std::path::Path, args: &[&str]| -> Result<Output, Box<dyn Error>> {
            Ok(Command::new(env!("CARGO_BIN_EXE_tele-drive"))
                .env("TELE_DRIVE_LANG", "en")
                .env("TELE_DRIVE_VAULT_PASSPHRASE", "backup passphrase")
                .arg("--data-dir")
                .arg(data_dir)
                .args(args)
                .output()?)
        };
    let key_text = key.to_string_lossy().to_string();
    let backup_text = backup.to_string_lossy().to_string();
    successful_json(run_with_vault(&root, &["crypto-init", &key_text])?)?;
    let exported = successful_json(run_with_vault(
        &root,
        &[
            "content-backup-export-encrypted",
            &key_text,
            "--chunk-size",
            "8",
            &backup_text,
        ],
    )?)?;
    assert_eq!(exported["files"], 1);
    let verified = successful_json(run_with_vault(
        &directory.path().join("empty"),
        &["content-backup-verify-encrypted", &key_text, &backup_text],
    )?)?;
    assert_eq!(verified["valid"], true);
    let restored = successful_json(run_with_vault(
        &restored_root,
        &["content-backup-restore-encrypted", &key_text, &backup_text],
    )?)?;
    assert_eq!(restored["restored"], 1);
    let engine = tele_drive_core::Engine::open(&restored_root)?;
    assert_eq!(
        engine.read_writable("/Docs/secret.txt", 0, 100)?,
        b"encrypted cli backup content"
    );
    let manifest: Value = serde_json::from_slice(&fs::read(backup.join("manifest.json"))?)?;
    let tampered = backup.join(
        manifest["files"][0]["backup_name"]
            .as_str()
            .ok_or("backup name")?,
    );
    let mut bytes = fs::read(&tampered)?;
    let last = bytes.len() - 1;
    bytes[last] ^= 0xff;
    fs::write(&tampered, bytes)?;
    let verified = successful_json(run_with_vault(
        &directory.path().join("empty"),
        &["content-backup-verify-encrypted", &key_text, &backup_text],
    )?)?;
    assert_eq!(verified["valid"], false);
    Ok(())
}

#[test]
fn cli_encryption_configuration_enable_disable_and_status() -> Result<(), Box<dyn Error>> {
    let directory = tempfile::tempdir()?;
    let root = directory.path().join("repository");
    let vault = directory.path().join("vault.json");
    let status = successful_json(run(&root, &["encryption-status"])?)?;
    assert_eq!(status["configured"], false);
    assert_eq!(status["enabled"], false);
    let key_text = vault.to_string_lossy().to_string();
    let init = Command::new(env!("CARGO_BIN_EXE_tele-drive"))
        .env("TELE_DRIVE_LANG", "en")
        .env("TELE_DRIVE_VAULT_PASSPHRASE", "encryption test passphrase")
        .arg("--data-dir")
        .arg(&root)
        .args(["crypto-init", &key_text])
        .output()?;
    successful_json(init)?;
    let enabled = successful_json(run(
        &root,
        &[
            "encryption-enable",
            "--vault",
            &key_text,
            "--chunk-size",
            "4096",
        ],
    )?)?;
    assert_eq!(enabled["configured"], true);
    assert_eq!(enabled["enabled"], true);
    assert_eq!(enabled["vault_present"], true);
    assert_eq!(enabled["chunk_size"], 4096);
    let disabled = successful_json(run(&root, &["encryption-disable"])?)?;
    assert_eq!(disabled["enabled"], false);
    let invalid = run(
        &root,
        &[
            "encryption-enable",
            "--vault",
            &key_text,
            "--chunk-size",
            "0",
        ],
    )?;
    assert!(!invalid.status.success());
    let missing_vault = run(
        &root,
        &[
            "encryption-enable",
            "--vault",
            directory
                .path()
                .join("missing.json")
                .to_string_lossy()
                .as_ref(),
        ],
    )?;
    assert!(!missing_vault.status.success());
    let key =
        tele_drive_cli::encryption::unlock_with_passphrase(&root, "encryption test passphrase")?
            .ok_or("missing unlocked key")?;
    assert!(tele_drive_cli::encryption::unlock_with_passphrase(&root, "wrong passphrase").is_err());
    assert!(tele_drive_cli::encryption::upload_encryption_with_key(&root, Some(&key))?.is_none());
    let _ = successful_json(run(
        &root,
        &[
            "encryption-enable",
            "--vault",
            &key_text,
            "--chunk-size",
            "4096",
        ],
    )?)?;
    let (resolved, chunk_size) =
        tele_drive_cli::encryption::upload_encryption_with_key(&root, Some(&key))?
            .ok_or("missing upload encryption settings")?;
    assert_eq!(resolved, key);
    assert_eq!(chunk_size, 4096);
    assert!(tele_drive_cli::encryption::upload_encryption_with_key(&root, None).is_err());
    Ok(())
}

#[test]
fn cli_local_content_chunks_are_encrypted_and_require_passphrase() -> Result<(), Box<dyn Error>> {
    let directory = tempfile::tempdir()?;
    let root = directory.path().join("repository");
    let vault = directory.path().join("vault.json");
    let source = directory.path().join("local.bin");
    let output = directory.path().join("read.bin");
    let plaintext: Vec<u8> = (0..5000_u32).map(|value| (value % 251) as u8).collect();
    fs::write(&source, &plaintext)?;
    let run_with_passphrase =
        |args: &[&str], passphrase: Option<&str>| -> Result<Output, Box<dyn Error>> {
            let mut command = Command::new(env!("CARGO_BIN_EXE_tele-drive"));
            command
                .env("TELE_DRIVE_LANG", "en")
                .arg("--data-dir")
                .arg(&root)
                .args(args);
            if let Some(passphrase) = passphrase {
                command.env("TELE_DRIVE_VAULT_PASSPHRASE", passphrase);
            } else {
                command.env_remove("TELE_DRIVE_VAULT_PASSPHRASE");
            }
            Ok(command.output()?)
        };
    let vault_arg = vault.to_string_lossy().to_string();
    let source_arg = source.to_string_lossy().to_string();
    let output_arg = output.to_string_lossy().to_string();
    successful_json(run_with_passphrase(
        &["crypto-init", &vault_arg],
        Some("cli local passphrase"),
    )?)?;
    // Upload a legacy plaintext local task before encryption is enabled.
    let legacy_task = successful_json(run_with_passphrase(
        &[
            "enqueue",
            &source_arg,
            "/Docs/local.bin",
            "--chunk-size",
            "1024",
        ],
        None,
    )?)?;
    let legacy_id = legacy_task["id"].to_string();
    let legacy_completed = successful_json(run_with_passphrase(&["run", &legacy_id], None)?)?;
    assert_eq!(legacy_completed["task"]["state"], "completed");
    let legacy_blobs: Vec<_> = fs::read_dir(root.join("blobs"))?.collect::<Result<Vec<_>, _>>()?;
    assert!(!legacy_blobs.is_empty());
    assert!(
        legacy_blobs
            .iter()
            .all(|blob| fs::read(blob.path()).is_ok_and(|bytes| !bytes.starts_with(b"TDENC1")))
    );
    successful_json(run_with_passphrase(
        &[
            "encryption-enable",
            "--vault",
            &vault_arg,
            "--chunk-size",
            "1024",
        ],
        None,
    )?)?;
    let migrated = successful_json(run_with_passphrase(
        &["encryption-encrypt-local"],
        Some("cli local passphrase"),
    )?)?;
    assert!(migrated["blobs_encrypted"].as_u64().unwrap_or(0) >= 1);
    assert_eq!(migrated["staging_encrypted"], 0);
    let task = successful_json(run_with_passphrase(
        &[
            "enqueue",
            &source_arg,
            "/Docs/local-new.bin",
            "--chunk-size",
            "1024",
        ],
        Some("cli local passphrase"),
    )?)?;
    let task_id = task["id"].to_string();
    let completed = successful_json(run_with_passphrase(
        &["run", &task_id],
        Some("cli local passphrase"),
    )?)?;
    assert_eq!(completed["task"]["state"], "completed");
    let blobs: Vec<_> = fs::read_dir(root.join("blobs"))?.collect::<Result<Vec<_>, _>>()?;
    assert!(!blobs.is_empty());
    for blob in blobs {
        assert!(fs::read(blob.path())?.starts_with(b"TDENC1"));
    }
    let repeated = successful_json(run_with_passphrase(
        &["encryption-encrypt-local"],
        Some("cli local passphrase"),
    )?)?;
    assert_eq!(repeated["blobs_encrypted"], 0);
    assert_eq!(repeated["staging_encrypted"], 0);
    let read = run_with_passphrase(
        &[
            "read",
            "/Docs/local.bin",
            "--offset",
            "0",
            "--length",
            "5000",
            "--output",
            &output_arg,
        ],
        Some("cli local passphrase"),
    )?;
    assert!(
        read.status.success(),
        "{}",
        String::from_utf8_lossy(&read.stderr)
    );
    assert_eq!(fs::read(&output)?, plaintext);
    let locked = run_with_passphrase(
        &[
            "read",
            "/Docs/local.bin",
            "--offset",
            "0",
            "--length",
            "100",
            "--output",
            &directory.path().join("locked.bin").to_string_lossy(),
        ],
        None,
    )?;
    assert!(!locked.status.success());
    let wrong = run_with_passphrase(
        &[
            "read",
            "/Docs/local.bin",
            "--offset",
            "0",
            "--length",
            "100",
            "--output",
            &directory.path().join("wrong.bin").to_string_lossy(),
        ],
        Some("wrong passphrase"),
    )?;
    assert!(!wrong.status.success());
    Ok(())
}

#[test]
fn cli_diagnostics_export_redacts_credentials_paths_and_network_secrets()
-> Result<(), Box<dyn Error>> {
    let directory = tempfile::tempdir()?;
    let root = directory.path().join("repository");
    fs::create_dir_all(root.join("telegram"))?;
    fs::write(
        root.join("cache-policy.json"),
        serde_json::to_vec(&serde_json::json!({
            "download_budget_bytes": 1024,
            "history_keep_versions": 3,
            "refresh_recovery_package": true
        }))?,
    )?;
    fs::write(
        root.join("network.json"),
        serde_json::to_vec(&serde_json::json!({
            "mode": "socks5",
            "server": "127.0.0.1",
            "port": 10808,
            "username_env": "SECRET_PROXY_USER",
            "password_env": "SECRET_PROXY_PASSWORD"
        }))?,
    )?;
    fs::write(
        root.join("telegram/account-state.json"),
        serde_json::to_vec(&serde_json::json!({
            "version": 1,
            "authorization": "ready",
            "restriction": "frozen",
            "access": "limited",
            "raw_native_text": "secret account detail"
        }))?,
    )?;
    fs::write(
        root.join("ui-settings.json"),
        serde_json::to_vec(&serde_json::json!({
            "locale": "zh-CN",
            "theme": "dark",
            "close_to_tray": true,
            "tdlib_path": "C:/secret/path/tdjson.dll"
        }))?,
    )?;
    let output = directory.path().join("diagnostics.json");
    let output_text = output.to_string_lossy().to_string();
    let report = successful_json(run(&root, &["diagnostics-export", &output_text])?)?;
    assert_eq!(report["status"], "exported");
    assert_eq!(
        report["diagnostics"]["redaction"]["credentials_included"],
        false
    );
    assert_eq!(report["diagnostics"]["network"]["mode"], "socks5");
    assert_eq!(report["diagnostics"]["network"]["authentication"], true);
    assert_eq!(
        report["diagnostics"]["account_state"]["restriction"],
        "frozen"
    );
    assert_eq!(
        report["diagnostics"]["cache_policy"]["history_keep_versions"],
        3
    );
    let saved = fs::read_to_string(&output)?;
    assert!(!saved.contains("SECRET_PROXY"));
    assert!(!saved.contains("secret account detail"));
    assert!(!saved.contains("C:/secret/path"));
    assert!(!saved.contains(&root.to_string_lossy().to_string()));
    let repeated = run(&root, &["diagnostics-export", &output_text])?;
    assert!(!repeated.status.success());
    Ok(())
}

#[test]
fn cli_release_manifest_sign_verify_and_artifact_integrity() -> Result<(), Box<dyn Error>> {
    let directory = tempfile::tempdir()?;
    let root = directory.path().join("repository");
    let private = directory.path().join("release-private.json");
    let public = directory.path().join("release-public.json");
    let other_public = directory.path().join("other-public.json");
    let other_private = directory.path().join("other-private.json");
    let private_arg = private.to_string_lossy().to_string();
    let public_arg = public.to_string_lossy().to_string();
    let other_private_arg = other_private.to_string_lossy().to_string();
    let other_public_arg = other_public.to_string_lossy().to_string();
    let created = successful_json(run(
        &root,
        &[
            "release-keygen",
            "--private-key",
            &private_arg,
            "--public-key",
            &public_arg,
        ],
    )?)?;
    assert_eq!(created["status"], "created");
    assert_eq!(created["algorithm"], "ed25519");
    assert!(
        !run(
            &root,
            &[
                "release-keygen",
                "--private-key",
                &private_arg,
                "--public-key",
                &public_arg,
            ],
        )?
        .status
        .success()
    );
    successful_json(run(
        &root,
        &[
            "release-keygen",
            "--private-key",
            &other_private_arg,
            "--public-key",
            &other_public_arg,
        ],
    )?)?;

    let artifacts = directory.path().join("artifacts");
    fs::create_dir_all(&artifacts)?;
    let installer = artifacts.join("Tele-Drive_0.2.0_x64-setup.exe");
    let portable = artifacts.join("Tele-Drive_0.2.0_x64-portable.zip");
    fs::write(&installer, b"installer payload")?;
    fs::write(&portable, b"portable payload")?;
    let manifest = directory.path().join("tele-drive-update.json");
    let manifest_arg = manifest.to_string_lossy().to_string();
    let installer_spec = format!("installer={}", installer.to_string_lossy());
    let portable_spec = format!("portable={}", portable.to_string_lossy());
    let signed = successful_json(run(
        &root,
        &[
            "release-manifest",
            "--version",
            "0.2.0",
            "--channel",
            "stable",
            "--notes",
            "release verification",
            "--base-url",
            "https://updates.example.test/releases",
            "--artifact",
            &installer_spec,
            "--artifact",
            &portable_spec,
            "--private-key",
            &private_arg,
            "--output",
            &manifest_arg,
        ],
    )?)?;
    assert_eq!(signed["status"], "signed");
    assert_eq!(signed["version"], "0.2.0");
    assert_eq!(signed["artifacts"].as_array().ok_or("artifacts")?.len(), 2);

    let artifacts_arg = artifacts.to_string_lossy().to_string();
    let report = successful_json(run(
        &root,
        &[
            "update-check",
            "--manifest",
            &manifest_arg,
            "--public-key",
            &public_arg,
            "--current-version",
            "0.1.0",
            "--artifact-dir",
            &artifacts_arg,
        ],
    )?)?;
    assert_eq!(report["status"], "update_available");
    assert_eq!(report["signature_valid"], true);
    assert_eq!(report["artifacts_verified"], 2);
    assert_eq!(
        report["artifacts"][0]["url"],
        "https://updates.example.test/releases/Tele-Drive_0.2.0_x64-setup.exe"
    );
    let same = successful_json(run(
        &root,
        &[
            "update-check",
            "--manifest",
            &manifest_arg,
            "--public-key",
            &public_arg,
            "--current-version",
            "0.2.0",
        ],
    )?)?;
    assert_eq!(same["status"], "up_to_date");
    assert_eq!(same["update_available"], false);

    // Wrong trusted key, unsigned edits, and modified artifacts are rejected.
    assert!(
        !run(
            &root,
            &[
                "update-check",
                "--manifest",
                &manifest_arg,
                "--public-key",
                &other_public_arg,
                "--current-version",
                "0.1.0",
            ],
        )?
        .status
        .success()
    );
    let mut tampered: Value = serde_json::from_slice(&fs::read(&manifest)?)?;
    tampered["payload"]["version"] = "9.9.9".into();
    let tampered_path = directory.path().join("tampered.json");
    let tampered_arg = tampered_path.to_string_lossy().to_string();
    fs::write(&tampered_path, serde_json::to_vec(&tampered)?)?;
    assert!(
        !run(
            &root,
            &[
                "update-check",
                "--manifest",
                &tampered_arg,
                "--public-key",
                &public_arg,
                "--current-version",
                "0.1.0",
            ],
        )?
        .status
        .success()
    );
    fs::write(&installer, b"installer payloaX")?;
    assert!(
        !run(
            &root,
            &[
                "update-check",
                "--manifest",
                &manifest_arg,
                "--public-key",
                &public_arg,
                "--current-version",
                "0.1.0",
                "--artifact-dir",
                &artifacts_arg,
            ],
        )?
        .status
        .success()
    );
    Ok(())
}

#[test]
fn cli_activity_log_records_redacted_outcomes_and_exports_snapshot() -> Result<(), Box<dyn Error>> {
    let directory = tempfile::tempdir()?;
    let root = directory.path().join("repository");
    successful_json(run(&root, &["init"])?)?;
    let failed = run(&root, &["run", "9999"])?;
    assert!(!failed.status.success());
    let first = successful_json(run(&root, &["logs-tail", "--limit", "10"])?)?;
    let entries = first["entries"].as_array().ok_or("entries")?;
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0]["action"], "cli.init");
    assert_eq!(entries[0]["outcome"], "ok");
    assert_eq!(entries[1]["action"], "cli.run");
    assert_eq!(entries[1]["outcome"], "failed");
    assert!(
        entries[1]["code"]
            .as_str()
            .is_some_and(|code| code.starts_with("error."))
    );
    assert_eq!(first["contains_credentials"], false);
    // Reading the log does not append new entries.
    let second = successful_json(run(&root, &["logs-tail", "--limit", "10"])?)?;
    assert_eq!(
        second["entries"].as_array().map(Vec::len),
        Some(entries.len())
    );
    let raw = fs::read_to_string(root.join("logs/activity.jsonl"))?;
    assert!(!raw.contains("9999"));
    assert!(!raw.contains(&root.to_string_lossy().to_string()));
    let output = directory.path().join("activity.json");
    let exported = successful_json(run(
        &root,
        &[
            "logs-export",
            "--limit",
            "10",
            "--output",
            output.to_str().ok_or("output")?,
        ],
    )?)?;
    assert_eq!(exported["status"], "exported");
    assert_eq!(exported["format"], "tele-drive-activity-log");
    assert_eq!(exported["entries"], 2);
    assert_eq!(exported["contains_credentials"], false);
    let document: Value = serde_json::from_slice(&fs::read(&output)?)?;
    assert_eq!(document["entries"].as_array().map(Vec::len), Some(2));
    assert!(
        !run(
            &root,
            &["logs-export", "--output", output.to_str().ok_or("output")?,],
        )?
        .status
        .success()
    );
    Ok(())
}

#[test]
fn cli_snapshot_watch_configure_list_update_and_remove() -> Result<(), Box<dyn Error>> {
    let directory = tempfile::tempdir()?;
    let root = directory.path().join("repository");
    let created = successful_json(run(
        &root,
        &[
            "sync-snapshot-watch-set",
            "--name",
            "remote-snapshots",
            "--chat",
            "-100123",
            "--interval-seconds",
            "120",
            "--max-pages",
            "5",
        ],
    )?)?;
    assert_eq!(created["id"], 1);
    assert_eq!(created["chat_id"], -100123);
    assert_eq!(created["interval_seconds"], 120);
    assert_eq!(created["max_pages"], 5);
    assert_eq!(created["enabled"], true);
    let list = successful_json(run(&root, &["sync-snapshot-watch-list"])?)?;
    assert_eq!(list.as_array().map(Vec::len), Some(1));
    let invalid = run(
        &root,
        &[
            "sync-snapshot-watch-set",
            "--name",
            "invalid",
            "--chat",
            "-100123",
            "--interval-seconds",
            "0",
        ],
    )?;
    assert!(!invalid.status.success());
    let updated = successful_json(run(
        &root,
        &[
            "sync-snapshot-watch-set",
            "--id",
            "1",
            "--name",
            "remote-snapshots",
            "--chat",
            "-100123",
            "--interval-seconds",
            "300",
            "--disabled",
        ],
    )?)?;
    assert_eq!(updated["enabled"], false);
    assert_eq!(updated["interval_seconds"], 300);
    let removed = successful_json(run(&root, &["sync-snapshot-watch-remove", "1"])?)?;
    assert_eq!(removed["status"], "deleted");
    let empty = successful_json(run(&root, &["sync-snapshot-watch-list"])?)?;
    assert_eq!(empty.as_array().map(Vec::len), Some(0));
    Ok(())
}

#[test]
fn cli_encrypted_migration_bundle_roundtrip_and_wrong_key_rejection() -> Result<(), Box<dyn Error>>
{
    let directory = tempfile::tempdir()?;
    let root = directory.path().join("repository");
    let target_root = directory.path().join("target");
    let bundle = directory.path().join("encrypted-migration");
    let key = directory.path().join("vault.json");
    let other_key = directory.path().join("other-vault.json");
    {
        let mut engine = tele_drive_core::Engine::open(&root)?;
        engine.write_staged("/Docs/secret.txt", 0, b"encrypted migration cli content")?;
    }
    let run_with_vault =
        |data_dir: &std::path::Path, args: &[&str]| -> Result<Output, Box<dyn Error>> {
            Ok(Command::new(env!("CARGO_BIN_EXE_tele-drive"))
                .env("TELE_DRIVE_LANG", "en")
                .env("TELE_DRIVE_VAULT_PASSPHRASE", "migration passphrase")
                .arg("--data-dir")
                .arg(data_dir)
                .args(args)
                .output()?)
        };
    let key_text = key.to_string_lossy().to_string();
    let other_key_text = other_key.to_string_lossy().to_string();
    let bundle_text = bundle.to_string_lossy().to_string();
    successful_json(run_with_vault(&root, &["crypto-init", &key_text])?)?;
    successful_json(run_with_vault(&root, &["crypto-init", &other_key_text])?)?;
    let exported = successful_json(run_with_vault(
        &root,
        &[
            "migration-export-encrypted",
            &key_text,
            "--chunk-size",
            "8",
            &bundle_text,
            "--source-account",
            "1001",
            "--target-account",
            "2002",
            "--path",
            "download-reupload",
        ],
    )?)?;
    assert_eq!(exported["encrypted"], true);
    assert_eq!(exported["backup"]["files"], 1);
    let manifest: Value = serde_json::from_slice(&fs::read(bundle.join("migration.json"))?)?;
    assert_eq!(manifest["encrypted"], true);
    let plain_failed = run(&target_root, &["migration-import", &bundle_text])?;
    assert!(!plain_failed.status.success());
    let wrong_key_failed = run_with_vault(
        &target_root,
        &["migration-import-encrypted", &other_key_text, &bundle_text],
    )?;
    assert!(!wrong_key_failed.status.success());
    let imported = successful_json(run_with_vault(
        &target_root,
        &["migration-import-encrypted", &key_text, &bundle_text],
    )?)?;
    assert_eq!(imported["encrypted"], true);
    assert_eq!(imported["restore"]["restored"], 1);
    let engine = tele_drive_core::Engine::open(&target_root)?;
    assert_eq!(
        engine.read_writable("/Docs/secret.txt", 0, 100)?,
        b"encrypted migration cli content"
    );
    drop(engine);
    let backup_manifest: Value = serde_json::from_slice(&fs::read(bundle.join("manifest.json"))?)?;
    let tampered = bundle.join(
        backup_manifest["files"][0]["backup_name"]
            .as_str()
            .ok_or("backup name")?,
    );
    let mut bytes = fs::read(&tampered)?;
    let last = bytes.len() - 1;
    bytes[last] ^= 0xff;
    fs::write(&tampered, bytes)?;
    let failed = run_with_vault(
        &target_root,
        &["migration-import-encrypted", &key_text, &bundle_text],
    )?;
    assert!(!failed.status.success());
    Ok(())
}

#[test]
fn cli_history_prune_and_migration_bundle_roundtrip() -> Result<(), Box<dyn Error>> {
    let directory = tempfile::tempdir()?;
    let root = directory.path().join("repository");
    let bundle = directory.path().join("migration");
    let target_root = directory.path().join("target");
    {
        let mut engine = tele_drive_core::Engine::open(&root)?;
        engine.write_staged("/Docs/file.txt", 0, b"migration cli content")?;
        let mut versions = Vec::new();
        for version in 1..=3_u64 {
            let digest = format!("{:064x}", version);
            versions.push(tele_drive_core::RemoteVersion {
                path: "/Docs/history.bin".into(),
                version,
                chat_id: -100,
                message_id: 10 + version as i64,
                sha256: digest.clone(),
                content_sha256: digest,
                multipart: false,
                encrypted: false,
            });
        }
        engine.import_remote_index(&[], &versions)?;
    }
    let pruned = successful_json(run(&root, &["history-prune", "--keep", "2"])?)?;
    assert_eq!(pruned["removed"], 1);
    let engine = tele_drive_core::Engine::open(&root)?;
    assert_eq!(engine.remote_versions()?.len(), 2);
    drop(engine);
    let exported = successful_json(run(
        &root,
        &[
            "migration-export",
            bundle.to_str().ok_or("bundle path")?,
            "--source-account",
            "1001",
            "--target-account",
            "2002",
        ],
    )?)?;
    assert_eq!(exported["source_account_id"], "1001");
    assert_eq!(exported["backup"]["files"], 1);
    let imported = successful_json(run(
        &target_root,
        &["migration-import", bundle.to_str().ok_or("bundle path")?],
    )?)?;
    assert_eq!(imported["source_account_id"], "1001");
    assert_eq!(imported["target_account_id"], "2002");
    assert_eq!(imported["restore"]["restored"], 1);
    let engine = tele_drive_core::Engine::open(&target_root)?;
    assert_eq!(
        engine.read_writable("/Docs/file.txt", 0, 100)?,
        b"migration cli content"
    );
    Ok(())
}

#[test]
fn cli_migration_plan_jobs_status_and_explicit_path_export() -> Result<(), Box<dyn Error>> {
    let directory = tempfile::tempdir()?;
    let root = directory.path().join("repository");
    let source_space = directory.path().join("source-space.json");
    let target_space = directory.path().join("target-space.json");
    let source = serde_json::json!({
        "version": 1,
        "kind": "tele-drive-space",
        "status": "ready",
        "operation_id": "a".repeat(64),
        "chat_id": "-100",
        "account_id": "1001",
        "directories": {}
    });
    let mut target = source.clone();
    target["account_id"] = "2002".into();
    fs::write(&source_space, serde_json::to_vec(&source)?)?;
    fs::write(&target_space, serde_json::to_vec(&target)?)?;
    let planned = successful_json(run(
        &root,
        &[
            "migration-plan",
            "--source-account",
            "1001",
            "--target-account",
            "2002",
            "--source-space",
            source_space.to_str().ok_or("source space")?,
            "--target-space",
            target_space.to_str().ok_or("target space")?,
            "--bundle",
            "migration-bundle",
        ],
    )?)?;
    assert_eq!(planned["status"], "planned");
    assert_eq!(planned["path"], "same_group_takeover");
    let job_id = planned["job"]["id"].as_i64().ok_or("job id")?;
    let jobs = successful_json(run(&root, &["migration-jobs"])?)?;
    assert_eq!(jobs.as_array().ok_or("jobs")?.len(), 1);
    let status = successful_json(run(
        &root,
        &["migration-status", "--job-id", &job_id.to_string()],
    )?)?;
    assert_eq!(status["job"]["id"], job_id);
    assert_eq!(status["summary"]["total_items"], 0);

    let copy_plan = successful_json(run(
        &root,
        &[
            "migration-plan",
            "--source-account",
            "1001",
            "--target-account",
            "2002",
            "--server-copy-available",
        ],
    )?)?;
    assert_eq!(copy_plan["path"], "server_side_copy");
    assert_eq!(copy_plan["capabilities"]["same_group_takeover"], false);

    {
        let mut engine = tele_drive_core::Engine::open(&root)?;
        engine.write_staged("/Docs/migrated.txt", 0, b"explicit path bundle")?;
    }
    let bundle = directory.path().join("bundle");
    let exported = successful_json(run(
        &root,
        &[
            "migration-export",
            bundle.to_str().ok_or("bundle")?,
            "--source-account",
            "1001",
            "--target-account",
            "2002",
            "--path",
            "server-copy",
            "--source-space",
            source_space.to_str().ok_or("source space")?,
            "--target-space",
            target_space.to_str().ok_or("target space")?,
        ],
    )?)?;
    assert_eq!(exported["path"], "server_side_copy");
    assert_eq!(exported["source_space_id"], "a".repeat(64));
    let manifest: Value = serde_json::from_slice(&fs::read(bundle.join("migration.json"))?)?;
    assert_eq!(manifest["path"], "server_side_copy");
    assert_eq!(manifest["target_space_id"], "a".repeat(64));
    Ok(())
}

#[test]
fn cli_migration_apply_records_resumable_failure_and_validates_target_account()
-> Result<(), Box<dyn Error>> {
    let directory = tempfile::tempdir()?;
    let source_root = directory.path().join("source-repository");
    let target_root = directory.path().join("target-repository");
    let bundle = directory.path().join("migration-bundle");
    let receipts = directory.path().join("receipts");
    let catalogue = directory.path().join("target-catalogue.json");
    let space = directory.path().join("target-space.json");
    let topic_id = "b".repeat(64);
    fs::write(
        &space,
        serde_json::to_vec(&serde_json::json!({
            "version": 1,
            "kind": "tele-drive-space",
            "status": "ready",
            "operation_id": "c".repeat(64),
            "chat_id": "-200",
            "account_id": "2002",
            "directories": {
                "docs": {
                    "name": "Docs",
                    "status": "ready",
                    "directory_id": topic_id,
                    "topic_name": format!("Docs [{}]", "b".repeat(24)),
                    "forum_topic_id": "7"
                }
            }
        }))?,
    )?;
    {
        let mut engine = tele_drive_core::Engine::open(&source_root)?;
        engine.write_staged("/Docs/migrate.txt", 0, b"migration apply content")?;
    }
    successful_json(run(
        &source_root,
        &[
            "migration-export",
            bundle.to_str().ok_or("bundle")?,
            "--source-account",
            "1001",
            "--target-account",
            "2002",
        ],
    )?)?;
    let applied = successful_json(run(
        &target_root,
        &[
            "migration-apply",
            "--tdlib",
            directory
                .path()
                .join("missing-tdlib.dll")
                .to_str()
                .ok_or("tdlib")?,
            bundle.to_str().ok_or("bundle")?,
            "--space",
            space.to_str().ok_or("space")?,
            "--catalogue",
            catalogue.to_str().ok_or("catalogue")?,
            "--receipts",
            receipts.to_str().ok_or("receipts")?,
        ],
    )?)?;
    assert_eq!(applied["status"], "failed");
    assert_eq!(applied["summary"]["failed_items"], 1);
    assert_eq!(applied["items"][0]["status"], "failed");
    assert_eq!(applied["job"]["path"], "download_reupload");
    let jobs = successful_json(run(&target_root, &["migration-jobs"])?)?;
    assert_eq!(jobs.as_array().ok_or("jobs")?.len(), 1);

    // A target space owned by a different account is rejected before upload.
    let wrong_space = directory.path().join("wrong-space.json");
    let mut wrong: Value = serde_json::from_slice(&fs::read(&space)?)?;
    wrong["account_id"] = "9999".into();
    fs::write(&wrong_space, serde_json::to_vec(&wrong)?)?;
    let failed = run(
        &target_root,
        &[
            "migration-apply",
            "--tdlib",
            directory
                .path()
                .join("missing-tdlib.dll")
                .to_str()
                .ok_or("tdlib")?,
            bundle.to_str().ok_or("bundle")?,
            "--space",
            wrong_space.to_str().ok_or("space")?,
            "--catalogue",
            catalogue.to_str().ok_or("catalogue")?,
            "--receipts",
            receipts.to_str().ok_or("receipts")?,
        ],
    )?;
    assert!(!failed.status.success());
    Ok(())
}

#[test]
fn cli_sync_snapshot_export_and_import_roundtrip() -> Result<(), Box<dyn Error>> {
    let directory = tempfile::tempdir()?;
    let root = directory.path().join("source-repository");
    let target = directory.path().join("target-repository");
    let source = directory.path().join("source");
    let snapshot = directory.path().join("sync.json");
    fs::create_dir_all(&source)?;
    let profile = tele_drive_core::SyncProfileInput {
        name: "cli-snapshot".into(),
        local_root: source.to_string_lossy().into_owned(),
        destination_root: "/Backup/Docs".into(),
        mode: tele_drive_core::SyncMode::TwoWay,
        allow_delete: true,
        allow_mass_delete: false,
        interval_seconds: None,
        schedule_time: None,
        schedule_cron: None,
        include_patterns: Vec::new(),
        exclude_patterns: Vec::new(),
        enabled: false,
    };
    {
        let mut engine = tele_drive_core::Engine::open(&root)?;
        let id = engine.save_sync_profile(None, &profile)?.id;
        let plan = engine.plan_sync(id, false)?;
        let digest = format!("{:064x}", 7);
        engine.record_sync_state(id, "item.txt", &digest, &digest, "/Backup/Docs/item.txt")?;
        engine.set_sync_cursor(id, "local-cli", "remote-cli", plan.run.id)?;
    }
    let exported = successful_json(run(
        &root,
        &[
            "sync-snapshot-export",
            snapshot.to_str().ok_or("snapshot path")?,
        ],
    )?)?;
    assert_eq!(exported["format"], "tele-drive-sync-snapshot");
    assert!(snapshot.exists());
    let imported = successful_json(run(
        &target,
        &[
            "sync-snapshot-import",
            snapshot.to_str().ok_or("snapshot path")?,
        ],
    )?)?;
    assert_eq!(imported["profiles"][0]["input"]["name"], "cli-snapshot");
    let engine = tele_drive_core::Engine::open(&target)?;
    let profile = engine.sync_profiles()?.pop().ok_or("profile missing")?;
    assert_eq!(engine.sync_states(profile.id)?.len(), 1);
    assert_eq!(
        engine
            .sync_cursor(profile.id)?
            .ok_or("cursor missing")?
            .remote_cursor,
        "remote-cli"
    );
    drop(engine);
    let source_vector = successful_json(run(&root, &["sync-vector-show"])?)?;
    let source_replica = source_vector["local_replica_id"]
        .as_str()
        .ok_or("source replica")?;
    assert_eq!(source_replica.len(), 32);
    assert_eq!(source_vector["profiles"][0]["vector"][source_replica], 1);
    let target_vector = successful_json(run(
        &target,
        &["sync-vector-show", "--profile", &profile.id.to_string()],
    )?)?;
    let target_replica = target_vector["local_replica_id"]
        .as_str()
        .ok_or("target replica")?;
    assert_ne!(source_replica, target_replica);
    assert_eq!(target_vector["profiles"][0]["vector"][source_replica], 1);
    assert_eq!(target_vector["profiles"][0]["vector"][target_replica], 1);
    assert_eq!(
        imported["version_vectors"]
            .as_array()
            .ok_or("vectors")?
            .len(),
        1
    );
    Ok(())
}

#[test]
fn catalogue_cli_moves_tree_and_restores_historical_paths_without_session()
-> Result<(), Box<dyn Error>> {
    let directory = tempfile::tempdir()?;
    let root = directory.path().join("unused");
    let catalogue = directory.path().join("catalogue.json");
    let receipt = directory.path().join("receipt.json");
    let package = directory.path().join("historical.json");
    let destination = directory.path().join("restored");
    let text = |path: &std::path::Path| path.to_str().map(str::to_owned).ok_or("non-UTF8 path");
    let catalogue_arg = text(&catalogue)?;
    let receipt_arg = text(&receipt)?;
    let package_arg = text(&package)?;
    let destination_arg = text(&destination)?;
    let mut reference = serde_json::json!({"version":2,"status":"uploaded","chat_id":"-100","message_id":"123",
        "sha256":"ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"});
    fs::write(&receipt, serde_json::to_vec(&reference)?)?;
    successful_json(run(
        &root,
        &[
            "catalogue-add",
            "--catalogue",
            &catalogue_arg,
            "--receipt",
            &receipt_arg,
            "/Documents/a.bin",
        ],
    )?)?;
    reference["message_id"] = "124".into();
    fs::write(&receipt, serde_json::to_vec(&reference)?)?;
    successful_json(run(
        &root,
        &[
            "catalogue-add",
            "--catalogue",
            &catalogue_arg,
            "--receipt",
            &receipt_arg,
            "/Documents/a.bin",
        ],
    )?)?;
    successful_json(run(
        &root,
        &[
            "catalogue-move",
            "--catalogue",
            &catalogue_arg,
            "/Documents",
            "/Archive",
        ],
    )?)?;
    let report = successful_json(run(
        &root,
        &[
            "catalogue-export",
            &catalogue_arg,
            "--output",
            &package_arg,
            "--path",
            "/Archive/a.bin",
            "--file-version",
            "1",
        ],
    )?)?;
    assert_eq!(report["file_version"], 1);
    let report = successful_json(run(&root, &["recovery-inspect", &package_arg])?)?;
    assert_eq!(report["files"][0]["message_id"], "123");
    fs::create_dir_all(destination.join("Archive"))?;
    fs::write(destination.join("Archive/a.bin"), b"abc")?;
    let report = successful_json(run(
        &root,
        &[
            "recovery-restore",
            "--tdlib",
            "unused.dll",
            &package_arg,
            &destination_arg,
        ],
    )?)?;
    assert_eq!(report["files"][0]["status"], "verified_existing");
    assert!(!root.exists());
    fs::write(destination.join("Archive/a.bin"), b"corrupt")?;
    let partial = run(
        &root,
        &[
            "recovery-restore",
            "--tdlib",
            "unused.dll",
            &package_arg,
            &destination_arg,
        ],
    )?;
    assert!(!partial.status.success());
    assert_eq!(
        serde_json::from_slice::<Value>(&partial.stdout)?["status"],
        "partial"
    );
    assert_eq!(
        serde_json::from_slice::<Value>(&partial.stderr)?["code"],
        "error.recovery_partial"
    );
    let saved: Value = serde_json::from_slice(&fs::read(
        destination.join(".tele-drive-recovery-report.json"),
    )?)?;
    assert_eq!(saved["failed_files"], 1);
    assert_eq!(fs::read(destination.join("Archive/a.bin"))?, b"corrupt");
    assert!(!root.exists());
    fs::write(
        &package,
        serde_json::to_vec(&serde_json::json!({
            "format":"tele-drive-recovery","version":2,
            "directories":["Archive/a.bin/blocked","Other/Empty"],"files":[]
        }))?,
    )?;
    let partial = run(
        &root,
        &[
            "recovery-restore",
            "--tdlib",
            "unused.dll",
            &package_arg,
            &destination_arg,
        ],
    )?;
    assert!(!partial.status.success());
    let report: Value = serde_json::from_slice(&partial.stdout)?;
    assert_eq!(report["status"], "partial");
    assert_eq!(report["failed_files"], 0);
    assert_eq!(report["failed_directories"], 1);
    assert_eq!(
        serde_json::from_slice::<Value>(&partial.stderr)?["code"],
        "error.recovery_partial"
    );
    assert!(destination.join("Other/Empty").is_dir());
    assert_eq!(fs::read(destination.join("Archive/a.bin"))?, b"corrupt");
    assert!(!root.exists());
    let invalid = run(
        &root,
        &[
            "catalogue-export",
            &catalogue_arg,
            "--output",
            &package_arg,
            "--file-version",
            "1",
        ],
    )?;
    assert!(!invalid.status.success());
    Ok(())
}

#[test]
fn separate_cli_processes_resume_and_export_real_content() -> Result<(), Box<dyn Error>> {
    let directory = tempfile::tempdir()?;
    let root = directory.path().join("repository");
    let source = directory.path().join("source.bin");
    fs::write(&source, b"abcdefghijk")?;
    let source = source.to_str().ok_or("non-UTF8 temp path")?;
    let task = successful_json(run(
        &root,
        &["enqueue", source, "/demo.bin", "--chunk-size", "4"],
    )?)?;
    let id = task["id"].to_string();
    let paused = successful_json(run(&root, &["run", &id, "--max-chunks", "1"])?)?;
    assert_eq!(paused["task"]["state"], "paused");
    assert_eq!(
        successful_json(run(&root, &["list"])?)?,
        serde_json::json!([])
    );
    let finished = successful_json(run(&root, &["run", &id])?)?;
    assert_eq!(finished["task"]["state"], "completed");
    assert_eq!(finished["reused_chunks"], 1);
    let output = directory.path().join("restored.bin");
    successful_json(run(
        &root,
        &[
            "get",
            "/demo.bin",
            output.to_str().ok_or("non-UTF8 temp path")?,
        ],
    )?)?;
    assert_eq!(fs::read(output)?, b"abcdefghijk");
    assert_eq!(
        run(
            &root,
            &["read", "/demo.bin", "--offset", "3", "--length", "6"]
        )?
        .stdout,
        b"defghi"
    );
    let invalid = run(&root, &["run", "9999"])?;
    assert!(!invalid.status.success());
    assert!(serde_json::from_slice::<Value>(&invalid.stderr)?["error"].is_string());
    Ok(())
}

#[test]
fn doctor_does_not_create_a_repository_or_claim_telegram_connectivity() -> Result<(), Box<dyn Error>>
{
    let directory = tempfile::tempdir()?;
    let root = directory.path().join("unused");
    let report = successful_json(run(&root, &["doctor"])?)?;
    assert_eq!(report["language"], "en");
    assert_eq!(report["backend"], "local-development");
    assert_eq!(report["telegram"]["status"], "not_probed");
    assert_eq!(
        report["mount_implemented"],
        cfg!(all(windows, target_arch = "x86_64", feature = "mount"))
    );
    assert!(!root.exists());
    let receipt = directory.path().join("unused-receipt.json");
    let upload = run(
        &root,
        &[
            "telegram-upload",
            "--tdlib",
            "unused.dll",
            "--chat",
            "-100",
            "unused.bin",
            "--receipt",
            receipt.to_str().ok_or("invalid temp path")?,
        ],
    )?;
    assert_eq!(
        serde_json::from_slice::<Value>(&upload.stderr)?["code"],
        "error.terminal"
    );
    assert!(!receipt.exists());
    assert!(!root.exists());
    for (name, code) in [
        ("nested/folder", "error.topic_name"),
        ("文档", "error.terminal"),
    ] {
        let output = run(
            &root,
            &[
                "telegram-space-topic",
                "--tdlib",
                "unused.dll",
                "--receipt",
                receipt.to_str().ok_or("receipt path")?,
                name,
            ],
        )?;
        assert!(!output.status.success());
        assert_eq!(
            serde_json::from_slice::<Value>(&output.stderr)?["code"],
            code
        );
        assert!(!receipt.exists());
        assert!(!root.exists());
    }
    Ok(())
}

#[test]
fn forum_inspection_rejects_invalid_input_and_noninteractive_login_without_creating_data()
-> Result<(), Box<dyn Error>> {
    let directory = tempfile::tempdir()?;
    let root = directory.path().join("unused-forum-data");
    for (chat, code) in [("0", "error.transfer_input"), ("-100", "error.terminal")] {
        let output = run(
            &root,
            &[
                "telegram-forum-inspect",
                "--tdlib",
                "unused.dll",
                "--chat",
                chat,
            ],
        )?;
        assert!(!output.status.success());
        assert_eq!(
            serde_json::from_slice::<Value>(&output.stderr)?["code"],
            code
        );
        assert!(!root.exists());
    }
    let receipt = directory.path().join("space.json");
    let output = run(
        &root,
        &[
            "telegram-space-init",
            "--tdlib",
            "unused.dll",
            "--receipt",
            receipt.to_str().ok_or("receipt path")?,
        ],
    )?;
    assert!(!output.status.success());
    assert_eq!(
        serde_json::from_slice::<Value>(&output.stderr)?["code"],
        "error.terminal"
    );
    assert!(!receipt.exists());
    assert!(!root.exists());
    Ok(())
}

#[test]
fn telegram_reconcile_reports_prepared_and_missing_staging_through_the_cli()
-> Result<(), Box<dyn Error>> {
    let directory = tempfile::tempdir()?;
    let root = directory.path().join("unused-data");
    let staging = root.join("telegram/staging/staged.bin");
    let receipt_path = directory.path().join("receipt.json");
    fs::create_dir_all(staging.parent().ok_or("missing staging parent")?)?;
    fs::write(&staging, b"abc")?;
    let mut receipt = serde_json::json!({
        "version": 2,
        "status": "prepared",
        "chat_id": "-100123",
        "operation_id": "a".repeat(64),
        "size": 3,
        "sha256": "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
        "staging_path": staging,
    });
    fs::write(&receipt_path, serde_json::to_vec(&receipt)?)?;

    let output = successful_json(run(
        &root,
        &[
            "telegram-reconcile",
            "--tdlib",
            "not-loaded.dll",
            "--receipt",
            receipt_path.to_str().ok_or("invalid receipt path")?,
        ],
    )?)?;
    assert_eq!(output["status"], "prepared");
    assert_eq!(output["staging_valid"], true);
    assert_eq!(output["action"], "retain_staging_not_submitted");
    assert!(!root.join("telegram/database").exists());

    fs::write(&staging, b"xyz")?;
    let output = successful_json(run(
        &root,
        &[
            "telegram-reconcile",
            "--tdlib",
            "not-loaded.dll",
            "--receipt",
            receipt_path.to_str().ok_or("invalid receipt path")?,
        ],
    )?)?;
    assert_eq!(output["status"], "prepared");
    assert_eq!(output["staging_valid"], false);
    assert_eq!(output["action"], "retained_staging_integrity_failed");
    receipt = serde_json::from_slice(&fs::read(&receipt_path)?)?;
    assert_eq!(receipt["staging_valid"], false);
    assert_eq!(fs::read(&staging)?, b"xyz");
    assert!(!root.join("telegram/database").exists());
    Ok(())
}

#[test]
fn telegram_reconcile_rejects_legacy_receipts_without_touching_them() -> Result<(), Box<dyn Error>>
{
    let directory = tempfile::tempdir()?;
    let root = directory.path().join("unused-data");
    let receipt_path = directory.path().join("receipt.json");
    let legacy = br#"{"version":1,"status":"uploaded","chat_id":"-100123"}"#;
    fs::write(&receipt_path, legacy)?;
    let output = run(
        &root,
        &[
            "telegram-reconcile",
            "--tdlib",
            "not-loaded.dll",
            "--receipt",
            receipt_path.to_str().ok_or("invalid receipt path")?,
        ],
    )?;
    assert!(!output.status.success());
    assert_eq!(
        serde_json::from_slice::<Value>(&output.stderr)?["code"],
        "error.receipt"
    );
    assert_eq!(fs::read(&receipt_path)?, legacy);
    assert!(!root.exists());
    Ok(())
}

#[test]
fn remote_plan_materializes_verified_parts_without_tdlib() -> Result<(), Box<dyn Error>> {
    let directory = tempfile::tempdir()?;
    let root = directory.path().join("repository");
    let source = directory.path().join("source.bin");
    fs::write(&source, b"abcdefghijklmnop")?;
    let source_text = source.to_str().ok_or("invalid source path")?;
    let task = successful_json(run(
        &root,
        &["enqueue", source_text, "/remote.bin", "--chunk-size", "4"],
    )?)?;
    let task_id = task["id"].as_i64().ok_or("missing task id")?.to_string();
    successful_json(run(&root, &["run", &task_id])?)?;
    let materialized = directory.path().join("parts");
    let operation = "a".repeat(64);
    let report = successful_json(run(
        &root,
        &[
            "remote-plan",
            "/remote.bin",
            "--operation",
            &operation,
            "--remote-part-size",
            "8",
            "--materialize-dir",
            materialized.to_str().ok_or("invalid materialized path")?,
        ],
    )?)?;
    assert_eq!(
        report["manifest"]["parts"]
            .as_array()
            .ok_or("missing parts")?
            .len(),
        2
    );
    assert_eq!(fs::read(materialized.join("part-000000.bin"))?, b"abcdefgh");
    assert_eq!(fs::read(materialized.join("part-000001.bin"))?, b"ijklmnop");
    Ok(())
}

#[test]
fn noninteractive_login_refuses_credentials_and_does_not_create_session_files()
-> Result<(), Box<dyn Error>> {
    let directory = tempfile::tempdir()?;
    let root = directory.path().join("unused");
    let output = run(&root, &["login", "--tdlib", "not-loaded.dll"])?;
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    let error: Value = serde_json::from_slice(&output.stderr)?;
    assert_eq!(error["code"], "error.terminal");
    assert!(!root.exists());
    Ok(())
}

#[test]
fn language_switch_localizes_help_errors_and_diagnostics() -> Result<(), Box<dyn Error>> {
    let directory = tempfile::tempdir()?;
    let root = directory.path().join("repository");
    let zh = run(&root, &["--lang", "zh-CN", "--help"])?;
    assert!(
        zh.status.success(),
        "{}",
        String::from_utf8_lossy(&zh.stderr)
    );
    let help = String::from_utf8(zh.stdout)?;
    assert!(help.contains("用法"));
    assert!(help.contains("初始化本地开发存储"));
    assert!(!help.contains("[missing translation]"));
    let en = run(&root, &["--lang=en", "--help"])?;
    assert!(en.status.success());
    assert!(String::from_utf8(en.stdout)?.contains("Initialize a local development repository"));
    let zh = successful_json(run(&root, &["doctor", "--lang=zh-CN"])?)?;
    assert_eq!(zh["language"], "zh-CN");
    assert!(
        zh["telegram"]["hint"]
            .as_str()
            .unwrap_or_default()
            .contains("绝对路径")
    );
    assert!(!root.exists());
    let zh = run(&root, &["--lang=zh-CN", "run", "9999"])?;
    let en = run(&root, &["--lang=en", "run", "9999"])?;
    assert!(!zh.status.success());
    assert!(!en.status.success());
    let zh: Value = serde_json::from_slice(&zh.stderr)?;
    let en: Value = serde_json::from_slice(&en.stderr)?;
    assert_eq!(zh["code"], "error.not_found");
    assert_eq!(en["code"], zh["code"]);
    assert_eq!(zh["error"], "找不到文件或任务");
    assert_eq!(en["error"], "File or task not found");
    let invalid = run(&root, &["--lang=invalid", "doctor"])?;
    assert_eq!(invalid.status.code(), Some(2));
    assert_eq!(
        serde_json::from_slice::<Value>(&invalid.stderr)?["code"],
        "error.language"
    );
    let invalid = run(&root, &["--lang=zh-CN", "enqueue"])?;
    assert_eq!(invalid.status.code(), Some(2));
    assert_eq!(
        serde_json::from_slice::<Value>(&invalid.stderr)?["code"],
        "error.arguments"
    );
    let source = directory.path().join("source");
    fs::write(&source, b"abc")?;
    let queued = successful_json(run(
        &root,
        &[
            "--lang=zh-CN",
            "enqueue",
            source.to_str().ok_or("invalid temp path")?,
            "/file",
        ],
    )?)?;
    assert_eq!(queued["state"], "queued");
    assert_eq!(queued["state_label"], "排队中");
    let tasks = successful_json(run(&root, &["--lang=en", "tasks"])?)?;
    assert_eq!(tasks[0]["state"], queued["state"]);
    assert_eq!(tasks[0]["state_label"], "Queued");
    let id = queued["id"].to_string();
    let completed = successful_json(run(&root, &["--lang=zh-CN", "run", &id])?)?;
    assert_eq!(completed["task"]["state"], "completed");
    assert_eq!(completed["task"]["state_label"], "已完成");
    let mut commands = vec![
        "telegram-upload",
        "telegram-multipart-upload",
        "telegram-multipart-download",
        "telegram-forum-inspect",
        "remote-plan",
        "telegram-reconcile",
        "telegram-reconcile",
        "telegram-download",
        "network",
        "login",
        "tdlib-check",
        "doctor",
        "init",
        "enqueue",
        "run",
        "tasks",
        "cancel",
        "list",
        "get",
        "read",
        "rename",
    ];
    if cfg!(all(windows, target_arch = "x86_64", feature = "mount")) {
        commands.push("mount");
    }
    for command in commands {
        let output = run(&root, &["--lang=zh-CN", command, "--help"])?;
        assert!(output.status.success(), "help for {command}");
        assert!(!String::from_utf8(output.stdout)?.contains("[missing translation]"));
    }
    for command in ["show", "set", "check"] {
        let output = run(&root, &["--lang=zh-CN", "network", command, "--help"])?;
        assert!(output.status.success());
        assert!(!String::from_utf8(output.stdout)?.contains("[missing translation]"));
    }
    Ok(())
}

#[test]
fn network_configuration_survives_processes_and_never_stores_credentials()
-> Result<(), Box<dyn Error>> {
    use std::{io::Write, process::Stdio};
    let directory = tempfile::tempdir()?;
    let root = directory.path().join("repository");
    let report = successful_json(run(&root, &["network", "show"])?)?;
    assert_eq!(report["mode"], "direct");
    assert!(!root.exists());
    let mut child = Command::new(env!("CARGO_BIN_EXE_tele-drive"))
        .args(["--lang=en", "--data-dir"])
        .arg(&root)
        .args(["network", "set"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    child.stdin.take().ok_or("missing stdin")?.write_all(br#"{"mode":"socks5","server":"127.0.0.1","port":1080,"username_env":"TD_TEST_PROXY_USER","password_env":"TD_TEST_PROXY_PASSWORD"}"#)?;
    let saved = successful_json(child.wait_with_output()?)?;
    assert_eq!(saved["saved"], true);
    let report = successful_json(run(&root, &["network", "show"])?)?;
    assert_eq!(report["authentication"], true);
    assert_eq!(report["automatic_direct_fallback"], false);
    assert!(!root.join("metadata.db").exists());
    assert!(!root.join("telegram").exists());
    let login = Command::new(env!("CARGO_BIN_EXE_tele-drive"))
        .args(["--lang=en", "--data-dir"])
        .arg(&root)
        .args(["login", "--tdlib", "unused.dll"])
        .env_remove("TD_TEST_PROXY_USER")
        .env_remove("TD_TEST_PROXY_PASSWORD")
        .output()?;
    assert_eq!(
        serde_json::from_slice::<Value>(&login.stderr)?["code"],
        "error.proxy_credentials"
    );
    assert!(!root.join("telegram").exists());
    let listener = std::net::TcpListener::bind("127.0.0.1:0")?;
    let settings = serde_json::json!({"mode":"http","server":"127.0.0.1","port":listener.local_addr()?.port()});
    fs::write(root.join("network.json"), settings.to_string())?;
    let report = successful_json(run(&root, &["network", "check", "--timeout", "1"])?)?;
    assert_eq!(report["proxy_endpoint"]["status"], "reachable");
    assert_eq!(report["telegram"]["status"], "not_tested");
    assert_eq!(report["media_transfer_tested"], false);
    fs::write(
        root.join("network.json"),
        r#"{"mode":"invalid-private-secret"}"#,
    )?;
    let error = run(&root, &["network", "show"])?;
    let report: Value = serde_json::from_slice(&error.stderr)?;
    assert_eq!(report["code"], "error.network_config");
    assert!(!String::from_utf8(error.stderr)?.contains("invalid-private-secret"));
    Ok(())
}

#[test]
#[ignore = "Requires TELE_DRIVE_TEST_TDLIB pointing to the verified TDLib library"]
fn native_proxy_check_rejects_a_tcp_listener_without_a_proxy_protocol() -> Result<(), Box<dyn Error>>
{
    use std::{
        net::TcpListener,
        sync::{
            Arc,
            atomic::{AtomicBool, AtomicUsize, Ordering},
        },
        time::Duration,
    };
    let library = std::env::var("TELE_DRIVE_TEST_TDLIB")?;
    let directory = tempfile::tempdir()?;
    let root = directory.path().join("repository");
    fs::create_dir_all(&root)?;
    let listener = TcpListener::bind("127.0.0.1:0")?;
    listener.set_nonblocking(true)?;
    let port = listener.local_addr()?.port();
    let stop = Arc::new(AtomicBool::new(false));
    let connections = Arc::new(AtomicUsize::new(0));
    let thread_stop = stop.clone();
    let thread_connections = connections.clone();
    let server = std::thread::spawn(move || {
        while !thread_stop.load(Ordering::Relaxed) {
            match listener.accept() {
                Ok((stream, _)) => {
                    thread_connections.fetch_add(1, Ordering::Relaxed);
                    drop(stream);
                }
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(5))
                }
                Err(_) => break,
            }
        }
    });
    fs::write(
        root.join("network.json"),
        serde_json::json!({"mode":"socks5","server":"127.0.0.1","port":port}).to_string(),
    )?;
    let output = run(
        &root,
        &["network", "check", "--timeout", "2", "--tdlib", &library],
    );
    stop.store(true, Ordering::Relaxed);
    server.join().map_err(|_| "listener thread panicked")?;
    let report = successful_json(output?)?;
    assert_eq!(report["proxy_endpoint"]["status"], "reachable");
    assert_eq!(report["telegram"]["status"], "failed");
    assert_eq!(report["telegram"]["stage"], "probe_test");
    assert_eq!(report["telegram"]["account_authenticated"], false);
    assert!(connections.load(Ordering::Relaxed) >= 2);
    assert!(!root.join("metadata.db").exists());
    assert!(!root.join("telegram").exists());
    Ok(())
}

#[cfg(all(windows, target_arch = "x86_64", feature = "mount"))]
#[test]
fn windows_drive_lists_reads_and_writes_through_staging() -> Result<(), Box<dyn Error>> {
    use std::{
        io::{BufRead, BufReader, Read, Seek, SeekFrom, Write},
        process::Stdio,
        sync::mpsc,
        time::Duration,
    };

    struct MountedProcess(std::process::Child);
    impl Drop for MountedProcess {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    let directory = tempfile::tempdir()?;
    let root = directory.path().join("repository");
    let source = directory.path().join("source.bin");
    let bytes: Vec<u8> = (0..200_003).map(|index| (index % 251) as u8).collect();
    fs::write(&source, &bytes)?;
    let task = successful_json(run(
        &root,
        &[
            "enqueue",
            source.to_str().ok_or("invalid temp path")?,
            "/文档/demo.bin",
            "--chunk-size",
            "4096",
        ],
    )?)?;
    successful_json(run(&root, &["run", &task["id"].to_string()])?)?;
    successful_json(run(&root, &["mkdir", "/空目录/子目录"])?)?;
    let mountpoint = (b'T'..=b'Z')
        .rev()
        .map(|letter| format!("{}:", letter as char))
        .find(|drive| !std::path::Path::new(&format!("{drive}\\")).exists())
        .ok_or("no free test drive letter")?;
    let child = Command::new(env!("CARGO_BIN_EXE_tele-drive"))
        .arg("--data-dir")
        .arg(&root)
        .arg("mount")
        .arg(&mountpoint)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let mut process = MountedProcess(child);
    let output = process.0.stdout.take().ok_or("missing mount stdout")?;
    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        let mut line = String::new();
        let result = BufReader::new(output).read_line(&mut line).map(|_| line);
        let _ = sender.send(result);
    });
    let line = receiver.recv_timeout(Duration::from_secs(15))??;
    if line.is_empty() {
        let mut errors = String::new();
        if let Some(stderr) = process.0.stderr.as_mut() {
            stderr.read_to_string(&mut errors)?;
        }
        return Err(format!("mount failed before ready: {errors}").into());
    }
    let ready: Value = serde_json::from_str(&line)?;
    assert_eq!(ready["read_only"], false);
    assert_eq!(ready["writable_staging"], true);
    let mounted_root = std::path::PathBuf::from(format!("{mountpoint}\\"));
    assert!(mounted_root.join("空目录/子目录").is_dir());
    assert_eq!(fs::read_dir(mounted_root.join("空目录/子目录"))?.count(), 0);
    let names: Vec<_> = fs::read_dir(&mounted_root)?.collect::<Result<Vec<_>, _>>()?;
    assert_eq!(names.len(), 2);
    assert!(names.iter().any(|entry| entry.file_name() == "文档"));
    assert!(names.iter().any(|entry| entry.file_name() == "空目录"));
    let mounted_file = mounted_root.join("文档/demo.bin");
    assert_eq!(fs::read(&mounted_file)?, bytes);
    let mut file = fs::File::open(&mounted_file)?;
    file.seek(SeekFrom::Start(4093))?;
    let mut slice = [0; 8000];
    file.read_exact(&mut slice)?;
    assert_eq!(&slice, &bytes[4093..12093]);
    drop(file);
    assert_eq!(fs::read_dir(mounted_root.join("文档"))?.count(), 1);
    // Writable staging: create, read back, overwrite an existing completed file.
    let new_file = mounted_root.join("文档/新文件.txt");
    fs::write(&new_file, b"new content")?;
    assert_eq!(fs::read(&new_file)?, b"new content");
    fs::write(&mounted_file, b"overwritten")?;
    assert_eq!(fs::read(&mounted_file)?, b"overwritten");
    assert!(!mounted_root.join("missing").exists());
    process
        .0
        .stdin
        .take()
        .ok_or("missing mount stdin")?
        .write_all(b"\n")?;
    assert!(process.0.wait()?.success());
    assert!(!mounted_root.exists());
    // The completed file stays immutable while the writable overlay persists
    // pending changes for later upload.
    let engine = tele_drive_core::Engine::open(&root)?;
    assert_eq!(
        engine.read_range("/文档/demo.bin", 0, bytes.len() as u32)?,
        bytes
    );
    assert_eq!(
        engine.read_writable("/文档/demo.bin", 0, 100)?,
        b"overwritten"
    );
    assert_eq!(
        engine.read_writable("/文档/新文件.txt", 0, 100)?,
        b"new content"
    );
    assert_eq!(engine.workspace()?.len(), 2);
    Ok(())
}
