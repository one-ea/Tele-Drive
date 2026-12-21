use std::{error::Error as StdError, fs};

use tele_drive_core::{Engine, Error, StagingState, TrashKind};

#[test]
fn staged_file_delete_moves_to_trash_and_restore_preserves_content_and_state()
-> Result<(), Box<dyn StdError>> {
    let directory = tempfile::tempdir()?;
    let root = directory.path().join("repository");
    let mut engine = Engine::open(&root)?;
    engine.write_staged("/Docs/note.txt", 0, b"pending payload")?;
    let flushed = engine.flush_staged("/Docs/note.txt")?;
    let digest = flushed.sha256.clone().ok_or("missing digest")?;
    let uploading = engine.mark_staged_uploading("/Docs/note.txt")?;
    assert_eq!(uploading.state, StagingState::Uploading);

    engine.delete_writable("/Docs/note.txt")?;
    assert!(engine.staged_file("/Docs/note.txt")?.is_none());
    assert!(engine.workspace()?.is_empty());
    assert!(matches!(
        engine.read_writable("/Docs/note.txt", 0, 10),
        Err(Error::NotFound(_))
    ));
    let trash = engine.trash()?;
    assert_eq!(trash.len(), 1);
    assert_eq!(trash[0].kind, TrashKind::File);
    assert_eq!(trash[0].original_path, "/Docs/note.txt");
    assert_eq!(trash[0].name, "note.txt");
    assert_eq!(trash[0].size, 15);
    assert_eq!(trash[0].sha256.as_deref(), Some(digest.as_str()));
    let id = trash[0].id;

    // Restoring to the original path returns the staged file to pending.
    let outcome = engine.restore_trash(id, None)?;
    assert_eq!(outcome.path, "/Docs/note.txt");
    assert!(outcome.staged);
    assert!(!outcome.completed);
    assert!(engine.trash()?.is_empty());
    let restored = engine
        .staged_file("/Docs/note.txt")?
        .ok_or("missing restored staging")?;
    assert_eq!(restored.state, StagingState::Pending);
    assert_eq!(restored.sha256.as_deref(), Some(digest.as_str()));
    assert_eq!(
        engine.read_writable("/Docs/note.txt", 0, 100)?,
        b"pending payload"
    );

    // A second entry can be restored to a different destination.
    engine.delete_writable("/Docs/note.txt")?;
    let id = engine.trash()?[0].id;
    let outcome = engine.restore_trash(id, Some("/Archive/copy.txt"))?;
    assert_eq!(outcome.path, "/Archive/copy.txt");
    assert_eq!(
        engine.read_writable("/Archive/copy.txt", 0, 100)?,
        b"pending payload"
    );
    Ok(())
}

#[test]
fn completed_file_delete_and_restore_keep_content_and_conflicts_are_rejected()
-> Result<(), Box<dyn StdError>> {
    let directory = tempfile::tempdir()?;
    let root = directory.path().join("repository");
    let source = directory.path().join("source.bin");
    fs::write(&source, b"completed bytes")?;
    let mut engine = Engine::open(&root)?;
    let task = engine.enqueue(&source, "/Docs/old.bin", 4)?;
    engine.run(task.id, None)?;
    let file_id = engine.files()?[0].id;

    engine.delete_writable("/Docs/old.bin")?;
    assert!(engine.files()?.is_empty());
    assert!(matches!(
        engine.read_writable("/Docs/old.bin", 0, 100),
        Err(Error::NotFound(_))
    ));
    let entry = engine.trash()?.remove(0);
    assert_eq!(entry.kind, TrashKind::File);
    assert_eq!(entry.size, 15);
    let id = entry.id;

    // Restoring to a path occupied by a directory is a conflict.
    engine.create_directory("/Archive")?;
    assert!(matches!(
        engine.restore_trash(id, Some("/Archive")),
        Err(Error::Conflict(_))
    ));
    assert_eq!(engine.trash()?.len(), 1);

    let outcome = engine.restore_trash(id, None)?;
    assert!(outcome.completed);
    assert!(!outcome.staged);
    let files = engine.files()?;
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].id, file_id);
    assert_eq!(
        engine.read_writable("/Docs/old.bin", 0, 100)?,
        b"completed bytes"
    );

    // Deleting and restoring to a renamed destination moves the task path too.
    engine.delete_writable("/Docs/old.bin")?;
    let id = engine.trash()?[0].id;
    let outcome = engine.restore_trash(id, Some("/Docs/new.bin"))?;
    assert_eq!(outcome.path, "/Docs/new.bin");
    assert_eq!(
        engine.read_writable("/Docs/new.bin", 0, 100)?,
        b"completed bytes"
    );
    assert!(
        engine
            .files()?
            .iter()
            .all(|entry| entry.path == "/Docs/new.bin")
    );
    Ok(())
}

#[test]
fn overlay_trash_restores_both_layers_and_empty_trash_removes_backing_files()
-> Result<(), Box<dyn StdError>> {
    let directory = tempfile::tempdir()?;
    let root = directory.path().join("repository");
    let source = directory.path().join("source.bin");
    fs::write(&source, b"original")?;
    let mut engine = Engine::open(&root)?;
    let task = engine.enqueue(&source, "/Docs/report.bin", 4)?;
    engine.run(task.id, None)?;
    engine.write_staged("/Docs/report.bin", 0, b"ORIGINAL")?;
    let staged = engine
        .staged_file("/Docs/report.bin")?
        .ok_or("missing staging")?;
    assert_eq!(staged.size, 8);
    let staging_file = engine.staging_file_path("/Docs/report.bin")?;

    engine.delete_writable("/Docs/report.bin")?;
    assert!(engine.files()?.is_empty());
    assert!(engine.workspace()?.is_empty());
    let entry = engine.trash()?.remove(0);
    assert!(staging_file.is_file(), "backing file must survive deletion");

    let outcome = engine.restore_trash(entry.id, None)?;
    assert!(outcome.staged);
    assert!(outcome.completed);
    assert_eq!(
        engine.read_writable("/Docs/report.bin", 0, 100)?,
        b"ORIGINAL"
    );
    assert_eq!(engine.read_range("/Docs/report.bin", 0, 100)?, b"original");

    // Emptying the bin permanently removes the staged backing file.
    engine.delete_writable("/Docs/report.bin")?;
    let entry = engine.trash()?.remove(0);
    assert_eq!(engine.empty_trash(Some(entry.id))?, 1);
    assert!(engine.trash()?.is_empty());
    assert!(!staging_file.exists());
    assert!(matches!(
        engine.restore_trash(entry.id, None),
        Err(Error::NotFound(_))
    ));

    // Emptying all entries reports how many were removed.
    engine.write_staged("/Docs/a.txt", 0, b"a")?;
    engine.write_staged("/Docs/b.txt", 0, b"b")?;
    engine.delete_writable("/Docs/a.txt")?;
    engine.delete_writable("/Docs/b.txt")?;
    assert_eq!(engine.empty_trash(None)?, 2);
    assert!(engine.trash()?.is_empty());
    assert!(engine.staged_file("/Docs/a.txt")?.is_none());
    Ok(())
}

#[test]
fn directories_and_replaced_rename_targets_are_trashed_and_restorable()
-> Result<(), Box<dyn StdError>> {
    let directory = tempfile::tempdir()?;
    let root = directory.path().join("repository");
    let mut engine = Engine::open(&root)?;
    engine.create_directory("/Empty")?;
    engine.delete_writable("/Empty")?;
    assert!(
        engine
            .directories()?
            .iter()
            .all(|entry| entry.path != "/Empty")
    );
    let entry = engine.trash()?.remove(0);
    assert_eq!(entry.kind, TrashKind::Directory);
    assert_eq!(entry.original_path, "/Empty");
    let outcome = engine.restore_trash(entry.id, None)?;
    assert_eq!(outcome.kind, TrashKind::Directory);
    assert!(
        engine
            .directories()?
            .iter()
            .any(|entry| entry.path == "/Empty")
    );

    // An empty directory whose parent is now a file cannot be restored.
    engine.delete_writable("/Empty")?;
    let id = engine.trash()?[0].id;
    engine.write_staged("/Empty", 0, b"now a file")?;
    assert!(matches!(
        engine.restore_trash(id, None),
        Err(Error::Conflict(_))
    ));
    // It can still be restored under a free path.
    let outcome = engine.restore_trash(id, Some("/Moved/Empty"))?;
    assert_eq!(outcome.path, "/Moved/Empty");
    assert!(
        engine
            .directories()?
            .iter()
            .any(|entry| entry.path == "/Moved/Empty")
    );

    // Editor-style replacement moves the old target to the recycle bin.
    engine.write_staged("/Docs/doc.txt", 0, b"old")?;
    engine.flush_staged("/Docs/doc.txt")?;
    engine.write_staged("/Docs/.doc.tmp", 0, b"new")?;
    engine.rename_writable("/Docs/.doc.tmp", "/Docs/doc.txt", true)?;
    assert_eq!(engine.read_writable("/Docs/doc.txt", 0, 100)?, b"new");
    let trash = engine.trash()?;
    let replaced = trash
        .iter()
        .find(|entry| entry.original_path == "/Docs/doc.txt")
        .ok_or("missing replaced target in trash")?;
    assert_eq!(replaced.size, 3);
    let outcome = engine.restore_trash(replaced.id, Some("/Docs/old.txt"))?;
    assert_eq!(outcome.path, "/Docs/old.txt");
    assert_eq!(engine.read_writable("/Docs/old.txt", 0, 100)?, b"old");
    Ok(())
}
