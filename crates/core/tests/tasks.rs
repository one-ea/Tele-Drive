use std::{
    error::Error,
    fs,
    path::PathBuf,
    sync::atomic::{AtomicBool, Ordering},
};

use rusqlite::Connection;
use tele_drive_core::{Engine, Error as CoreError, TaskCounts, TaskState, TaskStatusFilter};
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

struct ExpectedTask {
    id: i64,
    path: String,
    source: String,
    size: u64,
    chunk_size: u32,
    state: TaskState,
    completed_chunks: u64,
    processed_bytes: u64,
    total_chunks: u64,
}

#[test]
fn task_page_paginates_filters_and_reports_progress() -> Result<(), Box<dyn Error>> {
    const TASK_COUNT: usize = 66;
    let (directory, root) = repository()?;
    let mut expected = Vec::with_capacity(TASK_COUNT);
    let mut uploading_ids = Vec::new();
    {
        let mut engine = Engine::open(&root)?;
        for index in 0..TASK_COUNT {
            let size = 2500 + (index % 4) * 300;
            let chunk_size: u32 = if index % 2 == 0 { 1024 } else { 768 };
            let bytes: Vec<u8> = (0..size)
                .map(|offset| ((index * 31 + offset) % 251) as u8)
                .collect();
            let source = write_source(&directory, &format!("source-{index:03}.bin"), &bytes)?;
            let path = format!("/Page/file-{index:03}.bin");
            let task = engine.enqueue(&source, &path, chunk_size)?;
            let source_text = source
                .canonicalize()?
                .to_str()
                .ok_or("source path is not UTF-8")?
                .to_string();
            let total_chunks = (size as u64).div_ceil(u64::from(chunk_size));
            assert!(total_chunks >= 3);
            let (state, completed_chunks, processed_bytes) = match index % 6 {
                0 => {
                    let report = engine.run(task.id, None)?;
                    (report.task.state, total_chunks, size as u64)
                }
                1 => (TaskState::Queued, 0, 0),
                2 => {
                    let report = engine.run(task.id, Some(1))?;
                    assert_eq!(report.task.state, TaskState::Paused);
                    (TaskState::Paused, 1, u64::from(chunk_size))
                }
                3 => {
                    let cancelled = engine.cancel(task.id)?;
                    (cancelled.state, 0, 0)
                }
                4 => {
                    // Same length, different bytes: `run` fails before recording any chunk.
                    fs::write(&source, vec![0_u8; size])?;
                    assert!(engine.run(task.id, None).is_err());
                    let failed = engine.task(task.id)?;
                    assert_eq!(failed.state, TaskState::Failed);
                    (TaskState::Failed, 0, 0)
                }
                _ => {
                    uploading_ids.push(task.id);
                    (TaskState::Uploading, 0, 0)
                }
            };
            expected.push(ExpectedTask {
                id: task.id,
                path,
                source: source_text,
                size: size as u64,
                chunk_size,
                state,
                completed_chunks,
                processed_bytes,
                total_chunks,
            });
        }
    }
    // Simulate interrupted uploads left in `uploading` so the active filter
    // covers both queued and uploading rows.
    {
        let connection = Connection::open(root.join("metadata.db"))?;
        for id in &uploading_ids {
            connection.execute("UPDATE tasks SET state='uploading' WHERE id=?1", [id])?;
        }
    }
    let engine = Engine::open(&root)?;

    let expected_counts = TaskCounts {
        all: 66,
        active: 22,
        paused: 11,
        failed: 11,
        completed: 11,
        cancelled: 11,
    };
    assert_eq!(expected_counts.all, engine.tasks()?.len() as u64);
    assert_eq!(
        engine.task_page(TaskStatusFilter::Paused, 0, 1)?.counts,
        expected_counts
    );
    assert_eq!(
        engine.task_page(TaskStatusFilter::Active, 0, 1)?.total,
        expected_counts.active
    );
    assert_eq!(
        engine.task_page(TaskStatusFilter::Paused, 0, 1)?.total,
        expected_counts.paused
    );
    assert_eq!(
        engine.task_page(TaskStatusFilter::Failed, 0, 1)?.total,
        expected_counts.failed
    );
    assert_eq!(
        engine.task_page(TaskStatusFilter::Completed, 0, 1)?.total,
        expected_counts.completed
    );
    assert_eq!(
        engine.task_page(TaskStatusFilter::Cancelled, 0, 1)?.total,
        expected_counts.cancelled
    );
    assert_eq!(
        engine.task_page(TaskStatusFilter::All, 0, 1)?.total,
        expected_counts.all
    );

    let filter_cases: [(TaskStatusFilter, u64, &[TaskState]); 6] = [
        (
            TaskStatusFilter::All,
            66,
            &[
                TaskState::Queued,
                TaskState::Uploading,
                TaskState::Paused,
                TaskState::Failed,
                TaskState::Completed,
                TaskState::Cancelled,
            ],
        ),
        (
            TaskStatusFilter::Active,
            22,
            &[TaskState::Queued, TaskState::Uploading],
        ),
        (TaskStatusFilter::Paused, 11, &[TaskState::Paused]),
        (TaskStatusFilter::Failed, 11, &[TaskState::Failed]),
        (TaskStatusFilter::Completed, 11, &[TaskState::Completed]),
        (TaskStatusFilter::Cancelled, 11, &[TaskState::Cancelled]),
    ];
    for (filter, expected_total, accepted) in filter_cases {
        let page = engine.task_page(filter, 0, 200)?;
        assert_eq!(page.total, expected_total);
        assert_eq!(page.items.len() as u64, expected_total);
        assert_eq!(page.offset, 0);
        assert_eq!(page.limit, 200);
        assert_eq!(page.counts, expected_counts);
        let mut previous = i64::MAX;
        for item in &page.items {
            assert!(
                item.task.id < previous,
                "tasks must be ordered newest first"
            );
            previous = item.task.id;
            assert!(accepted.contains(&item.task.state));
            let expected_item = expected
                .iter()
                .find(|candidate| candidate.id == item.task.id)
                .ok_or("page returned an unknown task id")?;
            assert_eq!(item.task.path, expected_item.path);
            assert_eq!(item.task.state, expected_item.state);
            assert_eq!(item.task.size, expected_item.size);
            assert_eq!(item.task.chunk_size, expected_item.chunk_size);
            assert_eq!(item.task.completed_chunks, expected_item.completed_chunks);
            assert_eq!(
                item.task.last_error.is_some(),
                expected_item.state == TaskState::Failed
            );
            assert_eq!(item.source, expected_item.source);
            assert_eq!(item.processed_bytes, expected_item.processed_bytes);
            assert_eq!(item.total_chunks, expected_item.total_chunks);
            if item.task.state == TaskState::Paused {
                assert!(item.processed_bytes > 0);
                assert!(item.processed_bytes < item.task.size);
            }
        }
    }

    let mut collected = Vec::new();
    for offset in [0_usize, 25, 50] {
        let page = engine.task_page(TaskStatusFilter::All, offset, 25)?;
        assert_eq!(page.offset, offset as u64);
        assert_eq!(page.limit, 25);
        assert_eq!(page.total, 66);
        assert_eq!(page.counts, expected_counts);
        assert_eq!(page.items.len(), 25.min(TASK_COUNT - offset));
        for item in &page.items {
            collected.push(item.task.id);
        }
    }
    assert_eq!(collected.len(), TASK_COUNT);
    let mut deduped = collected.clone();
    deduped.sort_unstable();
    deduped.dedup();
    assert_eq!(deduped.len(), TASK_COUNT, "pages must not overlap");
    let expected_order: Vec<i64> = expected.iter().rev().map(|item| item.id).collect();
    assert_eq!(collected, expected_order);

    let mut completed_ids = Vec::new();
    for offset in [0_usize, 4, 8] {
        let page = engine.task_page(TaskStatusFilter::Completed, offset, 4)?;
        assert_eq!(page.total, 11);
        assert_eq!(page.items.len(), 4.min(11 - offset));
        completed_ids.extend(page.items.iter().map(|item| item.task.id));
    }
    let expected_completed: Vec<i64> = expected
        .iter()
        .rev()
        .filter(|item| item.state == TaskState::Completed)
        .map(|item| item.id)
        .collect();
    assert_eq!(completed_ids, expected_completed);

    let clamped_low = engine.task_page(TaskStatusFilter::All, 0, 0)?;
    assert_eq!(clamped_low.limit, 1);
    assert_eq!(clamped_low.items.len(), 1);
    assert_eq!(clamped_low.total, 66);
    let clamped_high = engine.task_page(TaskStatusFilter::All, 0, 10_000)?;
    assert_eq!(clamped_high.limit, 200);
    assert_eq!(clamped_high.items.len(), TASK_COUNT);
    let beyond = engine.task_page(TaskStatusFilter::Active, 500, 25)?;
    assert_eq!(beyond.items.len(), 0);
    assert_eq!(beyond.total, expected_counts.active);
    assert_eq!(beyond.offset, 500);

    let page_json = serde_json::to_value(engine.task_page(TaskStatusFilter::Paused, 0, 1)?)?;
    let item = page_json
        .get("items")
        .and_then(|items| items.get(0))
        .ok_or("paused page must contain one item")?;
    for key in [
        "id",
        "path",
        "size",
        "sha256",
        "chunk_size",
        "state",
        "completed_chunks",
        "last_error",
        "source",
        "processed_bytes",
        "total_chunks",
    ] {
        assert!(item.get(key).is_some(), "missing flattened key {key}");
    }
    assert!(item.get("task").is_none());
    assert_eq!(
        item.get("state").and_then(|state| state.as_str()),
        Some("paused")
    );
    assert_eq!(
        page_json.get("counts").and_then(|c| c.get("all")),
        Some(&serde_json::json!(66))
    );
    assert_eq!(
        serde_json::to_value(TaskStatusFilter::Active)?,
        serde_json::json!("active")
    );
    Ok(())
}

#[test]
fn run_controlled_pause_stops_at_chunk_boundary_and_resumes() -> Result<(), Box<dyn Error>> {
    let (directory, root) = repository()?;
    let mut engine = Engine::open(&root)?;
    let bytes: Vec<u8> = (0..2_600_u32).map(|index| (index % 253) as u8).collect();
    let source = write_source(&directory, "pause-source.bin", &bytes)?;
    let task = engine.enqueue(&source, "/Controlled/pause.bin", 1024)?;
    let pause = AtomicBool::new(true);
    let cancel = AtomicBool::new(false);
    let report = engine.run_controlled(task.id, None, &pause, &cancel)?;
    assert_eq!(report.task.state, TaskState::Paused);
    assert_eq!(report.written_chunks, 1);
    assert_eq!(report.task.completed_chunks, 1);
    assert!(report.task.last_error.is_none());
    assert_eq!(engine.task(task.id)?.state, TaskState::Paused);
    assert!(
        !engine
            .files()?
            .iter()
            .any(|file| file.path == "/Controlled/pause.bin")
    );
    let page = engine.task_page(TaskStatusFilter::Paused, 0, 25)?;
    let paused_item = page
        .items
        .iter()
        .find(|item| item.task.id == task.id)
        .ok_or("paused task missing from page")?;
    assert_eq!(paused_item.processed_bytes, 1024);
    assert_eq!(paused_item.total_chunks, 3);
    assert_eq!(paused_item.task.completed_chunks, 1);

    pause.store(false, Ordering::Relaxed);
    let report = engine.run_controlled(task.id, None, &pause, &cancel)?;
    assert_eq!(report.task.state, TaskState::Completed);
    assert_eq!(report.task.completed_chunks, 3);
    assert_eq!(report.reused_chunks, 1);
    assert_eq!(report.written_chunks, 2);
    assert!(
        engine
            .files()?
            .iter()
            .any(|file| file.path == "/Controlled/pause.bin" && file.size == bytes.len() as u64)
    );
    assert_eq!(engine.read_range("/Controlled/pause.bin", 0, 4096)?, bytes);
    let exported = directory.path().join("pause-export.bin");
    engine.export("/Controlled/pause.bin", &exported)?;
    assert_eq!(fs::read(exported)?, bytes);

    // The chunk budget still pauses at a durable boundary alongside the flags.
    let budget_source = write_source(&directory, "budget-source.bin", &bytes)?;
    let budget_task = engine.enqueue(&budget_source, "/Controlled/budget.bin", 1024)?;
    let report = engine.run_controlled(budget_task.id, Some(1), &pause, &cancel)?;
    assert_eq!(report.task.state, TaskState::Paused);
    assert_eq!(report.task.completed_chunks, 1);
    Ok(())
}

#[test]
fn run_controlled_cancel_and_retry_requeues_cancelled_task() -> Result<(), Box<dyn Error>> {
    let (directory, root) = repository()?;
    let mut engine = Engine::open(&root)?;
    let bytes: Vec<u8> = (0..3_000_u32).map(|index| (index % 241) as u8).collect();

    let source = write_source(&directory, "cancel-source.bin", &bytes)?;
    let task = engine.enqueue(&source, "/Controlled/cancel.bin", 1024)?;
    let pause = AtomicBool::new(false);
    let cancel = AtomicBool::new(true);
    let report = engine.run_controlled(task.id, None, &pause, &cancel)?;
    assert_eq!(report.task.state, TaskState::Cancelled);
    assert_eq!(report.task.completed_chunks, 1);
    assert!(report.task.last_error.is_none());
    assert!(
        !engine
            .files()?
            .iter()
            .any(|file| file.path == "/Controlled/cancel.bin")
    );
    assert!(matches!(
        engine.run(task.id, None),
        Err(CoreError::Invalid(_))
    ));
    assert_eq!(engine.task(task.id)?.state, TaskState::Cancelled);

    let retried = engine.retry_task(task.id)?;
    assert_eq!(retried.state, TaskState::Queued);
    assert!(retried.last_error.is_none());
    assert_eq!(retried.completed_chunks, 1);

    let cancel = AtomicBool::new(false);
    let report = engine.run_controlled(task.id, None, &pause, &cancel)?;
    assert_eq!(report.task.state, TaskState::Completed);
    let exported = directory.path().join("cancel-export.bin");
    engine.export("/Controlled/cancel.bin", &exported)?;
    assert_eq!(fs::read(exported)?, bytes);

    // Cancel a task that was paused after recording a chunk.
    let mid_source = write_source(&directory, "mid-cancel-source.bin", &bytes)?;
    let mid_task = engine.enqueue(&mid_source, "/Controlled/mid-cancel.bin", 1024)?;
    let pause = AtomicBool::new(true);
    let cancel = AtomicBool::new(false);
    let paused = engine.run_controlled(mid_task.id, None, &pause, &cancel)?;
    assert_eq!(paused.task.state, TaskState::Paused);
    assert_eq!(paused.task.completed_chunks, 1);
    pause.store(false, Ordering::Relaxed);
    cancel.store(true, Ordering::Relaxed);
    let cancelled = engine.run_controlled(mid_task.id, None, &pause, &cancel)?;
    assert_eq!(cancelled.task.state, TaskState::Cancelled);
    // The cancel flag is observed at the first boundary after the reused chunk.
    assert_eq!(cancelled.task.completed_chunks, 1);
    assert!(
        !engine
            .files()?
            .iter()
            .any(|file| file.path == "/Controlled/mid-cancel.bin")
    );
    assert!(matches!(
        engine.run(mid_task.id, None),
        Err(CoreError::Invalid(_))
    ));
    let retried = engine.retry_task(mid_task.id)?;
    assert_eq!(retried.state, TaskState::Queued);
    cancel.store(false, Ordering::Relaxed);
    let report = engine.run_controlled(mid_task.id, None, &pause, &cancel)?;
    assert_eq!(report.task.state, TaskState::Completed);
    let exported = directory.path().join("mid-cancel-export.bin");
    engine.export("/Controlled/mid-cancel.bin", &exported)?;
    assert_eq!(fs::read(exported)?, bytes);
    Ok(())
}

#[test]
fn retry_task_validates_terminal_state_source_and_destination() -> Result<(), Box<dyn Error>> {
    let (directory, root) = repository()?;
    let mut engine = Engine::open(&root)?;

    let completed_source = write_source(&directory, "completed-source.bin", b"complete me")?;
    let completed = engine.enqueue(&completed_source, "/Retry/completed.bin", 4)?;
    let completed = engine.run(completed.id, None)?.task;
    assert_eq!(completed.state, TaskState::Completed);
    match engine.retry_task(completed.id) {
        Err(CoreError::Invalid(message)) => assert!(message.contains("completed")),
        other => return Err(format!("expected invalid completed error, got {other:?}").into()),
    }
    assert_eq!(engine.task(completed.id)?.state, TaskState::Completed);

    let missing_source = write_source(&directory, "missing-source.bin", b"temporary bytes")?;
    let missing = engine.enqueue(&missing_source, "/Retry/missing.bin", 4)?;
    fs::remove_file(&missing_source)?;
    assert!(engine.run(missing.id, None).is_err());
    let failed = engine.task(missing.id)?;
    assert_eq!(failed.state, TaskState::Failed);
    assert!(failed.last_error.is_some());
    match engine.retry_task(missing.id) {
        Err(CoreError::Invalid(message)) => assert!(message.contains("source")),
        other => return Err(format!("expected invalid source error, got {other:?}").into()),
    }
    assert_eq!(engine.task(missing.id)?.state, TaskState::Failed);

    let first_source = write_source(&directory, "conflict-first.bin", b"first payload")?;
    let first = engine.enqueue(&first_source, "/Retry/conflict.bin", 4)?;
    let first = engine.cancel(first.id)?;
    assert_eq!(first.state, TaskState::Cancelled);
    let second_source = write_source(&directory, "conflict-second.bin", b"second payload")?;
    let second = engine.enqueue(&second_source, "/Retry/conflict.bin", 4)?;
    assert_eq!(second.state, TaskState::Queued);
    match engine.retry_task(first.id) {
        Err(CoreError::Conflict(path)) => assert_eq!(path, "/Retry/conflict.bin"),
        other => return Err(format!("expected conflict error, got {other:?}").into()),
    }
    assert_eq!(engine.task(first.id)?.state, TaskState::Cancelled);
    assert_eq!(engine.retry_task(second.id)?.state, TaskState::Queued);

    let upload_source = write_source(&directory, "uploading-source.bin", b"uploading payload")?;
    let uploading = engine.enqueue(&upload_source, "/Retry/uploading.bin", 4)?;
    drop(engine);
    {
        let connection = Connection::open(root.join("metadata.db"))?;
        connection.execute(
            "UPDATE tasks SET state='uploading',last_error='interrupted' WHERE id=?1",
            [uploading.id],
        )?;
    }
    let mut engine = Engine::open(&root)?;
    match engine.retry_task(uploading.id) {
        Err(CoreError::Invalid(message)) => assert!(message.contains("uploading")),
        other => return Err(format!("expected invalid uploading error, got {other:?}").into()),
    }
    let paused = engine.pause_task(uploading.id)?;
    assert_eq!(paused.state, TaskState::Paused);
    Ok(())
}

#[test]
fn pause_task_transitions_and_rejects_terminal_states() -> Result<(), Box<dyn Error>> {
    let (directory, root) = repository()?;
    let mut engine = Engine::open(&root)?;

    let queued_source = write_source(&directory, "pause-queued.bin", b"0123456789abcdef")?;
    let queued = engine.enqueue(&queued_source, "/PauseState/queued.bin", 4)?;
    assert_eq!(queued.state, TaskState::Queued);
    let paused = engine.pause_task(queued.id)?;
    assert_eq!(paused.state, TaskState::Paused);
    assert!(paused.last_error.is_none());
    assert_eq!(engine.pause_task(queued.id)?.state, TaskState::Paused);

    let completed_source = write_source(&directory, "pause-completed.bin", b"complete")?;
    let completed = engine.enqueue(&completed_source, "/PauseState/completed.bin", 4)?;
    let completed = engine.run(completed.id, None)?.task;
    assert_eq!(completed.state, TaskState::Completed);
    assert!(matches!(
        engine.pause_task(completed.id),
        Err(CoreError::Invalid(_))
    ));
    assert_eq!(engine.task(completed.id)?.state, TaskState::Completed);

    let cancelled_source = write_source(&directory, "pause-cancelled.bin", b"cancel me")?;
    let cancelled = engine.enqueue(&cancelled_source, "/PauseState/cancelled.bin", 4)?;
    let cancelled = engine.cancel(cancelled.id)?;
    assert_eq!(cancelled.state, TaskState::Cancelled);
    assert!(matches!(
        engine.pause_task(cancelled.id),
        Err(CoreError::Invalid(_))
    ));

    let failed_source = write_source(&directory, "pause-failed.bin", b"original")?;
    let failed = engine.enqueue(&failed_source, "/PauseState/failed.bin", 4)?;
    fs::write(&failed_source, b"modified")?;
    assert!(engine.run(failed.id, None).is_err());
    assert_eq!(engine.task(failed.id)?.state, TaskState::Failed);
    assert!(matches!(
        engine.pause_task(failed.id),
        Err(CoreError::Invalid(_))
    ));

    let uploading_source = write_source(&directory, "pause-uploading.bin", b"uploading")?;
    let uploading = engine.enqueue(&uploading_source, "/PauseState/uploading.bin", 4)?;
    drop(engine);
    {
        let connection = Connection::open(root.join("metadata.db"))?;
        connection.execute(
            "UPDATE tasks SET state='uploading' WHERE id=?1",
            [uploading.id],
        )?;
    }
    let mut engine = Engine::open(&root)?;
    let paused = engine.pause_task(uploading.id)?;
    assert_eq!(paused.state, TaskState::Paused);

    assert!(matches!(
        engine.pause_task(999_999),
        Err(CoreError::NotFound(_))
    ));
    Ok(())
}
