use std::error::Error as StdError;

use tele_drive_core::{
    Engine, Error, ImportCandidate, ImportSourceKind, ImportStatus, ImportStatusUpdate,
};

fn candidate(
    kind: ImportSourceKind,
    title: &str,
    chat_id: i64,
    message_id: i64,
    file_id: i64,
    name: &str,
    size: u64,
) -> ImportCandidate {
    ImportCandidate {
        source_kind: kind,
        source_title: title.into(),
        chat_id,
        message_id,
        file_id,
        original_name: name.into(),
        size,
        source_date: Some(1_760_000_000),
        status: ImportStatus::Available,
        last_error: None,
    }
}

#[test]
fn imports_map_names_deduplicate_and_avoid_local_conflicts() -> Result<(), Box<dyn StdError>> {
    let directory = tempfile::tempdir()?;
    let root = directory.path().join("repository");
    let mut engine = Engine::open(&root)?;
    // Pre-existing local file occupies the first mapped report path.
    engine.create_staged_file("/Imported/Team/report.txt")?;
    // A local file at the folder path blocks that folder name.
    engine.create_staged_file("/Imported/Blocked")?;

    let summary = engine.import_candidates(
        "/Imported",
        &[
            candidate(
                ImportSourceKind::Saved,
                "Saved Messages",
                42,
                10,
                100,
                "cafe\u{301}.txt",
                5,
            ),
            candidate(
                ImportSourceKind::Group,
                "Team",
                -100,
                11,
                101,
                "report.txt",
                10,
            ),
            candidate(
                ImportSourceKind::Channel,
                "Team",
                -200,
                12,
                102,
                "report.txt",
                12,
            ),
            candidate(
                ImportSourceKind::Group,
                "Team",
                -100,
                13,
                103,
                "a:b?.txt",
                7,
            ),
            candidate(
                ImportSourceKind::Group,
                "Blocked",
                -100,
                14,
                104,
                "inside.txt",
                4,
            ),
        ],
    )?;
    assert_eq!(summary.inserted, 5);
    assert_eq!(summary.updated, 0);
    let imported = engine.imported_files()?;
    assert_eq!(imported.len(), 5);
    let paths: Vec<_> = imported
        .iter()
        .map(|entry| entry.mapped_path.as_str())
        .collect();
    assert!(paths.contains(&"/Imported/Saved Messages/café.txt"));
    assert!(paths.contains(&"/Imported/Team/report (2).txt"));
    assert!(paths.contains(&"/Imported/Team/report (3).txt"));
    assert!(paths.contains(&"/Imported/Team/a_b_.txt"));
    assert!(paths.contains(&"/Imported/Blocked (2)/inside.txt"));
    let cafe = imported
        .iter()
        .find(|entry| entry.original_name == "cafe\u{301}.txt")
        .ok_or("missing cafe import")?;
    assert_eq!(cafe.source_kind, ImportSourceKind::Saved);
    assert_eq!(cafe.chat_id, 42);
    assert_eq!(cafe.message_id, 10);
    assert_eq!(cafe.file_id, 100);
    assert_eq!(cafe.size, 5);
    assert_eq!(cafe.status, ImportStatus::Available);
    assert_eq!(cafe.source_date, Some(1_760_000_000));

    // Imported paths reserve their namespace from local writes and restores.
    assert!(matches!(
        engine.create_staged_file("/Imported/Saved Messages/café.txt"),
        Err(Error::Conflict(_))
    ));
    engine.create_directory("/Imported")?;
    assert!(matches!(
        engine.create_directory("/Imported/Saved Messages/café.txt"),
        Err(Error::Conflict(_))
    ));
    // Destination root itself cannot be an existing file.
    assert!(matches!(
        engine.import_candidates(
            "/Imported/Blocked",
            &[candidate(
                ImportSourceKind::Saved,
                "Saved Messages",
                42,
                20,
                200,
                "x.txt",
                1
            )]
        ),
        Err(Error::Conflict(_))
    ));
    Ok(())
}

#[test]
fn reimport_updates_in_place_and_status_checks_mark_missing_or_inaccessible()
-> Result<(), Box<dyn StdError>> {
    let directory = tempfile::tempdir()?;
    let root = directory.path().join("repository");
    let mut engine = Engine::open(&root)?;
    let first = engine.import_candidates(
        "/Imported",
        &[candidate(
            ImportSourceKind::Channel,
            "News",
            -200,
            5,
            50,
            "photo.jpg",
            1234,
        )],
    )?;
    assert_eq!(first.inserted, 1);
    let original = engine.imported_files()?.remove(0);
    assert_eq!(original.mapped_path, "/Imported/News/photo.jpg");

    let mut refreshed = candidate(
        ImportSourceKind::Channel,
        "News",
        -200,
        5,
        51,
        "photo.jpg",
        2048,
    );
    refreshed.status = ImportStatus::Missing;
    refreshed.last_error = Some("message deleted".into());
    let second = engine.import_candidates("/Imported", &[refreshed])?;
    assert_eq!(second.inserted, 0);
    assert_eq!(second.updated, 1);
    let after = engine.imported_files()?.remove(0);
    assert_eq!(after.id, original.id);
    assert_eq!(after.mapped_path, original.mapped_path);
    assert_eq!(after.imported_at, original.imported_at);
    assert_eq!(after.file_id, 51);
    assert_eq!(after.size, 2048);
    assert_eq!(after.status, ImportStatus::Missing);
    assert_eq!(after.last_error.as_deref(), Some("message deleted"));

    let changed = engine.update_import_statuses(&[
        ImportStatusUpdate {
            chat_id: -200,
            message_id: 5,
            status: ImportStatus::Available,
            error: None,
            file_id: Some(52),
            size: Some(2048),
        },
        ImportStatusUpdate {
            chat_id: -200,
            message_id: 999,
            status: ImportStatus::Inaccessible,
            error: Some("chat access lost".into()),
            file_id: None,
            size: None,
        },
    ])?;
    assert_eq!(changed, 1);
    let available = engine.imported_files()?.remove(0);
    assert_eq!(available.status, ImportStatus::Available);
    assert_eq!(available.file_id, 52);
    assert!(available.last_error.is_none());

    let changed = engine.update_import_statuses(&[ImportStatusUpdate {
        chat_id: -200,
        message_id: 5,
        status: ImportStatus::Inaccessible,
        error: Some("chat access lost".into()),
        file_id: None,
        size: None,
    }])?;
    assert_eq!(changed, 1);
    let inaccessible = engine.imported_files()?.remove(0);
    assert_eq!(inaccessible.status, ImportStatus::Inaccessible);
    assert_eq!(inaccessible.last_error.as_deref(), Some("chat access lost"));

    let invalid = engine.import_candidates(
        "/Imported",
        &[candidate(
            ImportSourceKind::Saved,
            "Saved Messages",
            0,
            1,
            1,
            "bad.txt",
            1,
        )],
    );
    assert!(matches!(invalid, Err(Error::Invalid(_))));
    Ok(())
}

#[test]
fn verified_download_digest_is_recorded_and_schema_six_migrates_columns()
-> Result<(), Box<dyn StdError>> {
    let directory = tempfile::tempdir()?;
    let root = directory.path().join("repository");
    let mut engine = Engine::open(&root)?;
    engine.import_candidates(
        "/Imported",
        &[candidate(
            ImportSourceKind::Saved,
            "Saved Messages",
            42,
            10,
            100,
            "file.txt",
            3,
        )],
    )?;
    let imported = engine.imported_file(1)?;
    assert_eq!(imported.content_sha256, None);
    assert_eq!(imported.downloaded_at, None);
    let digest = "ab".repeat(32);
    let downloaded = engine.record_import_download(1, &digest, 3)?;
    assert_eq!(downloaded.content_sha256.as_deref(), Some(digest.as_str()));
    assert!(downloaded.downloaded_at.is_some());
    assert_eq!(downloaded.status, ImportStatus::Available);
    assert!(matches!(
        engine.record_import_download(1, "not-a-digest", 3),
        Err(Error::Invalid(_))
    ));
    assert!(matches!(
        engine.record_import_download(99, &digest, 3),
        Err(Error::NotFound(_))
    ));
    drop(engine);

    // Simulate a schema v6 repository whose imported_files table lacks the
    // download columns, then reopen to migrate it in place.
    let connection = rusqlite::Connection::open(root.join("metadata.db"))?;
    connection.execute_batch(
        "DROP TABLE imported_files;
         CREATE TABLE imported_files (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            source_kind TEXT NOT NULL CHECK(source_kind IN ('saved','group','channel')),
            source_title TEXT NOT NULL,
            chat_id INTEGER NOT NULL,
            message_id INTEGER NOT NULL,
            file_id INTEGER NOT NULL,
            original_name TEXT NOT NULL,
            mapped_path TEXT NOT NULL,
            path_key TEXT NOT NULL UNIQUE,
            size INTEGER NOT NULL CHECK(size >= 0),
            source_date INTEGER,
            status TEXT NOT NULL CHECK(status IN ('available','missing','inaccessible')),
            last_error TEXT,
            imported_at INTEGER NOT NULL,
            checked_at INTEGER NOT NULL,
            UNIQUE(chat_id,message_id)
         );
         INSERT INTO imported_files(source_kind,source_title,chat_id,message_id,file_id,original_name,mapped_path,path_key,size,status,imported_at,checked_at)
         VALUES('saved','Saved Messages',42,11,101,'legacy.txt','/Imported/Saved Messages/legacy.txt','/imported/saved messages/legacy.txt',6,'available',1,1);
         PRAGMA user_version=6;",
    )?;
    drop(connection);
    let mut engine = Engine::open(&root)?;
    let legacy = engine.imported_file(1)?;
    assert_eq!(legacy.original_name, "legacy.txt");
    assert_eq!(legacy.content_sha256, None);
    let downloaded = engine.record_import_download(1, &digest, 6)?;
    assert_eq!(downloaded.content_sha256.as_deref(), Some(digest.as_str()));
    // Relinking to a new source message keeps the mapped path, clears the old
    // download digest and marks the reference available again.
    let relinked = engine.relink_import(1, -200, 77, 900)?;
    assert_eq!(relinked.chat_id, -200);
    assert_eq!(relinked.message_id, 77);
    assert_eq!(relinked.file_id, 900);
    assert_eq!(relinked.status, ImportStatus::Available);
    assert!(relinked.content_sha256.is_none());
    assert!(relinked.downloaded_at.is_none());
    assert_eq!(relinked.mapped_path, legacy.mapped_path);
    // Relinking the same source only refreshes status and keeps the digest.
    engine.record_import_download(1, &digest, 6)?;
    let same = engine.relink_import(1, -200, 77, 900)?;
    assert_eq!(same.content_sha256.as_deref(), Some(digest.as_str()));
    // Another reference cannot share the same source message.
    engine.import_candidates(
        "/Imported",
        &[candidate(
            ImportSourceKind::Group,
            "Team",
            -300,
            5,
            10,
            "other.txt",
            1,
        )],
    )?;
    let other = engine
        .imported_files()?
        .into_iter()
        .find(|entry| entry.original_name == "other.txt")
        .ok_or("missing other import")?;
    assert!(matches!(
        engine.relink_import(other.id, -200, 77, 900),
        Err(Error::Conflict(_))
    ));
    Ok(())
}
