use std::{collections::BTreeMap, error::Error, fs, path::PathBuf, time::Instant};

use rusqlite::{Connection, params};
use tele_drive_core::{CatalogueItemKind, Engine, StagedFile, StagingState, Task, TaskState};
use tempfile::TempDir;

fn repository() -> Result<(TempDir, PathBuf), Box<dyn Error>> {
    let directory = tempfile::tempdir()?;
    let root = directory.path().join("repo");
    Ok((directory, root))
}

fn write_source(directory: &TempDir, name: &str, bytes: &[u8]) -> Result<PathBuf, Box<dyn Error>> {
    let path = directory.path().join(name);
    fs::write(&path, bytes)?;
    Ok(path)
}

fn publish(
    engine: &mut Engine,
    directory: &TempDir,
    name: &str,
    path: &str,
    bytes: &[u8],
    chunk_size: u32,
) -> Result<Task, Box<dyn Error>> {
    let source = write_source(directory, name, bytes)?;
    let task = engine.enqueue(&source, path, chunk_size)?;
    let report = engine.run(task.id, None)?;
    Ok(report.task)
}

#[test]
fn tasks_matches_individual_task_lookup_across_states() -> Result<(), Box<dyn Error>> {
    let (directory, root) = repository()?;
    let mut engine = Engine::open(&root)?;

    let queued_source = write_source(&directory, "files.bin", b"0123456789abcdef")?;
    let queued = engine.enqueue(&queued_source, "/Queue/one.bin", 4)?;
    let completed = publish(
        &mut engine,
        &directory,
        "completed.bin",
        "/Done/two.bin",
        b"0123456789",
        4,
    )?;

    let cancel_source = write_source(&directory, "cancel.bin", b"cancel me")?;
    let cancelled = engine.enqueue(&cancel_source, "/Cancel/three.bin", 4)?;
    let cancelled = engine.cancel(cancelled.id)?;

    let paused_source = write_source(&directory, "paused.bin", b"0123456789abcdef")?;
    let paused = engine.enqueue(&paused_source, "/Pause/four.bin", 4)?;
    let paused_report = engine.run(paused.id, Some(1))?;
    let paused = paused_report.task;

    let failed_source = write_source(&directory, "failed.bin", b"original bytes")?;
    let failed = engine.enqueue(&failed_source, "/Fail/five.bin", 4)?;
    fs::write(&failed_source, b"changed bytes!")?;
    assert!(engine.run(failed.id, None).is_err());
    let failed = engine.task(failed.id)?;

    // Simulate an interrupted process that left a task in `uploading`.
    let upload_source = write_source(&directory, "uploading.bin", b"upload bytes")?;
    let uploading = engine.enqueue(&upload_source, "/Resume/six.bin", 4)?;
    drop(engine);
    {
        let connection = Connection::open(root.join("metadata.db"))?;
        connection.execute(
            "UPDATE tasks SET state='uploading',last_error='interrupted' WHERE id=?1",
            [uploading.id],
        )?;
    }
    let engine = Engine::open(&root)?;

    assert_eq!(queued.state, TaskState::Queued);
    assert_eq!(completed.state, TaskState::Completed);
    assert_eq!(completed.completed_chunks, 3);
    assert_eq!(cancelled.state, TaskState::Cancelled);
    assert_eq!(paused.state, TaskState::Paused);
    assert_eq!(paused.completed_chunks, 1);
    assert_eq!(failed.state, TaskState::Failed);
    assert!(failed.last_error.is_some());

    let listed = engine.tasks()?;
    assert_eq!(listed.len(), 6);
    let ids: Vec<i64> = listed.iter().map(|task| task.id).collect();
    let mut sorted_ids = ids.clone();
    sorted_ids.sort_unstable();
    assert_eq!(ids, sorted_ids);

    for listed_task in &listed {
        let single = engine.task(listed_task.id)?;
        assert_eq!(
            serde_json::to_value(&single)?,
            serde_json::to_value(listed_task)?
        );
    }
    let uploading_row = engine.task(uploading.id)?;
    assert_eq!(uploading_row.state, TaskState::Uploading);
    assert_eq!(uploading_row.last_error.as_deref(), Some("interrupted"));
    assert_eq!(
        listed
            .iter()
            .find(|task| task.id == uploading.id)
            .map(|task| task.state),
        Some(TaskState::Uploading)
    );
    Ok(())
}

#[test]
fn listing_many_tasks_is_single_query_and_fast() -> Result<(), Box<dyn Error>> {
    let (_directory, root) = repository()?;
    {
        let engine = Engine::open(&root)?;
        drop(engine);
    }
    const COUNT: i64 = 20_000;
    let mut connection = Connection::open(root.join("metadata.db"))?;
    connection.pragma_update(None, "synchronous", "OFF")?;
    let transaction = connection.transaction()?;
    {
        let mut task_statement = transaction.prepare(
            "INSERT INTO tasks(id,path,path_key,source,size,sha256,chunk_size,state,last_error) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)",
        )?;
        let mut chunk_statement = transaction
            .prepare("INSERT INTO chunks(task_id,ordinal,size,sha256) VALUES(?1,?2,?3,?4)")?;
        for id in 1..=COUNT {
            let path = format!("/Perf/file-{id:05}.bin");
            let sha = format!("{id:064x}");
            let state = match id % 5 {
                0 => "completed",
                1 => "queued",
                2 => "paused",
                3 => "failed",
                _ => "cancelled",
            };
            let last_error = (state == "failed").then_some("simulated failure");
            task_statement.execute(params![
                id,
                path,
                path.to_lowercase(),
                format!("C:/fixture/{id}.bin"),
                1024_i64,
                sha,
                256_i64,
                state,
                last_error,
            ])?;
            let chunks = id % 3;
            for ordinal in 0..chunks {
                chunk_statement.execute(params![
                    id,
                    ordinal,
                    (ordinal + 1) * 4,
                    format!("{id:064x}"),
                ])?;
            }
        }
    }
    transaction.commit()?;
    drop(connection);

    let engine = Engine::open(&root)?;
    let watch = Instant::now();
    let listed = engine.tasks()?;
    let elapsed_ms = watch.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(listed.len(), COUNT as usize);
    assert_eq!(listed[0].id, 1);
    assert_eq!(listed[0].completed_chunks, 1);
    assert_eq!(listed[1].completed_chunks, 2);
    assert_eq!(listed[2].completed_chunks, 0);
    for index in [0_usize, 1, 2, 4, 999, 5000, 19_999] {
        let listed_task = &listed[index];
        let single = engine.task(listed_task.id)?;
        assert_eq!(
            serde_json::to_value(&single)?,
            serde_json::to_value(listed_task)?
        );
    }
    assert!(
        elapsed_ms < 1500.0,
        "listing {COUNT} tasks took {elapsed_ms:.1} ms"
    );
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ReferenceItem {
    name: String,
    path: String,
    folder: bool,
    size: Option<u64>,
    staging_state: Option<StagingState>,
}

#[derive(Clone)]
struct ReferenceRow {
    name: String,
    path: String,
    folder: bool,
    size: Option<u64>,
    staging_state: Option<StagingState>,
}

fn basename(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// Mirrors `loadLocalCatalogue` + `childrenOf` in src/main.ts with the
/// deterministic folder-first ordering implemented by the backend.
fn reference_rows(engine: &Engine) -> Result<BTreeMap<String, ReferenceRow>, Box<dyn Error>> {
    let mut rows = BTreeMap::new();
    for directory in engine.directories()? {
        rows.insert(
            directory.path.to_lowercase(),
            ReferenceRow {
                name: basename(&directory.path).to_string(),
                path: directory.path,
                folder: true,
                size: None,
                staging_state: None,
            },
        );
    }
    for file in engine.files()? {
        rows.insert(
            file.path.to_lowercase(),
            ReferenceRow {
                name: basename(&file.path).to_string(),
                path: file.path,
                folder: false,
                size: Some(file.size),
                staging_state: None,
            },
        );
    }
    for staged in engine.workspace()? {
        rows.insert(
            staged.path.to_lowercase(),
            ReferenceRow {
                name: basename(&staged.path).to_string(),
                path: staged.path,
                folder: false,
                size: Some(staged.size),
                staging_state: Some(staged.state),
            },
        );
    }
    Ok(rows)
}

fn reference_children(
    rows: &BTreeMap<String, ReferenceRow>,
    directory: &str,
) -> Vec<ReferenceItem> {
    let prefix = if directory == "/" {
        "/".to_string()
    } else {
        format!("{directory}/")
    };
    let mut children: BTreeMap<String, ReferenceItem> = BTreeMap::new();
    for row in rows.values() {
        let Some(rest) = row.path.strip_prefix(&prefix) else {
            continue;
        };
        if rest.is_empty() {
            continue;
        }
        let mut components = rest.split('/');
        let first = components.next().unwrap_or_default();
        if components.next().is_some() {
            let child_path = format!("{prefix}{first}");
            children.entry(child_path.clone()).or_insert(ReferenceItem {
                name: first.to_string(),
                path: child_path,
                folder: true,
                size: None,
                staging_state: None,
            });
        } else {
            children.insert(
                row.path.clone(),
                ReferenceItem {
                    name: row.name.clone(),
                    path: row.path.clone(),
                    folder: row.folder,
                    size: row.size,
                    staging_state: row.staging_state,
                },
            );
        }
    }
    let mut items: Vec<ReferenceItem> = children.into_values().collect();
    items.sort_by(|left, right| {
        right
            .folder
            .cmp(&left.folder)
            .then_with(|| left.name.to_lowercase().cmp(&right.name.to_lowercase()))
            .then_with(|| left.name.cmp(&right.name))
            .then_with(|| left.path.cmp(&right.path))
    });
    items
}

fn assert_pages_match_reference(
    engine: &Engine,
    rows: &BTreeMap<String, ReferenceRow>,
    directory: &str,
) -> Result<(), Box<dyn Error>> {
    let expected = reference_children(rows, directory);
    let mut collected = Vec::new();
    let mut offset = 0_usize;
    loop {
        let page = engine.directory_children_page(directory, offset, 3)?;
        assert_eq!(
            page.total as usize,
            expected.len(),
            "total mismatch for {directory}"
        );
        for item in &page.items {
            collected.push(ReferenceItem {
                name: item.name.clone(),
                path: item.path.clone(),
                folder: matches!(item.kind, CatalogueItemKind::Folder),
                size: item.size,
                staging_state: item.staging_state,
            });
        }
        if offset + page.items.len() >= expected.len() {
            break;
        }
        offset += 3;
    }
    assert_eq!(collected, expected, "items mismatch for {directory}");
    let beyond = engine.directory_children_page(directory, expected.len() + 2, 3)?;
    assert!(beyond.items.is_empty());
    assert_eq!(beyond.total as usize, expected.len());
    Ok(())
}

fn assert_search_matches_reference(
    engine: &Engine,
    rows: &BTreeMap<String, ReferenceRow>,
    query: &str,
    limit: usize,
) -> Result<(), Box<dyn Error>> {
    let query_lower = query.trim().to_lowercase();
    let mut expected: Vec<ReferenceItem> = rows
        .values()
        .filter(|row| !row.folder)
        .filter(|row| basename(&row.path.to_lowercase()).contains(&query_lower))
        .map(|row| ReferenceItem {
            name: row.name.clone(),
            path: row.path.clone(),
            folder: false,
            size: row.size,
            staging_state: row.staging_state,
        })
        .collect();
    expected.sort_by_key(|left| left.path.to_lowercase());
    let total = expected.len();
    expected.truncate(limit);
    let result = engine.search_files(query, limit)?;
    assert_eq!(result.total as usize, total, "search total for {query:?}");
    let actual: Vec<ReferenceItem> = result
        .items
        .iter()
        .map(|item| ReferenceItem {
            name: item.name.clone(),
            path: item.path.clone(),
            folder: matches!(item.kind, CatalogueItemKind::Folder),
            size: item.size,
            staging_state: item.staging_state,
        })
        .collect();
    assert_eq!(actual, expected, "search items for {query:?}");
    Ok(())
}

#[test]
fn paginated_directory_listing_matches_frontend_merge_semantics() -> Result<(), Box<dyn Error>> {
    let (directory, root) = repository()?;
    let mut engine = Engine::open(&root)?;
    engine.create_directory("/Docs/Empty/Nested")?;
    engine.create_directory("/Projects/2026/Q1")?;
    publish(&mut engine, &directory, "a.txt", "/Docs/A.txt", b"alpha", 4)?;
    publish(
        &mut engine,
        &directory,
        "b.mp4",
        "/Docs/B.MP4",
        b"video bytes",
        4,
    )?;
    publish(
        &mut engine,
        &directory,
        "c.bin",
        "/Docs/sub/C.bin",
        b"charlie",
        4,
    )?;
    publish(
        &mut engine,
        &directory,
        "d.bin",
        "/Docs/sub/deep/D.bin",
        b"delta bytes",
        4,
    )?;
    publish(
        &mut engine,
        &directory,
        "project.txt",
        "/Projects/2026/Q1/plan.txt",
        b"plan",
        4,
    )?;
    // Staging overlays an existing completed file (same path key) and adds a
    // brand new staged file.
    let staged = engine.write_staged("/Docs/A.txt", 0, b"updated staging")?;
    assert_eq!(staged.state, StagingState::Dirty);
    engine.create_staged_file("/Docs/new.txt")?;
    engine.write_staged("/Docs/new.txt", 0, b"new staged")?;
    let pending = engine.flush_staged("/Docs/new.txt")?;
    assert_eq!(pending.state, StagingState::Pending);

    let rows = reference_rows(&engine)?;
    let mut directories: Vec<String> = vec!["/".to_string()];
    directories.extend(engine.directories()?.into_iter().map(|entry| entry.path));
    for directory in &directories {
        assert_pages_match_reference(&engine, &rows, directory)?;
    }

    // Overlay must hide the published row's size and expose the staging state.
    let docs = engine.directory_children_page("/Docs", 0, 100)?;
    let staged_row = docs
        .items
        .iter()
        .find(|item| item.path == "/Docs/A.txt")
        .ok_or("staged overlay row missing")?;
    assert_eq!(staged_row.kind, CatalogueItemKind::File);
    assert_eq!(staged_row.staging_state, Some(StagingState::Dirty));
    assert_eq!(staged_row.size, Some(b"updated staging".len() as u64));
    let pending_row = docs
        .items
        .iter()
        .find(|item| item.path == "/Docs/new.txt")
        .ok_or("pending staging row missing")?;
    assert_eq!(pending_row.staging_state, Some(StagingState::Pending));

    let empty = engine.directory_children_page("/Docs/Empty", 0, 100)?;
    assert_eq!(empty.total, 1);
    assert_eq!(empty.items[0].path, "/Docs/Empty/Nested");

    // Case-insensitive directory lookup resolves to the stored canonical path.
    let case_page = engine.directory_children_page("/docs", 0, 100)?;
    assert_eq!(case_page.path, "/Docs");
    assert_eq!(case_page.total, docs.total);

    // Out-of-range offset still reports the true total.
    let beyond = engine.directory_children_page("/Docs", 500, 100)?;
    assert!(beyond.items.is_empty());
    assert_eq!(beyond.total, docs.total);

    // Zero limit returns totals without items.
    let zero = engine.directory_children_page("/Docs", 0, 0)?;
    assert!(zero.items.is_empty());
    assert_eq!(zero.total, docs.total);

    for query in [
        "a.txt", "A.TXT", ".mp4", "in", "sub", "docs", "%", "_", "staged", "missing",
    ] {
        assert_search_matches_reference(&engine, &rows, query, 50)?;
    }
    let all_limited = engine.search_files(".", 2)?;
    assert!(all_limited.items.len() <= 2);
    assert!(all_limited.total >= all_limited.items.len() as u64);
    let blank = engine.search_files("   ", 50)?;
    assert_eq!(blank.total, 0);
    assert!(blank.items.is_empty());
    Ok(())
}

#[test]
fn like_wildcards_in_directory_names_and_queries_are_literal() -> Result<(), Box<dyn Error>> {
    let (directory, root) = repository()?;
    let mut engine = Engine::open(&root)?;
    engine.create_directory("/a_b")?;
    engine.create_directory("/axb")?;
    engine.create_directory("/pct%dir")?;
    engine.create_directory("/pctXdir")?;
    publish(
        &mut engine,
        &directory,
        "under.txt",
        "/a_b/under.txt",
        b"one",
        4,
    )?;
    publish(
        &mut engine,
        &directory,
        "other.txt",
        "/axb/other.txt",
        b"two",
        4,
    )?;
    publish(
        &mut engine,
        &directory,
        "literal.txt",
        "/a_b/literal_name.txt",
        b"five",
        4,
    )?;
    publish(
        &mut engine,
        &directory,
        "pct.txt",
        "/pct%dir/100%.txt",
        b"three",
        4,
    )?;
    publish(
        &mut engine,
        &directory,
        "pct2.txt",
        "/pctXdir/100X.txt",
        b"four",
        4,
    )?;

    let underscore = engine.directory_children_page("/a_b", 0, 100)?;
    assert_eq!(underscore.total, 2);
    let underscore_paths: Vec<&str> = underscore
        .items
        .iter()
        .map(|item| item.path.as_str())
        .collect();
    assert_eq!(
        underscore_paths,
        vec!["/a_b/literal_name.txt", "/a_b/under.txt"]
    );
    assert!(!underscore_paths.contains(&"/axb/other.txt"));

    let percent = engine.directory_children_page("/pct%dir", 0, 100)?;
    assert_eq!(percent.total, 1);
    assert_eq!(percent.items[0].path, "/pct%dir/100%.txt");

    // A literal `%` query must not behave like a SQL wildcard matching every file.
    let literal_percent = engine.search_files("%", 50)?;
    assert_eq!(literal_percent.total, 1);
    assert_eq!(literal_percent.items[0].path, "/pct%dir/100%.txt");

    let literal_underscore = engine.search_files("_", 50)?;
    assert_eq!(literal_underscore.total, 1);
    assert_eq!(literal_underscore.items[0].path, "/a_b/literal_name.txt");

    // A backslash in the query is escaped rather than treated as an escape prefix.
    let backslash = engine.search_files("\\", 50)?;
    assert_eq!(backslash.total, 0);
    Ok(())
}

#[test]
fn missing_directory_rows_are_synthesized_as_intermediate_folders() -> Result<(), Box<dyn Error>> {
    let (directory, root) = repository()?;
    let mut engine = Engine::open(&root)?;
    publish(
        &mut engine,
        &directory,
        "one.txt",
        "/Implicit/A/B/one.txt",
        b"one",
        4,
    )?;
    publish(
        &mut engine,
        &directory,
        "two.txt",
        "/Implicit/A/B/two.txt",
        b"two",
        4,
    )?;
    publish(
        &mut engine,
        &directory,
        "three.txt",
        "/Implicit/A/C/three.txt",
        b"three",
        4,
    )?;
    engine.create_staged_file("/Implicit/A/D/four.txt")?;
    engine.write_staged("/Implicit/A/D/four.txt", 0, b"four")?;
    drop(engine);

    // Simulate a legacy or damaged database where ancestor directory rows are absent.
    {
        let connection = Connection::open(root.join("metadata.db"))?;
        connection.execute(
            "DELETE FROM directories WHERE path_key LIKE '/implicit%'",
            [],
        )?;
    }
    let engine = Engine::open(&root)?;
    assert!(engine.directories()?.is_empty());

    let implicit_root = engine.directory_children_page("/Implicit", 0, 100)?;
    assert_eq!(implicit_root.total, 1);
    assert_eq!(implicit_root.items[0].path, "/Implicit/A");
    assert_eq!(implicit_root.items[0].name, "A");
    assert_eq!(implicit_root.items[0].kind, CatalogueItemKind::Folder);

    let folder_a = engine.directory_children_page("/Implicit/A", 0, 100)?;
    let folders: Vec<&str> = folder_a
        .items
        .iter()
        .map(|item| item.path.as_str())
        .collect();
    assert_eq!(
        folders,
        vec!["/Implicit/A/B", "/Implicit/A/C", "/Implicit/A/D"]
    );

    let folder_b = engine.directory_children_page("/Implicit/A/B", 0, 100)?;
    let names: Vec<&str> = folder_b
        .items
        .iter()
        .map(|item| item.name.as_str())
        .collect();
    assert_eq!(names, vec!["one.txt", "two.txt"]);

    let folder_d = engine.directory_children_page("/Implicit/A/D", 0, 100)?;
    assert_eq!(folder_d.total, 1);
    assert_eq!(folder_d.items[0].staging_state, Some(StagingState::Dirty));
    Ok(())
}

#[test]
fn catalogue_overview_matches_individual_listing_queries() -> Result<(), Box<dyn Error>> {
    let (directory, root) = repository()?;
    let mut engine = Engine::open(&root)?;
    publish(&mut engine, &directory, "a.bin", "/Docs/a.bin", b"a", 4)?;
    publish(&mut engine, &directory, "b.bin", "/Docs/b.bin", b"bb", 4)?;
    engine.enqueue(&directory.path().join("a.bin"), "/Queue/c.bin", 4)?;
    engine.create_staged_file("/Staging/d.bin")?;
    let overview = engine.catalogue_overview(6)?;
    let staged: Vec<StagedFile> = engine.workspace()?;
    assert_eq!(overview.directories, engine.directories()?.len() as u64);
    assert_eq!(overview.files, engine.files()?.len() as u64);
    assert_eq!(overview.staging, staged.len() as u64);
    assert_eq!(overview.tasks, engine.tasks()?.len() as u64);
    assert_eq!(
        overview.completed_tasks,
        engine
            .tasks()?
            .iter()
            .filter(|task| task.state == TaskState::Completed)
            .count() as u64
    );
    assert_eq!(overview.task_items.len(), 3);
    let first_two = engine.catalogue_overview(2)?;
    assert_eq!(first_two.task_items.len(), 2);
    assert_eq!(first_two.tasks, overview.tasks);
    Ok(())
}

#[test]
fn legacy_version_one_database_opens_and_serves_paginated_catalogue() -> Result<(), Box<dyn Error>>
{
    let (_directory, root) = repository()?;
    fs::create_dir_all(&root)?;
    {
        let connection = Connection::open(root.join("metadata.db"))?;
        connection.execute_batch(include_str!("../src/schema.sql"))?;
        let sha = "a".repeat(64);
        connection.execute(
            "INSERT INTO tasks(id,path,path_key,source,size,sha256,chunk_size,state) VALUES(1,'/Legacy/Deep/file.bin','/legacy/deep/file.bin','C:/legacy.bin',5,?1,4,'completed')",
            params![sha],
        )?;
        connection.execute(
            "INSERT INTO chunks(task_id,ordinal,size,sha256) VALUES(1,0,5,?1)",
            params![sha],
        )?;
        connection.execute(
            "INSERT INTO files(id,path,path_key,size,sha256) VALUES(1,'/Legacy/Deep/file.bin','/legacy/deep/file.bin',5,?1)",
            params![sha],
        )?;
        connection.execute(
            "INSERT INTO tasks(id,path,path_key,source,size,sha256,chunk_size,state) VALUES(2,'/Legacy/Pending/new.bin','/legacy/pending/new.bin','C:/pending.bin',3,?1,4,'queued')",
            params![sha],
        )?;
    }

    // First open upgrades the version-1 schema and backfills directories.
    let engine = Engine::open(&root)?;
    let root_page = engine.directory_children_page("/Legacy", 0, 100)?;
    assert_eq!(root_page.total, 2);
    let names: Vec<&str> = root_page
        .items
        .iter()
        .map(|item| item.name.as_str())
        .collect();
    assert_eq!(names, vec!["Deep", "Pending"]);
    let deep_page = engine.directory_children_page("/Legacy/Deep", 0, 100)?;
    assert_eq!(deep_page.total, 1);
    assert_eq!(deep_page.items[0].path, "/Legacy/Deep/file.bin");
    assert_eq!(deep_page.items[0].size, Some(5));
    let found = engine.search_files("FILE.BIN", 50)?;
    assert_eq!(found.total, 1);
    assert_eq!(found.items[0].path, "/Legacy/Deep/file.bin");
    let tasks = engine.tasks()?;
    assert_eq!(tasks.len(), 2);
    assert_eq!(tasks[0].completed_chunks, 1);
    assert_eq!(
        serde_json::to_value(engine.task(1)?)?,
        serde_json::to_value(&tasks[0])?
    );
    drop(engine);

    // Reopening an already migrated repository is idempotent.
    let reopened = Engine::open(&root)?;
    assert_eq!(
        reopened.directory_children_page("/Legacy", 0, 100)?.total,
        2
    );
    assert_eq!(reopened.search_files("file.bin", 50)?.total, 1);
    Ok(())
}

#[test]
fn global_search_scopes_deduplicate_latest_remote_and_paginate() -> Result<(), Box<dyn Error>> {
    use tele_drive_core::{GlobalSearchScope, ImportCandidate, SearchItemSource};

    let (directory, root) = repository()?;
    let mut engine = Engine::open(&root)?;
    publish(
        &mut engine,
        &directory,
        "report-local.txt",
        "/Docs/report-local.txt",
        b"local report bytes",
        64,
    )?;
    engine.create_staged_file("/Docs/report-draft.txt")?;

    let remote_version = |path: &str, version: u64, tag: u64| tele_drive_core::RemoteVersion {
        path: path.into(),
        version,
        chat_id: -100,
        message_id: 1000 + tag as i64,
        sha256: format!("{tag:064x}"),
        content_sha256: format!("{tag:064x}"),
        multipart: false,
        encrypted: false,
    };
    engine.import_remote_index(
        &[],
        &[
            remote_version("/Docs/report-local.txt", 1, 1),
            remote_version("/Docs/report-local.txt", 2, 2),
            remote_version("/Remote/report-remote.bin", 1, 3),
        ],
    )?;
    engine.import_candidates(
        "/Imported",
        &[ImportCandidate {
            source_kind: tele_drive_core::ImportSourceKind::Saved,
            source_title: "收藏夹".into(),
            chat_id: 100,
            message_id: 77,
            file_id: 9001,
            original_name: "report-notes.pdf".into(),
            size: 4096,
            source_date: Some(1_700_000_000),
            status: tele_drive_core::ImportStatus::Available,
            last_error: None,
        }],
    )?;

    let all = engine.global_search("report", GlobalSearchScope::All, 0, 50)?;
    assert_eq!(all.local_total, 2);
    assert_eq!(all.remote_total, 2);
    assert_eq!(all.imported_total, 1);
    assert_eq!(all.total, 5);
    assert_eq!(all.items.len(), 5);
    let remote_report: Vec<_> = all
        .items
        .iter()
        .filter(|item| {
            item.source == SearchItemSource::Remote && item.path == "/Docs/report-local.txt"
        })
        .collect();
    assert_eq!(remote_report.len(), 1);
    assert_eq!(remote_report[0].version, Some(2));
    let imported = all
        .items
        .iter()
        .find(|item| item.source == SearchItemSource::Imported)
        .ok_or("missing imported match")?;
    assert_eq!(imported.size, Some(4096));
    assert_eq!(imported.source_title.as_deref(), Some("收藏夹"));
    assert_eq!(imported.timestamp, Some(1_700_000_000));

    let local_only = engine.global_search("report", GlobalSearchScope::Local, 0, 50)?;
    assert_eq!(local_only.total, 2);
    assert_eq!(
        local_only.remote_total, 2,
        "other scope counts stay visible"
    );
    assert!(
        local_only
            .items
            .iter()
            .all(|item| item.source == SearchItemSource::Local)
    );

    let page1 = engine.global_search("report", GlobalSearchScope::All, 0, 2)?;
    let page2 = engine.global_search("report", GlobalSearchScope::All, 2, 2)?;
    let page3 = engine.global_search("report", GlobalSearchScope::All, 4, 2)?;
    assert_eq!(page1.items.len(), 2);
    assert_eq!(page2.items.len(), 2);
    assert_eq!(page3.items.len(), 1);
    assert_eq!(page1.total, 5);
    let mut paged_paths: Vec<_> = page1
        .items
        .iter()
        .chain(page2.items.iter())
        .chain(page3.items.iter())
        .map(|item| format!("{:?}:{}", item.source, item.path))
        .collect();
    let mut all_paths: Vec<_> = all
        .items
        .iter()
        .map(|item| format!("{:?}:{}", item.source, item.path))
        .collect();
    paged_paths.sort();
    all_paths.sort();
    assert_eq!(paged_paths, all_paths);

    // Wildcards and directory components never create false positives.
    assert_eq!(
        engine
            .global_search("%", GlobalSearchScope::All, 0, 50)?
            .total,
        0
    );
    assert_eq!(
        engine
            .global_search("Docs", GlobalSearchScope::Local, 0, 50)?
            .total,
        0
    );
    assert_eq!(
        engine
            .global_search("  ", GlobalSearchScope::All, 0, 50)?
            .total,
        0
    );
    assert!(matches!(
        GlobalSearchScope::parse("everything"),
        Err(tele_drive_core::Error::Invalid(_))
    ));
    Ok(())
}

#[test]
fn recent_files_persist_upsert_filter_missing_and_prune() -> Result<(), Box<dyn Error>> {
    let (directory, root) = repository()?;
    let mut engine = Engine::open(&root)?;
    publish(
        &mut engine,
        &directory,
        "recent.txt",
        "/Docs/recent.txt",
        b"recent payload",
        64,
    )?;
    let mut remote = tele_drive_core::RemoteVersion {
        path: "/Remote/movie.mp4".into(),
        version: 1,
        chat_id: -100,
        message_id: 5,
        sha256: "a".repeat(64),
        content_sha256: "a".repeat(64),
        multipart: false,
        encrypted: false,
    };
    engine.import_remote_index(&[], std::slice::from_ref(&remote))?;

    engine.record_recent_file("/Docs/recent.txt", "local", "open")?;
    engine.record_recent_file("/Remote/movie.mp4", "remote", "preview")?;
    engine.record_recent_file("/gone/missing.txt", "local", "download")?;
    let page = engine.recent_files_page(0, 20)?;
    assert_eq!(page.total, 2, "missing files are omitted from recent items");
    assert_eq!(page.items.len(), 2);

    engine.record_recent_file("/docs/RECENT.txt", "local", "download")?;
    let page = engine.recent_files_page(0, 20)?;
    assert_eq!(page.total, 2, "same path upserts instead of duplicating");
    let local = page
        .items
        .iter()
        .find(|item| item.path == "/Docs/recent.txt")
        .ok_or("missing local recent")?;
    assert_eq!(local.last_action.as_deref(), Some("download"));
    assert_eq!(local.size, Some(14));
    assert!(local.last_at.is_some());

    assert!(matches!(
        engine.record_recent_file("/Docs/recent.txt", "imported", "open"),
        Err(tele_drive_core::Error::Invalid(_))
    ));
    assert!(matches!(
        engine.record_recent_file("/Docs/recent.txt", "local", "delete"),
        Err(tele_drive_core::Error::Invalid(_))
    ));

    for index in 0..510_u32 {
        engine.record_recent_file(&format!("/Bulk/file-{index}.bin"), "local", "open")?;
    }
    drop(engine);
    let raw = Connection::open(root.join("metadata.db"))?;
    let stored: i64 = raw.query_row("SELECT count(*) FROM recent_files", [], |row| row.get(0))?;
    assert_eq!(stored, 500, "recent table pruned to bounded size");
    drop(raw);

    // Persisted across repository reopen.
    let mut reopened = Engine::open(&root)?;
    reopened.record_recent_file(remote.path.as_str(), "remote", "open")?;
    let page = reopened.recent_files_page(0, 20)?;
    assert!(
        page.items
            .iter()
            .any(|item| item.path == "/Remote/movie.mp4")
    );
    remote.path = "/Docs/recent.txt".into();
    assert!(reopened.clear_recent_files()? >= 2);
    assert_eq!(reopened.recent_files_page(0, 20)?.total, 0);
    Ok(())
}
