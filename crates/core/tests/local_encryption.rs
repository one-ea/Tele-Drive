use std::{error::Error as StdError, fs};

use tele_drive_core::{Engine, crypto::VaultKeyMaterial};

fn write_encryption_config(
    root: &std::path::Path,
    passphrase: &str,
) -> Result<[u8; 32], Box<dyn StdError>> {
    let material = VaultKeyMaterial::create(passphrase)?;
    fs::write(root.join("vault.json"), material.to_json()?)?;
    fs::write(
        root.join("encryption.json"),
        serde_json::to_vec(&serde_json::json!({
            "format": "tele-drive-encryption",
            "version": 1,
            "enabled": true,
            "vault": "vault.json",
            "chunk_size": 1024
        }))?,
    )?;
    Ok(material.unlock(passphrase)?)
}

#[test]
fn local_content_chunks_are_encrypted_at_rest_and_require_the_key() -> Result<(), Box<dyn StdError>>
{
    let directory = tempfile::tempdir()?;
    let root = directory.path().join("repository");
    fs::create_dir_all(&root)?;
    let key = write_encryption_config(&root, "local storage passphrase")?;
    let source = directory.path().join("source.bin");
    let plaintext: Vec<u8> = (0..5000_u32)
        .map(|value| ((value * 17 + 3) % 251) as u8)
        .collect();
    fs::write(&source, &plaintext)?;
    let chunk_digest = {
        use sha2::{Digest, Sha256};
        Sha256::digest(&plaintext[..1024])
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>()
    };
    {
        let mut engine = Engine::open_with_local_key(&root, Some(&key))?;
        let task = engine.enqueue(&source, "/Docs/source.bin", 1024)?;
        let run = engine.run(task.id, None)?;
        assert_eq!(run.task.state, tele_drive_core::TaskState::Completed);
        assert_eq!(
            engine.read_range("/Docs/source.bin", 0, plaintext.len() as u32)?,
            plaintext
        );
        let stored = fs::read(root.join("blobs").join(&chunk_digest))?;
        assert!(stored.starts_with(b"TDENC1"));
        assert!(!stored.windows(8).any(|window| window == &plaintext[..8]));
        let destination = directory.path().join("exported.bin");
        engine.export("/Docs/source.bin", &destination)?;
        assert_eq!(fs::read(destination)?, plaintext);
    }
    {
        let engine = Engine::open_with_local_key(&root, None)?;
        assert!(engine.read_range("/Docs/source.bin", 0, 100).is_err());
    }
    {
        let engine = Engine::open_with_local_key(&root, Some(&[0_u8; 32]))?;
        assert!(engine.read_range("/Docs/source.bin", 0, 100).is_err());
    }
    {
        let engine = Engine::open_with_local_key(&root, Some(&key))?;
        assert_eq!(
            engine.read_range("/Docs/source.bin", 0, 100)?,
            plaintext[..100]
        );
    }
    Ok(())
}

#[test]
fn process_local_registered_key_unlocks_direct_engine_open_and_revokes_on_lock()
-> Result<(), Box<dyn StdError>> {
    let directory = tempfile::tempdir()?;
    let root = directory.path().join("repository");
    fs::create_dir_all(&root)?;
    let key = write_encryption_config(&root, "registered key passphrase")?;
    assert!(!tele_drive_core::has_local_key(&root));
    {
        let mut engine = Engine::open(&root)?;
        assert!(
            engine
                .create_staged_file("/Docs/locked.bin")
                .and_then(|_| engine.write_staged("/Docs/locked.bin", 0, b"blocked"))
                .is_err()
        );
    }
    tele_drive_core::register_local_key(&root, key);
    assert!(tele_drive_core::has_local_key(&root));
    {
        let mut engine = Engine::open(&root)?;
        engine.create_staged_file("/Docs/registered.bin")?;
        engine.write_staged("/Docs/registered.bin", 0, b"registered key content")?;
        let flushed = engine.flush_staged("/Docs/registered.bin")?;
        assert_eq!(flushed.size, 22);
        let raw = fs::read(root.join("staging").join(format!("{}.bin", flushed.id)))?;
        assert!(raw.starts_with(b"TDTSTG01"));
        assert_eq!(
            engine.read_writable("/Docs/registered.bin", 0, 100)?,
            b"registered key content"
        );
    }
    // A different repository does not inherit the registered key.
    let other = directory.path().join("other");
    fs::create_dir_all(&other)?;
    write_encryption_config(&other, "other passphrase")?;
    {
        let mut other_engine = Engine::open(&other)?;
        assert!(
            other_engine
                .create_staged_file("/Docs/other.bin")
                .and_then(|_| other_engine.write_staged("/Docs/other.bin", 0, b"other"))
                .is_err()
        );
    }
    tele_drive_core::unregister_local_key(&root);
    assert!(!tele_drive_core::has_local_key(&root));
    {
        let engine = Engine::open(&root)?;
        assert!(
            engine
                .read_writable("/Docs/registered.bin", 0, 100)
                .is_err()
        );
    }
    Ok(())
}

#[test]
fn writable_staging_is_page_encrypted_and_supports_random_access_and_backups()
-> Result<(), Box<dyn StdError>> {
    let directory = tempfile::tempdir()?;
    let root = directory.path().join("repository");
    fs::create_dir_all(&root)?;
    let key = write_encryption_config(&root, "staging passphrase")?;
    let pattern: Vec<u8> = (0..5000_u32)
        .map(|value| ((value * 13 + 5) % 251) as u8)
        .collect();
    let mut expected = pattern[..3000].to_vec();
    expected.resize(70_000, 0);
    expected[65_530..65_540].copy_from_slice(b"cross-page");
    let digest = {
        use sha2::{Digest, Sha256};
        Sha256::digest(&expected)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>()
    };
    let staged_id;
    {
        let mut engine = Engine::open_with_local_key(&root, Some(&key))?;
        let staged = engine.create_staged_file("/Docs/note.bin")?;
        staged_id = staged.id;
        assert_eq!(
            engine.write_staged("/Docs/note.bin", 0, &pattern)?.size,
            5000
        );
        assert_eq!(engine.truncate_staged("/Docs/note.bin", 3000)?.size, 3000);
        assert_eq!(
            engine.truncate_staged("/Docs/note.bin", 70_000)?.size,
            70_000
        );
        assert_eq!(
            engine
                .write_staged("/Docs/note.bin", 65_530, b"cross-page")?
                .size,
            70_000
        );
        assert_eq!(engine.read_writable("/Docs/note.bin", 0, 80_000)?, expected);
        assert_eq!(
            engine.read_writable("/Docs/note.bin", 65_520, 30)?,
            expected[65_520..65_550]
        );
        let flushed = engine.flush_staged("/Docs/note.bin")?;
        assert_eq!(flushed.size, 70_000);
        assert_eq!(flushed.sha256.as_deref(), Some(digest.as_str()));
        let backing = root.join("staging").join(format!("{staged_id}.bin"));
        let raw = fs::read(&backing)?;
        assert!(raw.starts_with(b"TDTSTG01"));
        assert!(!raw.windows(10).any(|window| window == b"cross-page"));
        let exported = directory.path().join("exported-staged.bin");
        let (size, sha256) = engine.export_staged("/Docs/note.bin", &exported)?;
        assert_eq!(size, 70_000);
        assert_eq!(sha256, digest);
        assert_eq!(fs::read(&exported)?, expected);

        let backup = directory.path().join("content-backup");
        engine.export_content_backup(&backup)?;
        let verification = tele_drive_core::backup::verify_content_backup(&backup)?;
        assert!(verification.valid);
        let encrypted_backup = directory.path().join("encrypted-content-backup");
        engine.export_encrypted_content_backup(&encrypted_backup, &key, 64 * 1024)?;
        assert!(
            tele_drive_core::backup::verify_encrypted_content_backup(&encrypted_backup, &key)?
                .valid
        );

        engine.overwrite_staged("/Docs/note.bin")?;
        assert_eq!(
            engine.read_writable("/Docs/note.bin", 0, 100)?,
            Vec::<u8>::new()
        );
        engine.write_staged("/Docs/note.bin", 10, b"tail")?;
        let tail = engine.read_writable("/Docs/note.bin", 0, 100)?;
        assert_eq!(tail.len(), 14);
        assert_eq!(&tail[..10], &[0_u8; 10]);
        assert_eq!(&tail[10..], b"tail");
    }
    {
        let engine = Engine::open_with_local_key(&root, None)?;
        assert!(engine.read_writable("/Docs/note.bin", 0, 10).is_err());
        assert!(
            engine
                .export_staged("/Docs/note.bin", &directory.path().join("blocked.bin"))
                .is_err()
        );
    }
    {
        let engine = Engine::open_with_local_key(&root, Some(&key))?;
        assert_eq!(engine.read_writable("/Docs/note.bin", 0, 100)?.len(), 14);
    }
    Ok(())
}

#[test]
fn legacy_plaintext_chunks_remain_readable_after_enabling_local_encryption()
-> Result<(), Box<dyn StdError>> {
    let directory = tempfile::tempdir()?;
    let root = directory.path().join("repository");
    let source = directory.path().join("legacy.bin");
    let plaintext = b"legacy plaintext chunk";
    fs::write(&source, plaintext)?;
    {
        let mut engine = Engine::open(&root)?;
        let task = engine.enqueue(&source, "/Docs/legacy.bin", 1024)?;
        engine.run(task.id, None)?;
        engine.create_staged_file("/Docs/legacy-staged.txt")?;
        engine.write_staged("/Docs/legacy-staged.txt", 0, b"legacy staging plaintext")?;
        engine.flush_staged("/Docs/legacy-staged.txt")?;
    }
    let key = write_encryption_config(&root, "legacy migration passphrase")?;
    {
        let mut engine = Engine::open_with_local_key(&root, Some(&key))?;
        assert_eq!(
            engine.read_range("/Docs/legacy.bin", 0, plaintext.len() as u32)?,
            plaintext
        );
        let report = engine.encrypt_local_storage()?;
        assert!(report.blobs_encrypted >= 1);
        assert_eq!(report.staging_encrypted, 1);
        assert_eq!(report.staging_bytes, 24);
        let repeated = engine.encrypt_local_storage()?;
        assert_eq!(repeated.blobs_encrypted, 0);
        assert_eq!(repeated.staging_encrypted, 0);
        assert_eq!(
            engine.read_writable("/Docs/legacy-staged.txt", 0, 100)?,
            b"legacy staging plaintext"
        );
        let staged = engine
            .staged_file("/Docs/legacy-staged.txt")?
            .ok_or("staged file missing")?;
        assert!(
            fs::read(root.join("staging").join(format!("{}.bin", staged.id)))?
                .starts_with(b"TDTSTG01")
        );
    }
    // A newly queued chunk after enabling encryption is stored encrypted.
    let new_source = directory.path().join("new.bin");
    fs::write(&new_source, b"new encrypted chunk")?;
    {
        let mut engine = Engine::open_with_local_key(&root, Some(&key))?;
        let task = engine.enqueue(&new_source, "/Docs/new.bin", 1024)?;
        engine.run(task.id, None)?;
        let digest = {
            use sha2::{Digest, Sha256};
            Sha256::digest(b"new encrypted chunk")
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<String>()
        };
        assert!(fs::read(root.join("blobs").join(digest))?.starts_with(b"TDENC1"));
    }
    Ok(())
}
