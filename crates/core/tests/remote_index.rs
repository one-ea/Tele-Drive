use std::{error::Error, fs};
use tele_drive_core::{DirectoryBinding, Engine, RemoteVersion};

#[test]
fn remote_versions_move_with_directories_and_conflicting_import_rolls_back()
-> Result<(), Box<dyn Error>> {
    let directory = tempfile::tempdir()?;
    let root = directory.path().join("repository");
    let mut engine = Engine::open(&root)?;
    let version = RemoteVersion {
        path: "/Documents/Nested/file.bin".into(),
        version: 1,
        chat_id: -100,
        message_id: 123,
        sha256: "a".repeat(64),
        content_sha256: "a".repeat(64),
        multipart: false,
        encrypted: false,
    };
    engine.import_remote_index(&["/Documents/Empty".into()], std::slice::from_ref(&version))?;
    let ids = engine.directories()?;
    let mut second = version.clone();
    second.version = 2;
    second.message_id = 124;
    engine.import_remote_index(&[], &[second])?;
    engine.import_remote_index(&[], std::slice::from_ref(&version))?;
    assert_eq!(engine.remote_versions()?.len(), 2);
    assert!(engine.create_directory(&version.path).is_err());
    let source = directory.path().join("source");
    fs::write(&source, b"source")?;
    assert!(engine.enqueue(&source, &version.path, 4).is_err());
    let mut new = version.clone();
    new.path = "/New/file.bin".into();
    let mut conflict = version.clone();
    conflict.message_id = 999;
    assert!(engine.import_remote_index(&[], &[new, conflict]).is_err());
    assert!(
        !engine
            .directories()?
            .iter()
            .any(|directory| directory.path == "/New")
    );
    engine.rename_directory("/Documents", "/Archive")?;
    let versions = engine.remote_versions()?;
    assert!(
        versions
            .iter()
            .all(|version| version.path == "/Archive/Nested/file.bin")
    );
    assert_eq!(versions[0].message_id, 123);
    assert_eq!(
        engine
            .directories()?
            .iter()
            .find(|directory| directory.path == "/Archive")
            .ok_or("missing directory")?
            .id,
        ids.iter()
            .find(|directory| directory.path == "/Documents")
            .ok_or("missing original directory")?
            .id
    );
    drop(engine);
    assert_eq!(Engine::open(&root)?.remote_versions()?, versions);
    Ok(())
}

#[test]
fn binding_reimport_keeps_moved_path_and_tree_move_preserves_topic_identity()
-> Result<(), Box<dyn Error>> {
    let directory = tempfile::tempdir()?;
    let root = directory.path().join("repository");
    let mut engine = Engine::open(&root)?;
    let binding = DirectoryBinding {
        space_id: "space".into(),
        directory_id: "dir".into(),
        name: "Documents".into(),
        logical_path: "/Documents".into(),
        chat_id: -100,
        topic_id: 7,
        account_id: 42,
    };
    engine.import_directory_bindings(std::slice::from_ref(&binding))?;
    engine.rename_directory("/Documents", "/Archive/Documents")?;
    engine.import_directory_bindings(std::slice::from_ref(&binding))?;
    let current = engine.directory_bindings()?;
    assert_eq!(current.len(), 1);
    assert_eq!(current[0].logical_path, "/Archive/Documents");
    assert_eq!(current[0].topic_id, 7);
    let mut conflict = binding.clone();
    conflict.topic_id = 8;
    assert!(engine.import_directory_bindings(&[conflict]).is_err());
    assert_eq!(engine.directory_bindings()?, current);
    let spaces = engine.remote_spaces()?;
    assert_eq!(spaces.len(), 1);
    assert_eq!(spaces[0].space_id, "space");
    assert_eq!(spaces[0].account_id, 42);
    assert_eq!(spaces[0].chat_id, -100);
    assert_eq!(spaces[0].directory_count, 1);
    drop(engine);
    assert_eq!(Engine::open(root)?.directory_bindings()?, current);
    Ok(())
}

#[test]
fn encrypted_remote_versions_preserve_flag_and_allow_distinct_plaintext_digest()
-> Result<(), Box<dyn Error>> {
    let directory = tempfile::tempdir()?;
    let root = directory.path().join("repository");
    let mut engine = Engine::open(&root)?;
    let version = RemoteVersion {
        path: "/Documents/secret.bin".into(),
        version: 1,
        chat_id: -100,
        message_id: 10,
        sha256: "a".repeat(64),
        content_sha256: "b".repeat(64),
        multipart: false,
        encrypted: true,
    };
    engine.import_remote_index(&[], std::slice::from_ref(&version))?;
    let versions = engine.remote_versions()?;
    assert_eq!(versions.len(), 1);
    assert_eq!(versions[0], version);
    assert!(versions[0].encrypted);
    let mut conflict = version.clone();
    conflict.encrypted = false;
    assert!(engine.import_remote_index(&[], &[conflict]).is_err());
    let plain = RemoteVersion {
        path: "/Documents/plain.bin".into(),
        version: 1,
        chat_id: -100,
        message_id: 11,
        sha256: "a".repeat(64),
        content_sha256: "b".repeat(64),
        multipart: false,
        encrypted: false,
    };
    assert!(engine.import_remote_index(&[], &[plain]).is_err());
    Ok(())
}

#[test]
fn latest_remote_versions_report_one_row_per_path() -> Result<(), Box<dyn Error>> {
    let directory = tempfile::tempdir()?;
    let root = directory.path().join("repository");
    let mut engine = Engine::open(&root)?;
    let base = RemoteVersion {
        path: "/Documents/file.bin".into(),
        version: 1,
        chat_id: -100,
        message_id: 10,
        sha256: "a".repeat(64),
        content_sha256: "a".repeat(64),
        multipart: false,
        encrypted: false,
    };
    let mut newer = base.clone();
    newer.version = 2;
    newer.message_id = 11;
    newer.sha256 = "b".repeat(64);
    newer.content_sha256 = "b".repeat(64);
    let mut other = base.clone();
    other.path = "/Documents/second.bin".into();
    other.message_id = 12;
    engine.import_remote_index(&[], &[base.clone(), newer.clone(), other.clone()])?;
    let latest = engine.latest_remote_versions()?;
    assert_eq!(latest.len(), 2);
    assert_eq!(latest[0].path, "/Documents/file.bin");
    assert_eq!(latest[0].version, 2);
    assert_eq!(latest[0].message_id, 11);
    assert_eq!(latest[1].path, "/Documents/second.bin");
    assert_eq!(latest[1].version, 1);
    // All retained versions stay available for history and recovery.
    assert_eq!(engine.remote_versions()?.len(), 3);
    Ok(())
}

#[test]
fn remote_versions_for_path_orders_descending_and_normalizes_case() -> Result<(), Box<dyn Error>> {
    let directory = tempfile::tempdir()?;
    let root = directory.path().join("repository");
    let mut engine = Engine::open(&root)?;
    let v1 = RemoteVersion {
        path: "/Documents/History.bin".into(),
        version: 1,
        chat_id: -100,
        message_id: 21,
        sha256: "a".repeat(64),
        content_sha256: "a".repeat(64),
        multipart: false,
        encrypted: false,
    };
    let mut v2 = v1.clone();
    v2.version = 2;
    v2.message_id = 22;
    v2.sha256 = "b".repeat(64);
    v2.content_sha256 = "b".repeat(64);
    engine.import_remote_index(&[], &[v1, v2])?;
    let history = engine.remote_versions_for_path("/documents/history.bin")?;
    assert_eq!(history.len(), 2);
    assert_eq!(history[0].version, 2);
    assert_eq!(history[1].version, 1);
    assert!(
        engine
            .remote_versions_for_path("/Documents/missing.bin")?
            .is_empty()
    );
    Ok(())
}
