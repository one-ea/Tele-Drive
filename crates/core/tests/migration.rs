use std::{error::Error as StdError, fs};

use tele_drive_core::{
    Engine, Error, MigrationItemInput, MigrationItemStatus, MigrationJobInput, MigrationJobStatus,
    MigrationPath,
};

fn digest(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn job_input(path: MigrationPath) -> MigrationJobInput {
    MigrationJobInput {
        source_account_id: "1001".into(),
        target_account_id: "2002".into(),
        path,
        source_space_id: Some("a".repeat(64)),
        source_chat_id: Some("-100".into()),
        target_space_id: Some("b".repeat(64)),
        target_chat_id: Some("-200".into()),
        bundle_path: Some("migration-bundle".into()),
    }
}

#[test]
fn migration_path_selection_prefers_takeover_then_server_copy_then_reupload() {
    assert_eq!(
        MigrationPath::select(true, true),
        MigrationPath::SameGroupTakeover
    );
    assert_eq!(
        MigrationPath::select(false, true),
        MigrationPath::ServerSideCopy
    );
    assert_eq!(
        MigrationPath::select(false, false),
        MigrationPath::DownloadReupload
    );
}

#[test]
fn migration_journal_persists_items_progress_and_source_target_mappings()
-> Result<(), Box<dyn StdError>> {
    let directory = tempfile::tempdir()?;
    let root = directory.path().join("repository");
    let job_id;
    let sha = digest(b"migrated content");
    {
        let mut engine = Engine::open(&root)?;
        let job = engine.create_migration_job(&job_input(MigrationPath::DownloadReupload))?;
        assert_eq!(job.status, MigrationJobStatus::Planned);
        assert_eq!(job.path, MigrationPath::DownloadReupload);
        job_id = job.id;
        engine.set_migration_job_status(job_id, MigrationJobStatus::Running, None)?;
        let item = engine.record_migration_item(
            job_id,
            &MigrationItemInput {
                source_path: "/Docs/a.txt".into(),
                target_path: "/Target/Docs/a.txt".into(),
                sha256: sha.clone(),
                size: 16,
                status: MigrationItemStatus::Uploaded,
                target_chat_id: Some("-200".into()),
                target_message_id: Some("55".into()),
                target_version: Some(1),
                receipt_path: Some("uploads/a.json".into()),
                error: None,
            },
        )?;
        assert_eq!(item.status, MigrationItemStatus::Uploaded);
        // Re-recording the same mapping is an idempotent progress update.
        engine.record_migration_item(
            job_id,
            &MigrationItemInput {
                source_path: "/Docs/a.txt".into(),
                target_path: "/Target/Docs/a.txt".into(),
                sha256: sha.clone(),
                size: 16,
                status: MigrationItemStatus::Verified,
                target_chat_id: Some("-200".into()),
                target_message_id: Some("55".into()),
                target_version: Some(1),
                receipt_path: Some("uploads/a.json".into()),
                error: None,
            },
        )?;
        engine.record_migration_item(
            job_id,
            &MigrationItemInput {
                source_path: "/Docs/b.txt".into(),
                target_path: "/Target/Docs/b.txt".into(),
                sha256: digest(b"second file"),
                size: 11,
                status: MigrationItemStatus::Failed,
                target_chat_id: None,
                target_message_id: None,
                target_version: None,
                receipt_path: None,
                error: Some("rate_limited".into()),
            },
        )?;
        let summary = engine.migration_summary(job_id)?;
        assert_eq!(summary.total_items, 2);
        assert_eq!(summary.verified_items, 1);
        assert_eq!(summary.failed_items, 1);
        assert_eq!(summary.verified_bytes, 16);
        assert_eq!(summary.total_bytes, 27);
        engine.set_migration_job_status(
            job_id,
            MigrationJobStatus::Partial,
            Some("one item failed"),
        )?;
    }
    {
        let engine = Engine::open(&root)?;
        let job = engine.migration_job(job_id)?;
        assert_eq!(job.status, MigrationJobStatus::Partial);
        assert_eq!(job.error.as_deref(), Some("one item failed"));
        let items = engine.migration_items(job_id)?;
        assert_eq!(items.len(), 2);
        assert_eq!(
            items
                .iter()
                .find(|item| item.source_path == "/Docs/a.txt")
                .ok_or("missing item")?
                .target_path,
            "/Target/Docs/a.txt"
        );
        assert_eq!(engine.migration_jobs()?.len(), 1);
    }
    Ok(())
}

#[test]
fn migration_journal_rejects_invalid_accounts_digests_and_reopening_completed_jobs()
-> Result<(), Box<dyn StdError>> {
    let directory = tempfile::tempdir()?;
    let mut engine = Engine::open(directory.path())?;
    let mut same = job_input(MigrationPath::DownloadReupload);
    same.target_account_id = same.source_account_id.clone();
    assert!(matches!(
        engine.create_migration_job(&same),
        Err(Error::Invalid(_))
    ));
    let job = engine.create_migration_job(&job_input(MigrationPath::ServerSideCopy))?;
    assert!(matches!(
        engine.record_migration_item(
            job.id,
            &MigrationItemInput {
                source_path: "/Docs/a.txt".into(),
                target_path: "/Target/a.txt".into(),
                sha256: "bad".into(),
                size: 1,
                status: MigrationItemStatus::Pending,
                target_chat_id: None,
                target_message_id: None,
                target_version: None,
                receipt_path: None,
                error: None,
            }
        ),
        Err(Error::Invalid(_))
    ));
    engine.set_migration_job_status(job.id, MigrationJobStatus::Completed, None)?;
    assert!(matches!(
        engine.set_migration_job_status(job.id, MigrationJobStatus::Running, None),
        Err(Error::Invalid(_))
    ));
    // The journal lives alongside normal repository data.
    assert!(fs::metadata(directory.path().join("metadata.db"))?.len() > 0);
    Ok(())
}
