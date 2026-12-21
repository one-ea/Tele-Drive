use std::{error::Error as StdError, fs};

use serde_json::Value;

use tele_drive_core::{
    Engine, Error, RemoteVersion,
    backup::{
        load_content_backup_manifest, verify_content_backup, verify_encrypted_content_backup,
    },
    crypto::VaultKeyMaterial,
};

fn digest(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[test]
fn content_backup_exports_effective_content_verifies_and_restores_into_new_repository()
-> Result<(), Box<dyn StdError>> {
    let directory = tempfile::tempdir()?;
    let root = directory.path().join("repository");
    let source = directory.path().join("source.bin");
    fs::write(&source, b"completed bytes")?;
    let backup = directory.path().join("backup");
    {
        let mut engine = Engine::open(&root)?;
        let task = engine.enqueue(&source, "/Docs/completed.bin", 4)?;
        engine.run(task.id, None)?;
        engine.write_staged("/Docs/completed.bin", 0, b"staged override")?;
        engine.write_staged("/Docs/staged-only.txt", 0, b"staged only")?;
        engine.create_directory("/EmptyFolder")?;
        engine.import_remote_index(
            &[],
            &[RemoteVersion {
                path: "/Docs/remote-only.bin".into(),
                version: 1,
                chat_id: -100,
                message_id: 10,
                sha256: digest(b"remote only"),
                content_sha256: digest(b"remote only"),
                multipart: false,
                encrypted: false,
            }],
        )?;
        let report = engine.export_content_backup(&backup)?;
        assert_eq!(report.files, 2);
        assert_eq!(report.bytes, 15 + 11);
        assert_eq!(report.remote_only_references, 1);
        assert_eq!(report.total_remote_references, 1);
    }
    let verification = verify_content_backup(&backup)?;
    assert!(verification.valid);
    assert_eq!(verification.files, 2);
    assert_eq!(verification.remote_only_references, 1);
    let manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(backup.join("manifest.json"))?)?;
    assert_eq!(manifest["format"], "tele-drive-content-backup");
    assert_eq!(manifest["remote_only"][0], "/Docs/remote-only.bin");

    // Restore into a fresh repository.
    let restored_root = directory.path().join("restored");
    {
        let mut engine = Engine::open(&restored_root)?;
        let restored = engine.restore_content_backup(&backup)?;
        assert_eq!(restored.restored, 2);
        assert_eq!(restored.skipped_existing, 0);
        assert_eq!(
            engine.read_writable("/Docs/completed.bin", 0, 100)?,
            b"staged override"
        );
        assert_eq!(
            engine.read_writable("/Docs/staged-only.txt", 0, 100)?,
            b"staged only"
        );
        assert!(
            engine
                .directories()?
                .iter()
                .any(|entry| entry.path == "/EmptyFolder")
        );
        assert!(
            engine
                .files()?
                .iter()
                .all(|entry| entry.path != "/Docs/remote-only.bin")
        );
        // Repeating the restore skips identical existing files.
        let second = engine.restore_content_backup(&backup)?;
        assert_eq!(second.restored, 0);
        assert_eq!(second.skipped_existing, 2);
    }

    // Corrupting a backed-up file fails verification and blocks restore.
    let manifest: tele_drive_core::backup::ContentBackupManifest =
        serde_json::from_slice(&fs::read(backup.join("manifest.json"))?)?;
    let first_file = backup.join(&manifest.files[0].backup_name);
    let mut bytes = fs::read(&first_file)?;
    bytes[0] ^= 0xff;
    fs::write(&first_file, bytes)?;
    let verification = verify_content_backup(&backup)?;
    assert!(!verification.valid);
    assert_eq!(verification.mismatches.len(), 1);
    let mut engine = Engine::open(&restored_root)?;
    assert!(matches!(
        engine.restore_content_backup(&backup),
        Err(Error::Integrity(_))
    ));
    Ok(())
}

#[test]
fn encrypted_content_backup_verifies_with_vault_key_and_rejects_tampering()
-> Result<(), Box<dyn StdError>> {
    let directory = tempfile::tempdir()?;
    let root = directory.path().join("repository");
    let backup = directory.path().join("encrypted-backup");
    let material = VaultKeyMaterial::create("backup passphrase")?;
    let key = material.unlock("backup passphrase")?;
    {
        let mut engine = Engine::open(&root)?;
        engine.write_staged("/Docs/secret.txt", 0, b"encrypted backup content")?;
        let source = directory.path().join("completed.bin");
        fs::write(&source, b"completed backup content")?;
        let task = engine.enqueue(&source, "/Docs/completed.bin", 8)?;
        engine.run(task.id, None)?;
        let report = engine.export_encrypted_content_backup(&backup, &key, 8)?;
        assert_eq!(report.files, 2);
        assert_eq!(report.bytes, 24 + 24);
        assert_eq!(report.coverage.remote_only, 0);
        assert_eq!(report.coverage.coverage_basis_points, 10_000);
    }
    let verification = verify_encrypted_content_backup(&backup, &key)?;
    assert!(verification.valid);
    assert_eq!(verification.files, 2);
    assert_eq!(
        verify_encrypted_content_backup(&backup, &[0_u8; 32])?
            .mismatches
            .len(),
        2
    );
    let manifest = fs::read(backup.join("manifest.json"))?;
    assert!(
        !manifest
            .windows(14)
            .any(|window| window == b"encrypted back")
    );
    let restored_root = directory.path().join("restored");
    {
        let mut engine = Engine::open(&restored_root)?;
        let restored = engine.restore_encrypted_content_backup(&backup, &key)?;
        assert_eq!(restored.restored, 2);
        assert_eq!(
            engine.read_writable("/Docs/secret.txt", 0, 100)?,
            b"encrypted backup content"
        );
        assert_eq!(
            engine.read_writable("/Docs/completed.bin", 0, 100)?,
            b"completed backup content"
        );
        let second = engine.restore_encrypted_content_backup(&backup, &key)?;
        assert_eq!(second.skipped_existing, 2);
    }
    // Corrupting one ciphertext block makes verification and restore fail.
    let manifest: tele_drive_core::backup::EncryptedContentBackupManifest =
        serde_json::from_slice(&fs::read(backup.join("manifest.json"))?)?;
    let tampered = backup.join(&manifest.files[0].backup_name);
    let mut bytes = fs::read(&tampered)?;
    bytes[50] ^= 0xff;
    fs::write(&tampered, bytes)?;
    let verification = verify_encrypted_content_backup(&backup, &key)?;
    assert!(!verification.valid);
    assert_eq!(verification.mismatches.len(), 1);
    let mut engine = Engine::open(&restored_root)?;
    assert!(matches!(
        engine.restore_encrypted_content_backup(&backup, &key),
        Err(Error::Integrity(_))
    ));
    Ok(())
}

#[test]
fn content_backup_manifest_loader_rejects_unsafe_or_missing_entries()
-> Result<(), Box<dyn StdError>> {
    let directory = tempfile::tempdir()?;
    let root = directory.path().join("repository");
    let backup = directory.path().join("backup");
    let mut engine = Engine::open(&root)?;
    engine.write_staged("/Docs/a.txt", 0, b"a")?;
    engine.export_content_backup(&backup)?;
    let manifest = load_content_backup_manifest(&backup)?;
    assert_eq!(manifest.files.len(), 1);
    assert_eq!(manifest.files[0].path, "/Docs/a.txt");
    assert!(load_content_backup_manifest(&directory.path().join("missing")).is_err());
    Ok(())
}

#[test]
fn encrypted_migration_bundle_requires_key_and_verifies_before_restore()
-> Result<(), Box<dyn StdError>> {
    let directory = tempfile::tempdir()?;
    let source_root = directory.path().join("source");
    let target_root = directory.path().join("target");
    let bundle = directory.path().join("encrypted-migration");
    let material = VaultKeyMaterial::create("migration passphrase")?;
    let key = material.unlock("migration passphrase")?;
    let mut source = Engine::open(&source_root)?;
    source.write_staged("/Docs/secret.txt", 0, b"encrypted migration content")?;
    let options = tele_drive_core::backup::MigrationBundleOptions {
        path: tele_drive_core::MigrationPath::DownloadReupload,
        source_space_id: Some("source-space".into()),
        target_space_id: Some("target-space".into()),
    };
    let exported = source.export_encrypted_migration_bundle_with_options(
        &bundle, "1001", "2002", &options, &key, 8,
    )?;
    assert!(exported.encrypted);
    assert_eq!(exported.backup.files, 1);
    let manifest: Value = serde_json::from_slice(&fs::read(bundle.join("migration.json"))?)?;
    assert_eq!(manifest["encrypted"], true);
    assert_eq!(manifest["source_space_id"], "source-space");
    let backup_manifest: Value = serde_json::from_slice(&fs::read(bundle.join("manifest.json"))?)?;
    assert_eq!(
        backup_manifest["format"],
        "tele-drive-encrypted-content-backup"
    );

    let mut target = Engine::open(&target_root)?;
    assert!(matches!(
        target.restore_migration_bundle(&bundle),
        Err(Error::Integrity(_))
    ));
    assert!(matches!(
        target.restore_encrypted_migration_bundle(&bundle, &[0_u8; 32]),
        Err(Error::Integrity(_))
    ));
    let restored = target.restore_encrypted_migration_bundle(&bundle, &key)?;
    assert!(restored.encrypted);
    assert_eq!(restored.restore.restored, 1);
    assert_eq!(
        target.read_writable("/Docs/secret.txt", 0, 100)?,
        b"encrypted migration content"
    );
    // Re-running is resumable and skips identical content.
    let resumed = target.restore_encrypted_migration_bundle(&bundle, &key)?;
    assert_eq!(resumed.restore.skipped_existing, 1);

    // A plaintext bundle cannot be restored through the encrypted path.
    let plain_bundle = directory.path().join("plain-migration");
    source.export_migration_bundle(&plain_bundle, "1001", "2002")?;
    assert!(matches!(
        target.restore_encrypted_migration_bundle(&plain_bundle, &key),
        Err(Error::Integrity(_))
    ));
    Ok(())
}

#[test]
fn content_restore_rejects_conflicting_existing_content_and_existing_backup_destination()
-> Result<(), Box<dyn StdError>> {
    let directory = tempfile::tempdir()?;
    let root = directory.path().join("repository");
    let backup = directory.path().join("backup");
    let mut engine = Engine::open(&root)?;
    engine.write_staged("/Docs/file.txt", 0, b"backup content")?;
    let report = engine.export_content_backup(&backup)?;
    assert_eq!(report.files, 1);
    assert!(matches!(
        engine.export_content_backup(&backup),
        Err(Error::Conflict(_))
    ));
    let other = directory.path().join("other");
    let mut engine = Engine::open(&other)?;
    engine.write_staged("/Docs/file.txt", 0, b"different content")?;
    assert!(matches!(
        engine.restore_content_backup(&backup),
        Err(Error::Conflict(_))
    ));
    assert_eq!(
        engine.read_writable("/Docs/file.txt", 0, 100)?,
        b"different content"
    );
    Ok(())
}

#[test]
fn migration_bundle_verifies_content_and_account_metadata_and_is_resumable()
-> Result<(), Box<dyn StdError>> {
    let directory = tempfile::tempdir()?;
    let source_root = directory.path().join("source");
    let target_root = directory.path().join("target");
    let bundle = directory.path().join("migration");
    let mut source = Engine::open(&source_root)?;
    source.write_staged("/Docs/a.txt", 0, b"migration content a")?;
    source.write_staged("/Docs/b.txt", 0, b"migration content b")?;
    let exported = source.export_migration_bundle(&bundle, "1001", "2002")?;
    assert_eq!(exported.source_account_id, "1001");
    assert_eq!(exported.target_account_id, "2002");
    assert_eq!(exported.backup.files, 2);
    let manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(bundle.join("migration.json"))?)?;
    assert_eq!(manifest["format"], "tele-drive-migration");
    assert_eq!(manifest["source_account_id"], "1001");
    assert_eq!(manifest["target_account_id"], "2002");
    // Source remains intact after export.
    assert_eq!(
        source.read_writable("/Docs/a.txt", 0, 100)?,
        b"migration content a"
    );
    let mut target = Engine::open(&target_root)?;
    let restored = target.restore_migration_bundle(&bundle)?;
    assert_eq!(restored.restore.restored, 2);
    assert_eq!(
        target.read_writable("/Docs/b.txt", 0, 100)?,
        b"migration content b"
    );
    // Interrupted/resumed import skips identical files without duplicating.
    let resumed = target.restore_migration_bundle(&bundle)?;
    assert_eq!(resumed.restore.restored, 0);
    assert_eq!(resumed.restore.skipped_existing, 2);
    // Corrupted bundle is rejected before switching targets.
    let manifest: tele_drive_core::backup::ContentBackupManifest =
        serde_json::from_slice(&fs::read(bundle.join("manifest.json"))?)?;
    let first = bundle.join(&manifest.files[0].backup_name);
    let mut bytes = fs::read(&first)?;
    bytes[0] ^= 0xff;
    fs::write(&first, bytes)?;
    assert!(matches!(
        target.restore_migration_bundle(&bundle),
        Err(Error::Integrity(_))
    ));
    Ok(())
}
