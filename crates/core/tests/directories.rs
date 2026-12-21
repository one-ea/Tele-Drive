use std::{error::Error, fs};
use tele_drive_core::Engine;

#[test]
fn empty_nested_directories_survive_reopen_and_prevent_file_collisions()
-> Result<(), Box<dyn Error>> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("repo");
    let source = temp.path().join("source");
    fs::write(&source, b"content")?;
    let mut engine = Engine::open(&root)?;
    let entry = engine.create_directory("/Documents/Empty/Nested")?;
    assert_eq!(engine.directories()?.len(), 3);
    assert_eq!(
        engine.create_directory("/documents/empty/nested")?.id,
        entry.id
    );
    assert!(engine.enqueue(&source, "/Documents/Empty", 4).is_err());
    assert!(engine.enqueue(&source, "/Documents", 4).is_err());
    let task = engine.enqueue(&source, "/Files/a.bin", 4)?;
    engine.run(task.id, None)?;
    assert!(engine.create_directory("/Files/a.bin/child").is_err());
    assert!(engine.create_directory("/Files/a.bin").is_err());
    engine.rename("/Files/a.bin", "/Moved/child/a.bin")?;
    assert!(
        engine
            .directories()?
            .iter()
            .any(|entry| entry.path == "/Moved/child")
    );
    drop(engine);
    let engine = Engine::open(&root)?;
    assert!(
        engine
            .directories()?
            .iter()
            .any(|existing| existing.id == entry.id && existing.path == entry.path)
    );
    assert_eq!(engine.files()?.len(), 1);
    Ok(())
}

#[test]
fn version_one_migration_preserves_files_and_backfills_parents() -> Result<(), Box<dyn Error>> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("repo");
    let source = temp.path().join("source");
    fs::write(&source, b"existing")?;
    let mut engine = Engine::open(&root)?;
    let task = engine.enqueue(&source, "/Legacy/Deep/file.bin", 4)?;
    engine.run(task.id, None)?;
    drop(engine);
    let connection = rusqlite::Connection::open(root.join("metadata.db"))?;
    connection.execute_batch(
        "DROP TABLE directory_bindings; DROP TABLE remote_versions; DROP TABLE directories; PRAGMA user_version=1;",
    )?;
    drop(connection);
    let engine = Engine::open(&root)?;
    assert_eq!(engine.directories()?.len(), 2);
    assert_eq!(engine.files()?[0].path, "/Legacy/Deep/file.bin");
    drop(engine);
    assert_eq!(Engine::open(&root)?.directories()?.len(), 2);
    Ok(())
}

#[test]
fn directory_move_is_atomic_preserves_ids_and_rejects_active_transfers()
-> Result<(), Box<dyn Error>> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("repo");
    let source = temp.path().join("source");
    fs::write(&source, b"unchanged content")?;
    let mut engine = Engine::open(&root)?;
    let dir = engine.create_directory("/资料/空目录")?;
    let task = engine.enqueue(&source, "/资料/子目录/a.bin", 4)?;
    assert!(engine.rename_directory("/资料", "/归档").is_err());
    assert!(
        engine
            .directories()?
            .iter()
            .any(|d| d.id == dir.id && d.path == dir.path)
    );
    engine.run(task.id, None)?;
    let file = engine.files()?[0].clone();
    engine.rename_directory("/资料", "/归档/资料")?;
    assert!(
        engine
            .directories()?
            .iter()
            .any(|d| d.id == dir.id && d.path == "/归档/资料/空目录")
    );
    assert_eq!(engine.files()?[0].id, file.id);
    assert_eq!(engine.files()?[0].sha256, file.sha256);
    assert_eq!(engine.files()?[0].path, "/归档/资料/子目录/a.bin");
    assert!(engine.rename_directory("/归档", "/归档/内部").is_err());
    engine.create_directory("/Occupied")?;
    assert!(engine.rename_directory("/归档", "/Occupied").is_err());
    drop(engine);
    let engine = Engine::open(&root)?;
    assert_eq!(engine.files()?[0].id, file.id);
    Ok(())
}
