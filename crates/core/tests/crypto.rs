use std::{error::Error as StdError, fs};

use tele_drive_core::crypto::{
    VaultKeyMaterial, decrypt_file, decrypt_range, encrypt_file, reencrypt_file, reencrypt_tree,
};

const HEADER_LEN: usize = 43;

#[test]
fn vault_material_unlocks_exports_changes_passphrase_and_keeps_master_key()
-> Result<(), Box<dyn StdError>> {
    let material = VaultKeyMaterial::create("correct horse battery staple")?;
    let key = material.unlock("correct horse battery staple")?;
    assert!(material.unlock("wrong passphrase").is_err());
    let exported = material.to_json()?;
    assert!(!exported.contains("correct horse"));
    let imported = VaultKeyMaterial::from_json(&exported)?;
    assert_eq!(imported.unlock("correct horse battery staple")?, key);
    let rotated = material.change_passphrase(
        "correct horse battery staple",
        "new passphrase for device two",
    )?;
    assert!(rotated.unlock("correct horse battery staple").is_err());
    assert_eq!(rotated.unlock("new passphrase for device two")?, key);
    assert_ne!(rotated.salt, material.salt);
    let malformed = exported.replace("tele-drive-vault", "unknown");
    assert!(VaultKeyMaterial::from_json(&malformed).is_err());
    Ok(())
}

#[test]
fn encrypted_files_roundtrip_empty_multi_chunk_and_random_range() -> Result<(), Box<dyn StdError>> {
    let directory = tempfile::tempdir()?;
    let material = VaultKeyMaterial::create("passphrase")?;
    let key = material.unlock("passphrase")?;
    let plaintext: Vec<u8> = (0..5000_u32).map(|index| (index % 251) as u8).collect();
    let source = directory.path().join("plain.bin");
    let encrypted = directory.path().join("plain.enc");
    let restored = directory.path().join("restored.bin");
    fs::write(&source, &plaintext)?;
    let report = encrypt_file(&key, &source, &encrypted, 1024)?;
    assert_eq!(report.original_size, 5000);
    assert_eq!(report.chunk_count, 5);
    assert_eq!(report.ciphertext_size, (HEADER_LEN + 5000 + 5 * 16) as u64);
    assert_eq!(decrypt_file(&key, &encrypted, &restored)?, 5000);
    assert_eq!(fs::read(&restored)?, plaintext);
    // Range reads crossing chunk boundaries return exact plaintext slices.
    assert_eq!(decrypt_range(&key, &encrypted, 0, 100)?, plaintext[..100]);
    assert_eq!(
        decrypt_range(&key, &encrypted, 1000, 100)?,
        plaintext[1000..1100]
    );
    assert_eq!(
        decrypt_range(&key, &encrypted, 4900, 1000)?,
        plaintext[4900..]
    );
    assert!(decrypt_range(&key, &encrypted, 5000, 10)?.is_empty());
    assert!(decrypt_range(&key, &encrypted, 0, 0)?.is_empty());

    // Empty file still has one authenticated empty chunk.
    let empty = directory.path().join("empty.bin");
    let empty_encrypted = directory.path().join("empty.enc");
    let empty_out = directory.path().join("empty.out");
    fs::write(&empty, b"")?;
    let report = encrypt_file(&key, &empty, &empty_encrypted, 1024)?;
    assert_eq!(report.original_size, 0);
    assert_eq!(report.chunk_count, 1);
    assert_eq!(decrypt_file(&key, &empty_encrypted, &empty_out)?, 0);
    assert_eq!(fs::read(&empty_out)?, b"");
    assert!(decrypt_range(&key, &empty_encrypted, 0, 10)?.is_empty());
    // Existing destinations are never overwritten.
    assert!(encrypt_file(&key, &source, &encrypted, 1024).is_err());
    assert!(decrypt_file(&key, &encrypted, &restored).is_err());
    Ok(())
}

#[test]
fn tampering_with_ciphertext_order_or_length_fails_verification() -> Result<(), Box<dyn StdError>> {
    let directory = tempfile::tempdir()?;
    let material = VaultKeyMaterial::create("passphrase")?;
    let key = material.unlock("passphrase")?;
    let plaintext: Vec<u8> = (0..3000_u32).map(|index| (index % 199) as u8).collect();
    let source = directory.path().join("plain.bin");
    let encrypted = directory.path().join("plain.enc");
    fs::write(&source, &plaintext)?;
    encrypt_file(&key, &source, &encrypted, 1024)?;
    let original = fs::read(&encrypted)?;

    // Tamper in the last chunk: full decrypt fails, but a range in chunk 0
    // succeeds because it only reads the covering chunk.
    let mut tampered = original.clone();
    let last_chunk_start = HEADER_LEN + 2 * (1024 + 16);
    tampered[last_chunk_start + 3] ^= 0xff;
    let tampered_path = directory.path().join("tampered.enc");
    fs::write(&tampered_path, &tampered)?;
    assert!(decrypt_file(&key, &tampered_path, &directory.path().join("out1.bin")).is_err());
    assert_eq!(
        decrypt_range(&key, &tampered_path, 0, 100)?,
        plaintext[..100]
    );
    assert!(decrypt_range(&key, &tampered_path, 2100, 100).is_err());

    // Swap chunk 0 and chunk 1 ciphertexts; both full decrypt and ranges fail.
    let mut reordered = original.clone();
    let chunk_len = 1024 + 16;
    let first: Vec<u8> = original[HEADER_LEN..HEADER_LEN + chunk_len].to_vec();
    let second: Vec<u8> = original[HEADER_LEN + chunk_len..HEADER_LEN + 2 * chunk_len].to_vec();
    reordered[HEADER_LEN..HEADER_LEN + chunk_len].copy_from_slice(&second);
    reordered[HEADER_LEN + chunk_len..HEADER_LEN + 2 * chunk_len].copy_from_slice(&first);
    let reordered_path = directory.path().join("reordered.enc");
    fs::write(&reordered_path, &reordered)?;
    assert!(decrypt_file(&key, &reordered_path, &directory.path().join("out2.bin")).is_err());
    assert!(decrypt_range(&key, &reordered_path, 0, 10).is_err());

    // Truncating or extending the ciphertext fails header/length validation.
    let truncated_path = directory.path().join("truncated.enc");
    fs::write(&truncated_path, &original[..original.len() - 1])?;
    assert!(decrypt_file(&key, &truncated_path, &directory.path().join("out3.bin")).is_err());
    assert!(decrypt_range(&key, &truncated_path, 0, 10).is_err());
    let extended_path = directory.path().join("extended.enc");
    let mut extended = original.clone();
    extended.push(0);
    fs::write(&extended_path, &extended)?;
    assert!(decrypt_file(&key, &extended_path, &directory.path().join("out4.bin")).is_err());

    // Changing the header chunk size or chunk count fails validation.
    let mut bad_header = original.clone();
    bad_header[7] ^= 0x01;
    let bad_header_path = directory.path().join("bad-header.enc");
    fs::write(&bad_header_path, &bad_header)?;
    assert!(decrypt_file(&key, &bad_header_path, &directory.path().join("out5.bin")).is_err());
    assert!(decrypt_range(&key, &bad_header_path, 0, 10).is_err());
    let mut bad_count = original.clone();
    bad_count[35] ^= 0x01;
    let bad_count_path = directory.path().join("bad-count.enc");
    fs::write(&bad_count_path, &bad_count)?;
    assert!(decrypt_file(&key, &bad_count_path, &directory.path().join("out6.bin")).is_err());
    Ok(())
}

#[test]
fn callback_range_reads_only_covering_chunks_and_validates_header() -> Result<(), Box<dyn StdError>>
{
    use tele_drive_core::crypto::{decrypt_range_with, encrypted_file_size};
    let directory = tempfile::tempdir()?;
    let source = directory.path().join("source.bin");
    let encrypted = directory.path().join("source.enc");
    let plaintext: Vec<u8> = (0..100_u8).collect();
    fs::write(&source, &plaintext)?;
    let key = [11_u8; 32];
    encrypt_file(&key, &source, &encrypted, 16)?;
    let bytes = fs::read(&encrypted)?;
    assert_eq!(encrypted_file_size(&bytes[..43])?, 100);
    let slice = |offset: u64, length: usize| -> Result<Vec<u8>, tele_drive_core::Error> {
        let start = usize::try_from(offset)
            .map_err(|_| tele_drive_core::Error::Integrity("range offset overflow".into()))?;
        let end = start
            .checked_add(length)
            .ok_or_else(|| tele_drive_core::Error::Integrity("range overflow".into()))?;
        bytes
            .get(start..end)
            .map(<[u8]>::to_vec)
            .ok_or_else(|| tele_drive_core::Error::Integrity("range read out of bounds".into()))
    };
    let mut reads = Vec::new();
    let range = decrypt_range_with(&key, 30, 25, |offset, length| {
        reads.push((offset, length));
        slice(offset, length)
    })?;
    assert_eq!(range, plaintext[30..55]);
    // Header plus chunks 1, 2 and 3 cover bytes 30..55 with chunk size 16.
    assert_eq!(reads.len(), 4);
    assert_eq!(reads[0], (0, 43));
    assert_eq!(reads[1].1, 16 + 16);
    assert_eq!(decrypt_range_with(&key, 200, 10, slice)?, Vec::<u8>::new());
    assert!(decrypt_range_with(&[12_u8; 32], 30, 25, slice).is_err());
    Ok(())
}

#[test]
fn byte_buffer_encryption_roundtrips_empty_multichunk_and_rejects_tampering()
-> Result<(), Box<dyn StdError>> {
    use tele_drive_core::crypto::{decrypt_bytes, encrypt_bytes, is_encrypted_bytes};
    let key = [7_u8; 32];
    let empty = encrypt_bytes(&key, b"", 16)?;
    assert!(is_encrypted_bytes(&empty));
    assert_eq!(decrypt_bytes(&key, &empty)?, Vec::<u8>::new());
    let plaintext: Vec<u8> = (0..100_u8).collect();
    let encrypted = encrypt_bytes(&key, &plaintext, 16)?;
    assert!(is_encrypted_bytes(&encrypted));
    assert!(!encrypted.windows(4).any(|window| window == &plaintext[..4]));
    assert_eq!(decrypt_bytes(&key, &encrypted)?, plaintext);
    assert!(decrypt_bytes(&[8_u8; 32], &encrypted).is_err());
    let mut tampered = encrypted.clone();
    let last = tampered.len() - 1;
    tampered[last] ^= 0x01;
    assert!(decrypt_bytes(&key, &tampered).is_err());
    assert!(decrypt_bytes(&key, &encrypted[..encrypted.len() - 1]).is_err());
    assert!(decrypt_bytes(&key, &encrypted[..10]).is_err());
    assert!(!is_encrypted_bytes(b"plain"));
    Ok(())
}

#[test]
fn recovery_material_unlocks_files_on_another_device() -> Result<(), Box<dyn StdError>> {
    let directory = tempfile::tempdir()?;
    let device_one = VaultKeyMaterial::create("device one passphrase")?;
    let key_one = device_one.unlock("device one passphrase")?;
    let source = directory.path().join("source.bin");
    let encrypted = directory.path().join("source.enc");
    let restored = directory.path().join("restored.bin");
    fs::write(&source, b"cross-device encrypted content")?;
    encrypt_file(&key_one, &source, &encrypted, 16)?;

    let recovery = device_one.to_json()?;
    let device_two = VaultKeyMaterial::from_json(&recovery)?;
    let key_two = device_two.unlock("device one passphrase")?;
    assert_eq!(key_one, key_two);
    decrypt_file(&key_two, &encrypted, &restored)?;
    assert_eq!(fs::read(&restored)?, b"cross-device encrypted content");
    assert_eq!(
        decrypt_range(&key_two, &encrypted, 15, 20)?,
        b"crypted content"
    );

    // Master-key rotation re-encrypts content while preserving random access.
    let rotated_material = VaultKeyMaterial::create("new master passphrase")?;
    let rotated_key = rotated_material.unlock("new master passphrase")?;
    let reencrypted = directory.path().join("source-rotated.enc");
    let restored_rotated = directory.path().join("restored-rotated.bin");
    reencrypt_file(&key_one, &rotated_key, &encrypted, &reencrypted)?;
    assert!(
        decrypt_file(
            &key_one,
            &reencrypted,
            &directory.path().join("old-key.bin")
        )
        .is_err()
    );
    decrypt_file(&rotated_key, &reencrypted, &restored_rotated)?;
    assert_eq!(
        fs::read(&restored_rotated)?,
        b"cross-device encrypted content"
    );
    assert_eq!(
        decrypt_range(&rotated_key, &reencrypted, 15, 20)?,
        b"crypted content"
    );
    Ok(())
}

#[test]
fn directory_key_rotation_is_verified_and_resumable() -> Result<(), Box<dyn StdError>> {
    let directory = tempfile::tempdir()?;
    let source_root = directory.path().join("encrypted");
    let rotated_root = directory.path().join("rotated");
    fs::create_dir_all(source_root.join("nested"))?;
    let old = VaultKeyMaterial::create("old")?;
    let new = VaultKeyMaterial::create("new")?;
    let old_key = old.unlock("old")?;
    let new_key = new.unlock("new")?;
    for (relative, content) in [
        ("one.enc", b"first file contents".as_slice()),
        ("nested/two.enc", b"second file contents".as_slice()),
    ] {
        let plain = directory.path().join(format!("{relative}.plain"));
        let encrypted = source_root.join(relative);
        if let Some(parent) = plain.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&plain, content)?;
        encrypt_file(&old_key, &plain, &encrypted, 8)?;
    }
    let first = reencrypt_tree(&old_key, &new_key, &source_root, &rotated_root)?;
    assert_eq!(first.files, 2);
    assert_eq!(first.reencrypted, 2);
    assert_eq!(first.resumed, 0);
    let second = reencrypt_tree(&old_key, &new_key, &source_root, &rotated_root)?;
    assert_eq!(second.files, 2);
    assert_eq!(second.reencrypted, 0);
    assert_eq!(second.resumed, 2);
    for relative in ["one.enc", "nested/two.enc"] {
        let decrypted = directory.path().join("outputs").join(relative);
        if let Some(parent) = decrypted.parent() {
            fs::create_dir_all(parent)?;
        }
        decrypt_file(&new_key, &rotated_root.join(relative), &decrypted)?;
        assert!(fs::metadata(decrypted)?.len() > 0);
    }
    let manifest = rotated_root.join(".tele-drive-rekey.json");
    let mut manifest_text = fs::read_to_string(&manifest)?;
    manifest_text = manifest_text.replace("tele-drive-rekey", "corrupt-rekey");
    fs::write(&manifest, manifest_text)?;
    assert!(reencrypt_tree(&old_key, &new_key, &source_root, &rotated_root).is_err());
    Ok(())
}
