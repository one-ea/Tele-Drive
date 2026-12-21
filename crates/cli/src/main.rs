use std::{
    error::Error,
    fs::OpenOptions,
    io::{self, Write},
    path::PathBuf,
    process::ExitCode,
};

use clap::{CommandFactory, FromArgMatches, Parser, Subcommand};
use serde::Serialize;
use serde_json::json;
use tele_drive_core::{DEFAULT_CHUNK_SIZE, Engine, MAX_CHUNK_SIZE};

use i18n::Locale;
#[cfg(all(windows, target_arch = "x86_64", feature = "mount"))]
use tele_drive_cli::mount;
use tele_drive_cli::{
    activity_log, audit, cache, crypto, diagnostics, encryption, i18n, migration, network,
    recovery, release, sync, tdlib, telegram,
};

#[derive(Parser)]
#[command(
    version,
    about = "Tele-Drive storage prototype and native dependency diagnostics"
)]
struct Cli {
    #[arg(long, global = true)]
    lang: Option<String>,
    /// Local development repository. No Telegram data is written by local commands.
    #[arg(long, global = true, default_value = ".tele-drive")]
    data_dir: PathBuf,
    #[command(subcommand)]
    command: Command,
}

#[derive(clap::Args)]
struct StoreArgs {
    #[arg(long)]
    tdlib: PathBuf,
    #[arg(long)]
    space: PathBuf,
    #[arg(long)]
    catalogue: PathBuf,
    #[arg(long)]
    receipt: PathBuf,
    #[arg(long)]
    path: String,
    #[arg(long, default_value_t = 8 * 1024 * 1024)]
    remote_part_size: u64,
    source: PathBuf,
}

#[derive(Subcommand)]
enum Command {
    /// Discover and verify the newest marked catalogue in a selected chat.
    CatalogueDiscover {
        #[arg(long)]
        tdlib: PathBuf,
        #[arg(long, allow_hyphen_values = true)]
        chat: i64,
        #[arg(long)]
        output: PathBuf,
        #[arg(long, default_value_t=10, value_parser=clap::value_parser!(u32).range(1..=100))]
        max_pages: u32,
    },
    /// Merge portable versions and directories into the local SQLite index.
    CatalogueImportLocal { catalogue: PathBuf },
    /// Export the local SQLite remote index as a portable catalogue.
    CatalogueExportLocal { output: PathBuf },
    /// Inspect the last observed account authorization and restriction states.
    AccountState,
    /// List writable staging entries with their pending upload state.
    Workspace,
    /// List recycle-bin entries.
    Trash,
    /// Restore a recycle-bin entry to its original path or a new destination.
    RestoreTrash {
        id: i64,
        #[arg(long)]
        destination: Option<String>,
    },
    /// Permanently remove one recycle-bin entry or empty the whole bin.
    EmptyTrash {
        #[arg(long)]
        id: Option<i64>,
    },
    /// Persist automatic download, TDLib, staging and trash maintenance policies.
    CachePolicy {
        #[arg(long)]
        download_budget_bytes: Option<u64>,
        #[arg(long)]
        tdlib_budget_bytes: Option<u64>,
        #[arg(long)]
        upload_staging_max_age_seconds: Option<u64>,
        #[arg(long)]
        upload_staging_budget_bytes: Option<u64>,
        #[arg(long)]
        trash_max_age_seconds: Option<u64>,
        #[arg(long)]
        trash_max_bytes: Option<u64>,
        #[arg(long)]
        history_keep_versions: Option<u64>,
        #[arg(long)]
        refresh_recovery_package: bool,
        /// Single-file upload mode: staged copies first, direct reads the source in place.
        #[arg(long, value_enum)]
        upload_mode: Option<cache::UploadMode>,
    },
    /// Inspect disposable download-cache usage, optionally pruning to a budget.
    Cache {
        #[arg(long)]
        budget_bytes: Option<u64>,
    },
    /// Apply configured cache, staging, trash retention and orphan cleanup policies.
    Maintain,
    /// Add local directory paths, including empty ones, to a catalogue.
    CatalogueDirectories { catalogue: PathBuf },
    /// Move a logical file or directory tree and all versions without uploading bytes.
    CatalogueMove {
        #[arg(long)]
        catalogue: PathBuf,
        source: String,
        destination: String,
    },
    /// Upload a logical file to its directory topic and register its version.
    TelegramStore(Box<StoreArgs>),
    /// Publish a validated catalogue snapshot to a selected Telegram chat.
    CataloguePublish {
        #[arg(long)]
        tdlib: PathBuf,
        #[arg(long, allow_hyphen_values = true)]
        chat: i64,
        #[arg(long)]
        receipt: PathBuf,
        catalogue: PathBuf,
    },
    /// Recover a remote catalogue using its confirmed publication receipt.
    CatalogueFetch {
        #[arg(long)]
        tdlib: PathBuf,
        #[arg(long)]
        receipt: PathBuf,
        #[arg(long)]
        output: PathBuf,
    },
    /// Register a confirmed upload under a logical path, retaining versions.
    CatalogueAdd {
        #[arg(long)]
        catalogue: PathBuf,
        #[arg(long)]
        receipt: PathBuf,
        path: String,
    },
    /// Inspect a portable file-reference catalogue and its versions.
    CatalogueList { catalogue: PathBuf },
    /// Export latest catalogue versions as a recovery package.
    CatalogueExport {
        catalogue: PathBuf,
        #[arg(long)]
        output: PathBuf,
        #[arg(long, requires = "file_version")]
        path: Option<String>,
        #[arg(long, requires = "path", value_parser = clap::value_parser!(u64).range(1..))]
        file_version: Option<u64>,
    },
    /// Export portable remote references from confirmed upload receipts.
    RecoveryExport {
        #[arg(long)]
        output: PathBuf,
        #[arg(required = true)]
        receipts: Vec<PathBuf>,
    },
    /// Inspect a portable recovery package without contacting Telegram.
    RecoveryInspect { package: PathBuf },
    /// Download files referenced by a recovery package into a new destination.
    RecoveryRestore {
        #[arg(long)]
        tdlib: PathBuf,
        package: PathBuf,
        destination: PathBuf,
    },
    /// Create a persistent local directory, including missing parents.
    Mkdir { path: String },
    /// List persistent local directories, including empty directories.
    Directories,
    /// Move a persistent local directory tree without rewriting file bytes.
    MoveDirectory { source: String, destination: String },
    /// Upload a multipart file into an existing mapped directory topic.
    TelegramSpaceMultipartUpload {
        #[arg(long)]
        tdlib: PathBuf,
        #[arg(long)]
        space: PathBuf,
        #[arg(long)]
        directory: String,
        #[arg(long)]
        receipt: PathBuf,
        #[arg(long, default_value_t = 8 * 1024 * 1024)]
        remote_part_size: u64,
        source: PathBuf,
    },
    /// Upload a document into an existing mapped directory topic.
    TelegramSpaceUpload {
        #[arg(long)]
        tdlib: PathBuf,
        #[arg(long)]
        space: PathBuf,
        #[arg(long)]
        directory: String,
        #[arg(long)]
        receipt: PathBuf,
        source: PathBuf,
    },
    /// Create or recover a top-level directory topic in an existing space.
    TelegramSpaceTopic {
        #[arg(long)]
        tdlib: PathBuf,
        #[arg(long)]
        receipt: PathBuf,
        name: String,
    },
    /// Initialize or resume an account-bound private forum storage space.
    TelegramSpaceInit {
        #[arg(long)]
        tdlib: PathBuf,
        #[arg(long)]
        receipt: PathBuf,
    },
    /// Verify and take over an existing ready space as the current account.
    TelegramSpaceTakeover {
        #[arg(long)]
        tdlib: PathBuf,
        #[arg(long)]
        source_space: PathBuf,
        #[arg(long)]
        receipt: PathBuf,
    },
    /// Copy one document message server-side after checking copy permissions.
    TelegramCopyMessage {
        #[arg(long)]
        tdlib: PathBuf,
        #[arg(long, allow_hyphen_values = true)]
        source_chat: i64,
        #[arg(long)]
        source_message: i64,
        #[arg(long, allow_hyphen_values = true)]
        target_chat: i64,
        #[arg(long)]
        target_topic: Option<i32>,
    },
    /// Copy a fully confirmed multipart file server-side and republish its manifest.
    TelegramCopyMultipart {
        #[arg(long)]
        tdlib: PathBuf,
        #[arg(long, allow_hyphen_values = true)]
        source_chat: i64,
        #[arg(long)]
        source_message: i64,
        #[arg(long, allow_hyphen_values = true)]
        target_chat: i64,
        #[arg(long)]
        target_topic: Option<i32>,
        #[arg(long)]
        receipt: PathBuf,
    },
    /// Inspect a selected chat's forum metadata and topics without changing it.
    TelegramForumInspect {
        #[arg(long)]
        tdlib: PathBuf,
        #[arg(long, allow_hyphen_values = true)]
        chat: i64,
        #[arg(long, default_value_t = 10, value_parser = clap::value_parser!(u32).range(1..=100))]
        max_pages: u32,
    },
    /// Scan Saved Messages, groups and channels and import file references.
    TelegramImport {
        #[arg(long)]
        tdlib: PathBuf,
        /// Explicit chat identifier to scan; may be repeated.
        #[arg(long = "chat", allow_hyphen_values = true)]
        chat: Vec<i64>,
        #[arg(long)]
        saved: bool,
        #[arg(long)]
        groups: bool,
        #[arg(long)]
        channels: bool,
        #[arg(long, default_value = "/Imported")]
        destination: String,
        #[arg(long, default_value_t = 20, value_parser = clap::value_parser!(u32).range(1..=100))]
        max_chats: u32,
        #[arg(long, default_value_t = 200, value_parser = clap::value_parser!(u32).range(1..=1000))]
        max_messages: u32,
    },
    /// List imported Telegram file references and their availability status.
    ImportedList,
    /// Rebind an imported reference to another source message or document.
    ImportedRelink {
        id: i64,
        #[arg(long, allow_hyphen_values = true)]
        chat: i64,
        #[arg(long)]
        message: i64,
        #[arg(long)]
        file_id: i64,
    },
    /// Create or update a synchronization profile.
    SyncProfileSet {
        #[arg(long)]
        id: Option<i64>,
        #[arg(long)]
        name: String,
        #[arg(long)]
        local_root: PathBuf,
        #[arg(long)]
        destination: String,
        #[arg(long, value_parser = ["backup", "mirror", "two-way"])]
        mode: String,
        #[arg(long)]
        allow_delete: bool,
        #[arg(long)]
        allow_mass_delete: bool,
        #[arg(long)]
        interval_seconds: Option<u64>,
        #[arg(long)]
        schedule_time: Option<String>,
        /// Five-field cron expression in local time (minute hour day month weekday).
        #[arg(long)]
        schedule_cron: Option<String>,
        /// Relative-path include glob; repeat for multiple patterns.
        #[arg(long = "include")]
        include_patterns: Vec<String>,
        /// Relative-path exclude glob; repeat for multiple patterns.
        #[arg(long = "exclude")]
        exclude_patterns: Vec<String>,
        #[arg(long)]
        disabled: bool,
    },
    /// List synchronization profiles.
    SyncProfiles,
    /// Delete a synchronization profile and its baseline and run logs.
    SyncProfileRemove { id: i64 },
    /// Plan a synchronization profile and persist its difference log.
    SyncPlan {
        profile: i64,
        #[arg(long)]
        force_mass_delete: bool,
    },
    /// Plan and execute a synchronization profile through Telegram.
    SyncRun {
        #[arg(long)]
        tdlib: PathBuf,
        profile: i64,
        #[arg(long)]
        force_mass_delete: bool,
        #[arg(long, default_value_t = 8 * 1024 * 1024)]
        part_size: u64,
    },
    /// Run enabled synchronization profiles whose interval has elapsed.
    SyncRunDue {
        #[arg(long)]
        tdlib: PathBuf,
        #[arg(long)]
        force_mass_delete: bool,
        #[arg(long, default_value_t = 8 * 1024 * 1024)]
        part_size: u64,
    },
    /// List recent synchronization runs.
    SyncRuns {
        #[arg(long)]
        profile: Option<i64>,
    },
    /// Create encrypted vault key material for a passphrase.
    CryptoInit { output: PathBuf },
    /// Enable client-side encryption for new uploads using an existing vault file.
    EncryptionEnable {
        #[arg(long)]
        vault: PathBuf,
        #[arg(long, default_value_t = 1024 * 1024)]
        chunk_size: u32,
    },
    /// Disable encryption for new uploads while keeping the vault configuration.
    EncryptionDisable,
    /// Show repository client-side encryption configuration.
    EncryptionStatus,
    /// Encrypt existing plaintext local content chunks and staging files in place.
    EncryptionEncryptLocal,
    /// Export recovery key material for another device.
    CryptoExport { key: PathBuf, output: PathBuf },
    /// Rewrap vault key material with a new passphrase.
    CryptoChangePassphrase { key: PathBuf },
    /// Encrypt a file with chunked authenticated encryption.
    CryptoEncrypt {
        key: PathBuf,
        #[arg(long, default_value_t = 1024 * 1024)]
        chunk_size: u32,
        source: PathBuf,
        destination: PathBuf,
    },
    /// Decrypt an authenticated encrypted file.
    CryptoDecrypt {
        key: PathBuf,
        source: PathBuf,
        destination: PathBuf,
    },
    /// Re-encrypt a file from an old vault key to a new vault key.
    CryptoReencrypt {
        #[arg(long)]
        old_key: PathBuf,
        #[arg(long)]
        new_key: PathBuf,
        source: PathBuf,
        destination: PathBuf,
    },
    /// Re-encrypt every .enc file in a directory with a resumable manifest.
    CryptoReencryptDirectory {
        #[arg(long)]
        old_key: PathBuf,
        #[arg(long)]
        new_key: PathBuf,
        source: PathBuf,
        destination: PathBuf,
    },
    /// Read and authenticate a byte range from an encrypted file.
    CryptoRange {
        key: PathBuf,
        source: PathBuf,
        offset: u64,
        length: u64,
        #[arg(long)]
        output: Option<PathBuf>,
    },
    /// Export actual local content into an independent backup directory.
    ContentBackupExport { output: PathBuf },
    /// Export an encrypted independent content backup using vault key material.
    ContentBackupExportEncrypted {
        key: PathBuf,
        #[arg(long, default_value_t = 1024 * 1024)]
        chunk_size: u32,
        output: PathBuf,
    },
    /// Verify an encrypted independent content backup using vault key material.
    ContentBackupVerifyEncrypted { key: PathBuf, directory: PathBuf },
    /// Restore an encrypted independent content backup into the local repository.
    ContentBackupRestoreEncrypted { key: PathBuf, directory: PathBuf },
    /// Verify an independent content backup without opening a repository.
    ContentBackupVerify { directory: PathBuf },
    /// Report local/remote coverage boundaries without writing a backup.
    ContentBackupCoverage,
    /// Combine backup coverage with optional read-only second-administrator audit.
    BackupAudit {
        #[arg(long)]
        tdlib: Option<PathBuf>,
        #[arg(long, allow_hyphen_values = true)]
        chat: Option<i64>,
        #[arg(long)]
        user_id: Option<i64>,
        #[arg(long)]
        record: bool,
    },
    /// Create or update a periodic joint backup/second-administrator audit schedule.
    BackupAuditScheduleSet {
        #[arg(long)]
        id: Option<i64>,
        #[arg(long)]
        name: String,
        #[arg(long, allow_hyphen_values = true)]
        chat: i64,
        #[arg(long)]
        user_id: i64,
        #[arg(long, default_value_t = 86400)]
        interval_seconds: u64,
        #[arg(long)]
        disabled: bool,
    },
    /// List periodic joint audit schedules.
    BackupAuditScheduleList,
    /// Delete a periodic joint audit schedule.
    BackupAuditScheduleRemove { id: i64 },
    /// Run one joint audit schedule immediately.
    BackupAuditRun {
        #[arg(long)]
        tdlib: PathBuf,
        id: i64,
    },
    /// Run every enabled joint audit schedule whose interval elapsed.
    BackupAuditRunDue {
        #[arg(long)]
        tdlib: PathBuf,
    },
    /// List persisted joint audit history and alerts.
    BackupAuditHistory {
        #[arg(long, default_value_t = 100, value_parser = clap::value_parser!(u64).range(1..=1000))]
        limit: u64,
    },
    /// Restore an independent content backup into the local repository.
    ContentBackupRestore { directory: PathBuf },
    /// Retain only the newest remote versions per path.
    HistoryPrune {
        #[arg(long, default_value_t = 10)]
        keep: u64,
    },
    /// Retain only the newest synchronization events per profile.
    SyncEventsPrune {
        #[arg(long, default_value_t = 1000)]
        keep: u64,
    },
    /// Plan an account migration using the takeover/copy/re-upload order.
    MigrationPlan {
        #[arg(long)]
        source_account: String,
        #[arg(long)]
        target_account: String,
        #[arg(long)]
        source_space: Option<PathBuf>,
        #[arg(long)]
        target_space: Option<PathBuf>,
        #[arg(long)]
        server_copy_available: bool,
        #[arg(long)]
        bundle: Option<PathBuf>,
    },
    /// List persisted migration jobs and progress summaries.
    MigrationJobs,
    /// Inspect one migration job, its mappings and progress.
    MigrationStatus {
        #[arg(long)]
        job_id: i64,
    },
    /// Export a resumable migration bundle with source/target account metadata.
    MigrationExport {
        output: PathBuf,
        #[arg(long)]
        source_account: String,
        #[arg(long)]
        target_account: String,
        #[arg(long, default_value = "download-reupload")]
        path: String,
        #[arg(long)]
        source_space: Option<PathBuf>,
        #[arg(long)]
        target_space: Option<PathBuf>,
    },
    /// Export an encrypted resumable migration bundle with vault key material.
    MigrationExportEncrypted {
        key: PathBuf,
        #[arg(long, default_value_t = 1024 * 1024)]
        chunk_size: u32,
        output: PathBuf,
        #[arg(long)]
        source_account: String,
        #[arg(long)]
        target_account: String,
        #[arg(long, default_value = "download-reupload")]
        path: String,
        #[arg(long)]
        source_space: Option<PathBuf>,
        #[arg(long)]
        target_space: Option<PathBuf>,
    },
    /// Verify and import a migration bundle into the local repository.
    MigrationImport { directory: PathBuf },
    /// Verify, decrypt and import an encrypted migration bundle.
    MigrationImportEncrypted { key: PathBuf, directory: PathBuf },
    /// Apply an encrypted migration bundle with resumable verified uploads.
    MigrationApplyEncrypted {
        key: PathBuf,
        #[arg(long)]
        tdlib: PathBuf,
        bundle: PathBuf,
        #[arg(long)]
        space: PathBuf,
        #[arg(long)]
        catalogue: PathBuf,
        #[arg(long)]
        receipts: PathBuf,
        #[arg(long, default_value_t = 8 * 1024 * 1024)]
        part_size: u64,
    },
    /// Apply a migration bundle to a target space with resumable uploads.
    MigrationApply {
        #[arg(long)]
        tdlib: PathBuf,
        bundle: PathBuf,
        #[arg(long)]
        space: PathBuf,
        #[arg(long)]
        catalogue: PathBuf,
        #[arg(long)]
        receipts: PathBuf,
        #[arg(long, default_value_t = 8 * 1024 * 1024)]
        part_size: u64,
    },
    /// Export synchronization metadata for another device.
    SyncSnapshotExport { output: PathBuf },
    /// Import synchronization metadata from another device.
    SyncSnapshotImport {
        source: PathBuf,
        #[arg(long)]
        local_root: Option<PathBuf>,
    },
    /// Show the local replica identity and per-profile causal version vectors.
    SyncVectorShow {
        /// Limit output to one synchronization profile.
        #[arg(long)]
        profile: Option<i64>,
    },
    /// Publish a validated synchronization snapshot as a Telegram document.
    SyncSnapshotPublish {
        #[arg(long)]
        tdlib: PathBuf,
        #[arg(long, allow_hyphen_values = true)]
        chat: i64,
        #[arg(long)]
        receipt: PathBuf,
        snapshot: PathBuf,
    },
    /// Fetch and verify a published synchronization snapshot by receipt.
    SyncSnapshotFetch {
        #[arg(long)]
        tdlib: PathBuf,
        #[arg(long)]
        receipt: PathBuf,
        output: PathBuf,
    },
    /// Discover and verify the newest marked synchronization snapshot in a chat.
    SyncSnapshotDiscover {
        #[arg(long)]
        tdlib: PathBuf,
        #[arg(long, allow_hyphen_values = true)]
        chat: i64,
        #[arg(long)]
        output: PathBuf,
        #[arg(long, default_value_t = 10, value_parser = clap::value_parser!(u32).range(1..=100))]
        max_pages: u32,
    },
    /// Discover, download, validate and import the newest synchronization snapshot.
    SyncSnapshotPull {
        #[arg(long)]
        tdlib: PathBuf,
        #[arg(long, allow_hyphen_values = true)]
        chat: i64,
        #[arg(long)]
        local_root: Option<PathBuf>,
        #[arg(long, default_value_t = 10, value_parser = clap::value_parser!(u32).range(1..=100))]
        max_pages: u32,
    },
    /// Create or update a background synchronization-snapshot pull watch.
    SyncSnapshotWatchSet {
        #[arg(long)]
        id: Option<i64>,
        #[arg(long)]
        name: String,
        #[arg(long, allow_hyphen_values = true)]
        chat: i64,
        #[arg(long)]
        local_root: Option<PathBuf>,
        #[arg(long, default_value_t = 3600)]
        interval_seconds: u64,
        #[arg(long, default_value_t = 10, value_parser = clap::value_parser!(u32).range(1..=100))]
        max_pages: u32,
        #[arg(long)]
        disabled: bool,
    },
    /// List background synchronization-snapshot pull watches.
    SyncSnapshotWatchList,
    /// Delete a background synchronization-snapshot pull watch.
    SyncSnapshotWatchRemove { id: i64 },
    /// Pull one synchronization-snapshot watch immediately.
    SyncSnapshotWatchRun {
        #[arg(long)]
        tdlib: PathBuf,
        id: i64,
    },
    /// Pull every enabled synchronization-snapshot watch whose interval elapsed.
    SyncSnapshotWatchRunDue {
        #[arg(long)]
        tdlib: PathBuf,
    },
    /// Download an imported file reference and verify its content.
    ImportedDownload {
        #[arg(long)]
        tdlib: PathBuf,
        id: i64,
        destination: PathBuf,
    },
    /// Reconcile an interrupted upload without submitting another file message.
    TelegramReconcile {
        #[arg(long)]
        tdlib: PathBuf,
        #[arg(long)]
        receipt: PathBuf,
        #[arg(long, default_value_t = 10, value_parser = clap::value_parser!(u32).range(1..=100))]
        max_pages: u32,
        /// Retry a recorded failed message only when TDLib permits it now.
        #[arg(long)]
        retry_failed: bool,
        /// Resume a validated prepared checkpoint by sending its existing staged file.
        #[arg(long)]
        resume_prepared: bool,
    },
    /// Upload one test document to an explicitly selected Telegram chat.
    TelegramUpload {
        #[arg(long)]
        tdlib: PathBuf,
        #[arg(long, allow_hyphen_values = true)]
        chat: i64,
        source: PathBuf,
        #[arg(long)]
        receipt: PathBuf,
    },
    /// Upload a completed local file as recoverable application-level parts.
    TelegramMultipartUpload {
        #[arg(long)]
        tdlib: PathBuf,
        #[arg(long, allow_hyphen_values = true)]
        chat: i64,
        source: PathBuf,
        #[arg(long)]
        receipt: PathBuf,
        #[arg(long, default_value_t = 1024 * 1024 * 1024)]
        remote_part_size: u64,
    },
    /// Restore and verify a multipart file using its remote manifest message.
    TelegramMultipartDownload {
        #[arg(long)]
        tdlib: PathBuf,
        #[arg(long, allow_hyphen_values = true)]
        chat: i64,
        #[arg(long)]
        message: i64,
        #[arg(long)]
        sha256: String,
        destination: PathBuf,
    },
    /// Read a byte range from a remote file, downloading only covering parts/chunks.
    TelegramRange {
        #[arg(long)]
        tdlib: PathBuf,
        #[arg(long, allow_hyphen_values = true)]
        chat: i64,
        #[arg(long)]
        message: i64,
        /// Manifest digest for multipart files, or ciphertext digest for single files.
        #[arg(long)]
        sha256: String,
        /// Plaintext content digest used for whole-file verification.
        #[arg(long)]
        content_sha256: String,
        #[arg(long)]
        multipart: bool,
        #[arg(long)]
        encrypted: bool,
        #[arg(long)]
        offset: u64,
        #[arg(long, value_parser = clap::value_parser!(u32).range(1..=67_108_864))]
        length: u32,
        #[arg(long)]
        output: PathBuf,
        /// Vault key material file; otherwise TELE_DRIVE_VAULT_PASSPHRASE with repository config is used.
        #[arg(long)]
        key: Option<PathBuf>,
    },
    /// Download a Telegram document and verify the expected SHA-256.
    TelegramDownload {
        #[arg(long)]
        tdlib: PathBuf,
        #[arg(long, allow_hyphen_values = true)]
        chat: i64,
        #[arg(long)]
        message: i64,
        #[arg(long)]
        sha256: String,
        destination: PathBuf,
    },
    /// Build and inspect a versioned remote-part plan without contacting Telegram.
    RemotePlan {
        path: String,
        #[arg(long)]
        operation: String,
        #[arg(long, default_value_t = 1024 * 1024 * 1024)]
        remote_part_size: u64,
        #[arg(long)]
        materialize_dir: Option<PathBuf>,
    },
    /// Inspect network configuration, configure via stdin, or test connectivity.
    Network {
        #[command(subcommand)]
        action: NetworkCommand,
    },
    /// Sign in to Telegram interactively, preserving an encrypted TDLib session.
    Login {
        #[arg(long)]
        tdlib: PathBuf,
        /// Use a phone number and verification code instead of a QR code.
        #[arg(long)]
        phone: bool,
    },
    /// Exercise TDLib client creation, initial auth state and clean shutdown.
    TdlibCheck {
        /// Absolute path to the trusted TDLib library.
        #[arg(long)]
        tdlib: PathBuf,
    },
    /// Mount the local catalogue as a read-only Windows x64 drive. Enter stops it.
    #[cfg(all(windows, target_arch = "x86_64", feature = "mount"))]
    Mount { mountpoint: String },
    /// Export a redacted diagnostics report without credentials, paths or session data.
    DiagnosticsExport {
        #[arg(long)]
        tdlib: Option<PathBuf>,
        output: PathBuf,
    },
    /// Show recent redacted CLI/desktop activity log entries.
    LogsTail {
        #[arg(long, default_value_t = 50, value_parser = clap::value_parser!(u32).range(1..=1000))]
        limit: u32,
    },
    /// Export recent redacted activity log entries to a new JSON file.
    LogsExport {
        #[arg(long, default_value_t = 200, value_parser = clap::value_parser!(u32).range(1..=1000))]
        limit: u32,
        #[arg(long)]
        output: PathBuf,
    },
    /// Generate an Ed25519 release signing key pair without overwriting existing files.
    ReleaseKeygen {
        #[arg(long)]
        private_key: PathBuf,
        #[arg(long)]
        public_key: PathBuf,
    },
    /// Create a signed release manifest and optional update source URLs.
    ReleaseManifest {
        #[arg(long)]
        version: String,
        #[arg(long, default_value = "stable")]
        channel: String,
        #[arg(long, default_value = "")]
        notes: String,
        #[arg(long, default_value = "windows-x86_64")]
        platform: String,
        #[arg(long)]
        base_url: Option<String>,
        /// Artifact in KIND=PATH form; repeat for installer, portable and cli files.
        #[arg(long = "artifact", value_name = "KIND=PATH", required = true)]
        artifacts: Vec<String>,
        #[arg(long)]
        private_key: PathBuf,
        #[arg(long)]
        output: PathBuf,
    },
    /// Verify a signed update manifest and compare it with the current version.
    UpdateCheck {
        /// Manifest file path or HTTPS URL (HTTP is accepted only for loopback).
        #[arg(long)]
        manifest: String,
        #[arg(long)]
        public_key: PathBuf,
        #[arg(long)]
        current_version: String,
        /// Optional directory whose artifact files must match manifest size and SHA-256.
        #[arg(long)]
        artifact_dir: Option<PathBuf>,
    },
    /// Verify a signed manifest and download a resumable artifact into a directory.
    UpdateFetch {
        #[arg(long)]
        manifest: String,
        #[arg(long)]
        public_key: PathBuf,
        #[arg(long)]
        destination: PathBuf,
        #[arg(long, default_value = "installer")]
        kind: String,
        #[arg(long)]
        version: Option<String>,
        #[arg(long)]
        current_version: Option<String>,
    },
    /// Verify, download and launch a signed update installer.
    UpdateInstall {
        #[arg(long)]
        manifest: String,
        #[arg(long)]
        public_key: PathBuf,
        #[arg(long)]
        destination: PathBuf,
        #[arg(long, default_value = "installer")]
        kind: String,
        #[arg(long)]
        version: Option<String>,
        #[arg(long)]
        current_version: String,
        /// Pass `/S` to the NSIS installer.
        #[arg(long)]
        silent: bool,
        /// Download and verify without launching the installer.
        #[arg(long)]
        no_launch: bool,
    },
    /// Report platform, SQLite and optional TDLib availability without login.
    Doctor {
        /// Explicit path to a trusted TDLib native library to load and probe.
        #[arg(long)]
        tdlib: Option<PathBuf>,
    },
    /// Initialize a local development repository.
    Init,
    /// Queue a local source file. Keep it unchanged until the task completes.
    Enqueue {
        source: PathBuf,
        /// Virtual destination, for example /Documents/report.pdf.
        path: String,
        #[arg(long, default_value_t = DEFAULT_CHUNK_SIZE, value_parser = clap::value_parser!(u32).range(1..=MAX_CHUNK_SIZE as i64))]
        chunk_size: u32,
    },
    /// Process or resume a task using the local disk backend.
    Run {
        task: i64,
        /// Pause after recording this many new chunks.
        #[arg(long, value_parser = clap::value_parser!(u64).range(1..))]
        max_chunks: Option<u64>,
    },
    /// List persisted transfers.
    Tasks,
    /// Cancel an unpublished transfer.
    Cancel { task: i64 },
    /// List complete local files.
    List,
    /// Export a file, checking its SHA-256 and refusing to overwrite a target.
    Get { path: String, destination: PathBuf },
    /// Read a byte range to stdout or a new file.
    Read {
        path: String,
        #[arg(long, default_value_t = 0)]
        offset: u64,
        #[arg(long, value_parser = clap::value_parser!(u32).range(0..=MAX_CHUNK_SIZE as i64))]
        length: u32,
        #[arg(long)]
        output: Option<PathBuf>,
    },
    /// Change a virtual file path without rewriting its content.
    Rename { source: String, destination: String },
}

#[derive(Subcommand)]
enum NetworkCommand {
    Show,
    Set,
    Check {
        #[arg(long)]
        tdlib: Option<PathBuf>,
        #[arg(long, default_value_t = 10, value_parser = clap::value_parser!(u64).range(1..=60))]
        timeout: u64,
    },
}

fn main() -> ExitCode {
    let arguments: Vec<_> = std::env::args_os().collect();
    let locale = match Locale::detect(&arguments) {
        Ok(locale) => locale,
        Err(error) => {
            eprintln!("{}", Locale::En.error_json(&error));
            return ExitCode::from(2);
        }
    };
    let command = locale.command(Cli::command());
    let matches = match command.try_get_matches_from(arguments) {
        Ok(matches) => matches,
        Err(error) if !error.use_stderr() => {
            let _ = error.print();
            return ExitCode::SUCCESS;
        }
        Err(error) => {
            let mut report = locale.error_json(&i18n::message("error.arguments"));
            report["details"] = error.to_string().into();
            eprintln!("{report}");
            return ExitCode::from(2);
        }
    };
    let log_action = matches
        .subcommand_name()
        .map(|name| format!("cli.{name}"))
        .unwrap_or_else(|| "cli.unknown".into());
    let log_data_dir = matches
        .get_one::<PathBuf>("data_dir")
        .cloned()
        .unwrap_or_else(|| PathBuf::from(".tele-drive"));
    let cli = match Cli::from_arg_matches(&matches) {
        Ok(cli) => cli,
        Err(error) => {
            eprintln!("{}", locale.error_json(&error));
            return ExitCode::from(2);
        }
    };
    let log_this_command = !matches!(matches.subcommand_name(), Some("logs-tail" | "logs-export"));
    let result = execute(cli, locale);
    if log_this_command {
        match &result {
            Ok(()) => {
                let _ = activity_log::append(&log_data_dir, "info", &log_action, "ok", None);
            }
            Err(error) => {
                let code = Locale::En.error_json(error.as_ref())["code"]
                    .as_str()
                    .map(str::to_string);
                let _ = activity_log::append(
                    &log_data_dir,
                    "error",
                    &log_action,
                    "failed",
                    code.as_deref(),
                );
            }
        }
    }
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{}", locale.error_json(error.as_ref()));
            ExitCode::FAILURE
        }
    }
}

fn print_json(value: &impl Serialize) -> Result<(), Box<dyn Error>> {
    let stdout = io::stdout();
    let mut output = stdout.lock();
    serde_json::to_writer_pretty(&mut output, value)?;
    writeln!(output)?;
    Ok(())
}

fn print_transfer(value: &impl Serialize, locale: Locale) -> Result<(), Box<dyn Error>> {
    let mut value = serde_json::to_value(value)?;
    fn label(value: &mut serde_json::Value, locale: Locale) {
        if let Some(state) = value.get("state").and_then(serde_json::Value::as_str) {
            value["state_label"] = locale.text(&format!("state.{state}")).into();
        }
    }
    if let Some(tasks) = value.as_array_mut() {
        for task in tasks {
            label(task, locale);
        }
    } else if let Some(task) = value.get_mut("task") {
        label(task, locale);
    } else {
        label(&mut value, locale);
    }
    print_json(&value)
}

fn execute(cli: Cli, locale: Locale) -> Result<(), Box<dyn Error>> {
    match &cli.command {
        Command::CatalogueDiscover {
            tdlib,
            chat,
            output,
            max_pages,
        } => {
            return print_json(&telegram::discover_catalogue(
                tdlib,
                &cli.data_dir,
                *chat,
                output,
                *max_pages,
                locale,
            )?);
        }
        Command::CatalogueImportLocal { catalogue } => {
            return print_json(&recovery::catalogue_import_local(catalogue, &cli.data_dir)?);
        }
        Command::CatalogueExportLocal { output } => {
            return print_json(&recovery::catalogue_export_local(&cli.data_dir, output)?);
        }
        Command::ContentBackupVerify { directory } => {
            return print_json(&tele_drive_core::backup::verify_content_backup(directory)?);
        }
        Command::ContentBackupExportEncrypted {
            key,
            chunk_size,
            output,
        } => {
            return print_json(&crypto::backup_export_encrypted(
                &cli.data_dir,
                key,
                *chunk_size,
                output,
            )?);
        }
        Command::ContentBackupVerifyEncrypted { key, directory } => {
            return print_json(&crypto::backup_verify_encrypted(key, directory)?);
        }
        Command::ContentBackupRestoreEncrypted { key, directory } => {
            return print_json(&crypto::backup_restore_encrypted(
                &cli.data_dir,
                key,
                directory,
            )?);
        }
        Command::CryptoInit { output } => return print_json(&crypto::init(output)?),
        Command::CryptoExport { key, output } => {
            return print_json(&crypto::export(key, output)?);
        }
        Command::CryptoChangePassphrase { key } => {
            return print_json(&crypto::change_passphrase(key)?);
        }
        Command::CryptoEncrypt {
            key,
            chunk_size,
            source,
            destination,
        } => {
            return print_json(&crypto::encrypt(key, *chunk_size, source, destination)?);
        }
        Command::CryptoDecrypt {
            key,
            source,
            destination,
        } => {
            return print_json(&crypto::decrypt(key, source, destination)?);
        }
        Command::CryptoReencrypt {
            old_key,
            new_key,
            source,
            destination,
        } => {
            return print_json(&crypto::reencrypt(old_key, new_key, source, destination)?);
        }
        Command::CryptoReencryptDirectory {
            old_key,
            new_key,
            source,
            destination,
        } => {
            return print_json(&crypto::reencrypt_directory(
                old_key,
                new_key,
                source,
                destination,
            )?);
        }
        Command::CryptoRange {
            key,
            source,
            offset,
            length,
            output,
        } => {
            let bytes = crypto::range(key, source, *offset, *length)?;
            return match output {
                Some(path) => {
                    let mut file = OpenOptions::new().write(true).create_new(true).open(path)?;
                    file.write_all(&bytes)?;
                    file.sync_all()?;
                    print_json(&json!({"status":"range_read","size":bytes.len(),"output":path}))
                }
                None => {
                    io::stdout().lock().write_all(&bytes)?;
                    Ok(())
                }
            };
        }
        Command::SyncProfileSet {
            id,
            name,
            local_root,
            destination,
            mode,
            allow_delete,
            allow_mass_delete,
            interval_seconds,
            schedule_time,
            schedule_cron,
            include_patterns,
            exclude_patterns,
            disabled,
        } => {
            let mode = match mode.as_str() {
                "backup" => tele_drive_core::SyncMode::Backup,
                "mirror" => tele_drive_core::SyncMode::Mirror,
                "two-way" => tele_drive_core::SyncMode::TwoWay,
                _ => return Err(i18n::message("error.invalid").into()),
            };
            return print_json(&sync::save_profile(
                &cli.data_dir,
                *id,
                &tele_drive_core::SyncProfileInput {
                    name: name.clone(),
                    local_root: local_root.to_string_lossy().into_owned(),
                    destination_root: destination.clone(),
                    mode,
                    allow_delete: *allow_delete,
                    allow_mass_delete: *allow_mass_delete,
                    interval_seconds: *interval_seconds,
                    schedule_time: schedule_time.clone(),
                    schedule_cron: schedule_cron.clone(),
                    include_patterns: include_patterns.clone(),
                    exclude_patterns: exclude_patterns.clone(),
                    enabled: !*disabled,
                },
            )?);
        }
        Command::SyncProfiles => return print_json(&sync::list_profiles(&cli.data_dir)?),
        Command::SyncProfileRemove { id } => {
            return print_json(&sync::delete_profile(&cli.data_dir, *id)?);
        }
        Command::SyncPlan {
            profile,
            force_mass_delete,
        } => {
            return print_json(&sync::plan(&cli.data_dir, *profile, *force_mass_delete)?);
        }
        Command::SyncRuns { profile } => {
            return print_json(&sync::runs(&cli.data_dir, *profile)?);
        }
        Command::SyncRun {
            tdlib,
            profile,
            force_mass_delete,
            part_size,
        } => {
            let key = encryption::unlock_from_env(&cli.data_dir)?;
            return print_json(&sync::run_profile(
                tdlib,
                &cli.data_dir,
                *profile,
                *force_mass_delete,
                *part_size,
                key.as_ref(),
                locale,
            )?);
        }
        Command::SyncRunDue {
            tdlib,
            force_mass_delete,
            part_size,
        } => {
            let key = encryption::unlock_from_env(&cli.data_dir)?;
            return print_json(&sync::run_due(
                tdlib,
                &cli.data_dir,
                *force_mass_delete,
                *part_size,
                key.as_ref(),
                locale,
            )?);
        }
        Command::CachePolicy {
            download_budget_bytes,
            tdlib_budget_bytes,
            upload_staging_max_age_seconds,
            upload_staging_budget_bytes,
            trash_max_age_seconds,
            trash_max_bytes,
            history_keep_versions,
            refresh_recovery_package,
            upload_mode,
        } => {
            return print_json(&cache::configure(
                &cli.data_dir,
                *download_budget_bytes,
                *tdlib_budget_bytes,
                *upload_staging_max_age_seconds,
                *upload_staging_budget_bytes,
                *trash_max_age_seconds,
                *trash_max_bytes,
                *history_keep_versions,
                *refresh_recovery_package,
                *upload_mode,
            )?);
        }
        Command::AccountState => {
            let path = cli.data_dir.join("telegram/account-state.json");
            let state: serde_json::Value = match std::fs::read(path) {
                Ok(bytes) => serde_json::from_slice(&bytes)?,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    json!({"version":1,"authorization":"unknown","restriction":"unknown","access":"unknown"})
                }
                Err(error) => return Err(error.into()),
            };
            return print_json(&state);
        }
        Command::Cache { budget_bytes } => {
            return print_json(&cache::maintain(&cli.data_dir, *budget_bytes)?);
        }
        Command::CatalogueDirectories { catalogue } => {
            return print_json(&recovery::catalogue_directories(catalogue, &cli.data_dir)?);
        }
        Command::CatalogueMove {
            catalogue,
            source,
            destination,
        } => return print_json(&recovery::catalogue_move(catalogue, source, destination)?),
        Command::TelegramStore(args) => {
            let StoreArgs {
                tdlib,
                space,
                catalogue,
                receipt,
                path,
                remote_part_size,
                source,
            } = args.as_ref();
            let encryption = encryption::upload_encryption(&cli.data_dir)?;
            return print_json(&recovery::store(
                tdlib,
                &cli.data_dir,
                recovery::StoreRequest {
                    space,
                    catalogue,
                    receipt,
                    path,
                    source,
                    part_size: *remote_part_size,
                    encryption: encryption.as_ref().map(|(key, chunk_size)| {
                        recovery::StoreEncryption {
                            key,
                            chunk_size: *chunk_size,
                        }
                    }),
                },
                locale,
            )?);
        }
        Command::CataloguePublish {
            tdlib,
            chat,
            receipt,
            catalogue,
        } => {
            return print_json(&recovery::catalogue_publish(
                tdlib,
                &cli.data_dir,
                catalogue,
                *chat,
                receipt,
                locale,
            )?);
        }
        Command::CatalogueFetch {
            tdlib,
            receipt,
            output,
        } => {
            return print_json(&recovery::catalogue_fetch(
                tdlib,
                &cli.data_dir,
                receipt,
                output,
                locale,
            )?);
        }
        Command::CatalogueAdd {
            catalogue,
            receipt,
            path,
        } => return print_json(&recovery::catalogue_add(catalogue, path, receipt)?),
        Command::CatalogueList { catalogue } => {
            return print_json(&recovery::catalogue_list(catalogue)?);
        }
        Command::CatalogueExport {
            catalogue,
            output,
            path,
            file_version,
        } => {
            return print_json(&match (path, file_version) {
                (Some(path), Some(version)) => {
                    recovery::catalogue_export_version(catalogue, output, path, *version)?
                }
                _ => recovery::catalogue_export(catalogue, output)?,
            });
        }
        Command::RecoveryExport { output, receipts } => {
            return print_json(&recovery::export(receipts, output)?);
        }
        Command::RecoveryInspect { package } => return print_json(&recovery::inspect(package)?),
        Command::RecoveryRestore {
            tdlib,
            package,
            destination,
        } => {
            let report = recovery::restore(tdlib, &cli.data_dir, package, destination, locale)?;
            print_json(&report)?;
            if report["status"] == "partial" {
                return Err(i18n::message("error.recovery_partial").into());
            }
            return Ok(());
        }
        _ => {}
    }
    if let Command::TelegramSpaceMultipartUpload {
        tdlib,
        space,
        directory,
        receipt,
        remote_part_size,
        source,
    } = &cli.command
    {
        return print_json(&telegram::directory_multipart_upload(
            tdlib,
            &cli.data_dir,
            telegram::DirectoryMultipartUpload {
                space,
                directory,
                receipt,
                source,
                part_size: *remote_part_size,
            },
            locale,
        )?);
    }
    if let Command::TelegramSpaceUpload {
        tdlib,
        space,
        directory,
        receipt,
        source,
    } = &cli.command
    {
        return print_json(&telegram::directory_upload(
            tdlib,
            &cli.data_dir,
            space,
            directory,
            source,
            receipt,
            locale,
        )?);
    }
    if let Command::TelegramSpaceTopic {
        tdlib,
        receipt,
        name,
    } = &cli.command
    {
        return print_json(&telegram::ensure_space_topic(
            tdlib,
            &cli.data_dir,
            receipt,
            name,
            locale,
        )?);
    }
    if let Command::TelegramSpaceInit { tdlib, receipt } = &cli.command {
        return print_json(&telegram::initialize_space(
            tdlib,
            &cli.data_dir,
            receipt,
            locale,
        )?);
    }
    if let Command::TelegramSpaceTakeover {
        tdlib,
        source_space,
        receipt,
    } = &cli.command
    {
        return print_json(&telegram::takeover_space(
            tdlib,
            &cli.data_dir,
            source_space,
            receipt,
            locale,
        )?);
    }
    if let Command::TelegramCopyMessage {
        tdlib,
        source_chat,
        source_message,
        target_chat,
        target_topic,
    } = &cli.command
    {
        return print_json(&telegram::copy_remote_message(
            tdlib,
            &cli.data_dir,
            *source_chat,
            *source_message,
            *target_chat,
            *target_topic,
            locale,
        )?);
    }
    if let Command::TelegramCopyMultipart {
        tdlib,
        source_chat,
        source_message,
        target_chat,
        target_topic,
        receipt,
    } = &cli.command
    {
        return print_json(&telegram::copy_remote_multipart(
            tdlib,
            &cli.data_dir,
            *source_chat,
            *source_message,
            *target_chat,
            *target_topic,
            receipt,
            locale,
        )?);
    }
    if let Command::MigrationPlan {
        source_account,
        target_account,
        source_space,
        target_space,
        server_copy_available,
        bundle,
    } = &cli.command
    {
        return print_json(&migration::plan(
            &cli.data_dir,
            source_account,
            target_account,
            source_space.as_deref(),
            target_space.as_deref(),
            *server_copy_available,
            bundle.as_deref(),
        )?);
    }
    if let Command::MigrationJobs = &cli.command {
        return print_json(&migration::jobs(&cli.data_dir)?);
    }
    if let Command::MigrationStatus { job_id } = &cli.command {
        return print_json(&migration::status(&cli.data_dir, *job_id)?);
    }
    if let Command::MigrationApply {
        tdlib,
        bundle,
        space,
        catalogue,
        receipts,
        part_size,
    } = &cli.command
    {
        return print_json(&migration::apply(
            tdlib,
            &cli.data_dir,
            bundle,
            space,
            catalogue,
            receipts,
            *part_size,
            locale,
        )?);
    }
    if let Command::SyncSnapshotDiscover {
        tdlib,
        chat,
        output,
        max_pages,
    } = &cli.command
    {
        return print_json(&telegram::discover_sync_snapshot(
            tdlib,
            &cli.data_dir,
            *chat,
            output,
            *max_pages,
            locale,
        )?);
    }
    if let Command::MigrationExportEncrypted {
        key,
        chunk_size,
        output,
        source_account,
        target_account,
        path,
        source_space,
        target_space,
    } = &cli.command
    {
        let path = migration::parse_path(path)?;
        return print_json(&migration::export_encrypted(
            &cli.data_dir,
            key,
            *chunk_size,
            output,
            source_account,
            target_account,
            path,
            source_space.as_deref(),
            target_space.as_deref(),
        )?);
    }
    if let Command::MigrationImportEncrypted { key, directory } = &cli.command {
        return print_json(&migration::import_encrypted(&cli.data_dir, key, directory)?);
    }
    if let Command::MigrationApplyEncrypted {
        key,
        tdlib,
        bundle,
        space,
        catalogue,
        receipts,
        part_size,
    } = &cli.command
    {
        return print_json(&migration::apply_encrypted(
            tdlib,
            &cli.data_dir,
            key,
            bundle,
            space,
            catalogue,
            receipts,
            *part_size,
            locale,
        )?);
    }
    if let Command::SyncSnapshotPull {
        tdlib,
        chat,
        local_root,
        max_pages,
    } = &cli.command
    {
        return print_json(&sync::snapshot_pull(
            tdlib,
            &cli.data_dir,
            *chat,
            local_root.as_deref(),
            *max_pages,
            locale,
        )?);
    }
    if let Command::SyncSnapshotWatchSet {
        id,
        name,
        chat,
        local_root,
        interval_seconds,
        max_pages,
        disabled,
    } = &cli.command
    {
        let input = tele_drive_core::SyncSnapshotWatchInput {
            name: name.clone(),
            chat_id: *chat,
            local_root: local_root
                .as_deref()
                .map(|path| path.to_string_lossy().into_owned()),
            interval_seconds: *interval_seconds,
            max_pages: *max_pages,
            enabled: !*disabled,
        };
        return print_json(&sync::snapshot_watch_save(&cli.data_dir, *id, &input)?);
    }
    if let Command::SyncSnapshotWatchList = &cli.command {
        return print_json(&sync::snapshot_watch_list(&cli.data_dir)?);
    }
    if let Command::SyncSnapshotWatchRemove { id } = &cli.command {
        return print_json(&sync::snapshot_watch_remove(&cli.data_dir, *id)?);
    }
    if let Command::SyncSnapshotWatchRun { tdlib, id } = &cli.command {
        return print_json(&sync::snapshot_watch_run(
            tdlib,
            &cli.data_dir,
            *id,
            locale,
        )?);
    }
    if let Command::SyncSnapshotWatchRunDue { tdlib } = &cli.command {
        return print_json(&sync::snapshot_watch_run_due(tdlib, &cli.data_dir, locale)?);
    }
    if let Command::BackupAudit {
        tdlib,
        chat,
        user_id,
        record,
    } = &cli.command
    {
        let coverage = {
            let engine = Engine::open(&cli.data_dir)?;
            engine.content_backup_coverage()?
        };
        let second_administrator = match (tdlib, chat, user_id) {
            (Some(tdlib), Some(chat), Some(user_id)) => Some(telegram::check_space_admin(
                tdlib,
                &cli.data_dir,
                *chat,
                *user_id,
                locale,
            )?),
            _ => None,
        };
        let can_manage_space = second_administrator
            .as_ref()
            .and_then(|report| report["can_manage_space"].as_bool());
        let alerts = tele_drive_core::backup::audit_alerts(
            &coverage,
            second_administrator.is_some(),
            can_manage_space,
        );
        let run = if *record {
            let mut engine = Engine::open(&cli.data_dir)?;
            Some(engine.record_backup_audit_run(
                None,
                &coverage,
                second_administrator.is_some(),
                can_manage_space,
                &alerts,
            )?)
        } else {
            None
        };
        return print_json(&json!({
            "status": if alerts.is_empty() { "ok" } else { "warning" },
            "coverage": coverage,
            "second_administrator": second_administrator,
            "alerts": alerts,
            "run": run,
            "remote_mutations_performed": false
        }));
    }
    if let Command::BackupAuditScheduleSet {
        id,
        name,
        chat,
        user_id,
        interval_seconds,
        disabled,
    } = &cli.command
    {
        let input = tele_drive_core::BackupAuditScheduleInput {
            name: name.clone(),
            chat_id: *chat,
            user_id: *user_id,
            interval_seconds: *interval_seconds,
            enabled: !*disabled,
        };
        return print_json(&audit::save_schedule(&cli.data_dir, *id, &input)?);
    }
    if let Command::BackupAuditScheduleList = &cli.command {
        return print_json(&audit::list_schedules(&cli.data_dir)?);
    }
    if let Command::BackupAuditScheduleRemove { id } = &cli.command {
        return print_json(&audit::remove_schedule(&cli.data_dir, *id)?);
    }
    if let Command::BackupAuditRun { tdlib, id } = &cli.command {
        return print_json(&audit::run_schedule(tdlib, &cli.data_dir, *id, locale)?);
    }
    if let Command::BackupAuditRunDue { tdlib } = &cli.command {
        return print_json(&audit::run_due(tdlib, &cli.data_dir, locale)?);
    }
    if let Command::BackupAuditHistory { limit } = &cli.command {
        return print_json(&audit::history(&cli.data_dir, *limit)?);
    }
    if let Command::TelegramForumInspect {
        tdlib,
        chat,
        max_pages,
    } = &cli.command
    {
        return print_json(&telegram::inspect_forum(
            tdlib,
            &cli.data_dir,
            *chat,
            *max_pages,
            locale,
        )?);
    }
    if let Command::ImportedDownload {
        tdlib,
        id,
        destination,
    } = &cli.command
    {
        return print_json(&telegram::download_imported(
            tdlib,
            &cli.data_dir,
            *id,
            destination,
            locale,
        )?);
    }
    if let Command::TelegramImport {
        tdlib,
        chat,
        saved,
        groups,
        channels,
        destination,
        max_chats,
        max_messages,
    } = &cli.command
    {
        let any_selected = *saved || *groups || *channels || !chat.is_empty();
        let request = telegram::ImportRequest {
            chat_ids: chat.clone(),
            saved: if any_selected { *saved } else { true },
            groups: if any_selected { *groups } else { true },
            channels: if any_selected { *channels } else { true },
            destination: destination.clone(),
            max_chats: *max_chats,
            max_messages: *max_messages,
        };
        return print_json(&telegram::scan_imports(
            tdlib,
            &cli.data_dir,
            &request,
            locale,
        )?);
    }
    if let Command::TelegramReconcile {
        tdlib,
        receipt,
        max_pages,
        retry_failed,
        resume_prepared,
    } = &cli.command
    {
        return print_json(&telegram::reconcile(
            tdlib,
            &cli.data_dir,
            receipt,
            *max_pages,
            *retry_failed,
            *resume_prepared,
            locale,
        )?);
    }
    if let Command::TelegramUpload {
        tdlib,
        chat,
        source,
        receipt,
    } = &cli.command
    {
        return print_json(&telegram::upload(
            tdlib,
            &cli.data_dir,
            *chat,
            source,
            receipt,
            locale,
        )?);
    }
    if let Command::TelegramMultipartUpload {
        tdlib,
        chat,
        source,
        receipt,
        remote_part_size,
    } = &cli.command
    {
        return print_json(&telegram::multipart_upload(
            tdlib,
            &cli.data_dir,
            *chat,
            source,
            receipt,
            *remote_part_size,
            locale,
        )?);
    }
    if let Command::TelegramMultipartDownload {
        tdlib,
        chat,
        message,
        sha256,
        destination,
    } = &cli.command
    {
        return print_json(&telegram::multipart_download(
            tdlib,
            &cli.data_dir,
            *chat,
            *message,
            sha256,
            destination,
            locale,
        )?);
    }
    if let Command::TelegramRange {
        tdlib,
        chat,
        message,
        sha256,
        content_sha256,
        multipart,
        encrypted,
        offset,
        length,
        output,
        key,
    } = &cli.command
    {
        let key = if *encrypted {
            Some(match key {
                Some(path) => crypto::master_key(path)?,
                None => encryption::unlock_from_env(&cli.data_dir)?
                    .ok_or_else(|| i18n::message("error.vault_material"))?,
            })
        } else {
            None
        };
        if output.exists() {
            return Err(i18n::message("error.conflict").into());
        }
        let result = telegram::remote_range(
            tdlib,
            &cli.data_dir,
            telegram::RemoteRangeRequest {
                chat: *chat,
                message_id: *message,
                sha256,
                content_sha256,
                multipart: *multipart,
                encrypted: *encrypted,
                key: key.as_ref(),
                offset: *offset,
                length: *length,
            },
            locale,
        )?;
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(output)?;
        file.write_all(&result.bytes)?;
        file.sync_all()?;
        return print_json(&json!({
            "status": "range",
            "output": output,
            "bytes_written": result.bytes.len(),
            "report": result.report
        }));
    }
    if let Command::TelegramDownload {
        tdlib,
        chat,
        message,
        sha256,
        destination,
    } = &cli.command
    {
        return print_json(&telegram::download(
            tdlib,
            &cli.data_dir,
            *chat,
            *message,
            sha256,
            destination,
            locale,
        )?);
    }
    if let Command::Network { action } = &cli.command {
        let config = match action {
            NetworkCommand::Set => {
                let config = network::parse_input(io::stdin().lock())?;
                config.save(&cli.data_dir)?;
                return print_json(&json!({"saved":true, "network":config.summary()}));
            }
            _ => network::Config::load(&cli.data_dir)?,
        };
        return match action {
            NetworkCommand::Show => print_json(&config.summary()),
            NetworkCommand::Check { tdlib, timeout } => {
                let timeout = std::time::Duration::from_secs(*timeout);
                let endpoint = config.endpoint_check(timeout);
                let telegram = if let Some(library) = tdlib {
                    if matches!(config.mode, network::Mode::Direct) {
                        json!({"status":"not_tested", "reason":"direct_mode"})
                    } else if endpoint["status"] == "reachable" {
                        telegram::check_proxy(
                            library,
                            &config,
                            endpoint["address"]
                                .as_str()
                                .ok_or_else(|| i18n::message("error.network_config"))?,
                            timeout,
                        )?
                    } else {
                        json!({"status":"not_tested", "reason":"proxy_endpoint_unavailable"})
                    }
                } else {
                    json!({"status":"not_tested", "reason":"tdlib_not_supplied"})
                };
                print_json(
                    &json!({"network":config.summary(), "proxy_endpoint":endpoint, "telegram":telegram,
                    "hint":locale.text("network.check_hint"), "media_transfer_tested":false, "update_download_tested":false}),
                )
            }
            NetworkCommand::Set => unreachable!("configuration was saved above"),
        };
    }
    if let Command::Login { tdlib, phone } = &cli.command {
        return print_json(&telegram::login(tdlib, &cli.data_dir, *phone, locale)?);
    }
    if let Command::TdlibCheck { tdlib } = &cli.command {
        return print_json(&tdlib::check_client(tdlib)?);
    }
    if let Command::EncryptionEnable { vault, chunk_size } = &cli.command {
        return print_json(&encryption::enable(&cli.data_dir, vault, *chunk_size)?);
    }
    if let Command::EncryptionDisable = &cli.command {
        return print_json(&encryption::disable(&cli.data_dir)?);
    }
    if let Command::EncryptionStatus = &cli.command {
        return print_json(&encryption::status(&cli.data_dir)?);
    }
    if let Command::EncryptionEncryptLocal = &cli.command {
        let mut engine = Engine::open(&cli.data_dir)?;
        return print_json(&engine.encrypt_local_storage()?);
    }
    if let Command::DiagnosticsExport { tdlib, output } = &cli.command {
        return print_json(&diagnostics::export(
            &cli.data_dir,
            tdlib.as_deref(),
            output,
        )?);
    }
    if let Command::LogsTail { limit } = &cli.command {
        return print_json(&json!({
            "entries": activity_log::tail(&cli.data_dir, *limit as usize)?,
            "contains_credentials": false
        }));
    }
    if let Command::LogsExport { limit, output } = &cli.command {
        return print_json(&activity_log::export(
            &cli.data_dir,
            output,
            *limit as usize,
        )?);
    }
    if let Command::ReleaseKeygen {
        private_key,
        public_key,
    } = &cli.command
    {
        return print_json(&release::keygen(private_key, public_key)?);
    }
    if let Command::ReleaseManifest {
        version,
        channel,
        notes,
        platform,
        base_url,
        artifacts,
        private_key,
        output,
    } = &cli.command
    {
        let specs = artifacts
            .iter()
            .map(|value| release::parse_artifact_spec(value))
            .collect::<Result<Vec<_>, _>>()?;
        let manifest = release::create_signed_manifest(
            version,
            channel,
            notes,
            platform,
            base_url.as_deref(),
            &specs,
            private_key,
            None,
        )?;
        release::save_manifest(output, &manifest)?;
        return print_json(&json!({
            "status": "signed",
            "output": output,
            "version": manifest.payload.version,
            "channel": manifest.payload.channel,
            "published_at": manifest.payload.published_at,
            "artifacts": manifest.payload.artifacts,
            "signature": manifest.signature
        }));
    }
    if let Command::UpdateCheck {
        manifest,
        public_key,
        current_version,
        artifact_dir,
    } = &cli.command
    {
        return print_json(&release::check(
            manifest,
            public_key,
            current_version,
            artifact_dir.as_deref(),
        )?);
    }
    if let Command::UpdateFetch {
        manifest,
        public_key,
        destination,
        kind,
        version,
        current_version,
    } = &cli.command
    {
        return print_json(&release::fetch_artifact(
            manifest,
            public_key,
            destination,
            Some(kind),
            version.as_deref(),
            current_version.as_deref(),
        )?);
    }
    if let Command::UpdateInstall {
        manifest,
        public_key,
        destination,
        kind,
        version,
        current_version,
        silent,
        no_launch,
    } = &cli.command
    {
        return print_json(&release::install_update(
            manifest,
            public_key,
            current_version,
            destination,
            Some(kind),
            version.as_deref(),
            !*no_launch,
            *silent,
        )?);
    }
    if let Command::Doctor { tdlib } = cli.command {
        let winfsp = std::env::var_os("ProgramFiles(x86)")
            .map(PathBuf::from)
            .map(|root| root.join("WinFsp/bin/winfsp-x64.dll"))
            .is_some_and(|path| path.is_file());
        let telegram = match tdlib {
            Some(path) => tdlib::probe(&path)?,
            None => {
                json!({"status": "not_probed", "hint": locale.text("doctor.hint")})
            }
        };
        return print_json(&json!({
            "version": env!("CARGO_PKG_VERSION"),
            "language": locale.tag(),
            "platform": std::env::consts::OS,
            "architecture": std::env::consts::ARCH,
            "sqlite": rusqlite::version(),
            "backend": "local-development",
            "telegram": telegram,
            "winfsp_x64_dll_detected": winfsp,
            "mount_implemented": cfg!(all(windows, target_arch = "x86_64", feature = "mount"))
        }));
    }
    let mut engine = Engine::open(&cli.data_dir)?;
    match cli.command {
        #[cfg(all(windows, target_arch = "x86_64", feature = "mount"))]
        Command::Mount { mountpoint } => mount::serve(engine, &mountpoint, locale),
        Command::Init => print_json(
            &json!({"backend": "local-development", "data_dir": cli.data_dir, "initialized": true}),
        ),
        Command::Enqueue {
            source,
            path,
            chunk_size,
        } => print_transfer(&engine.enqueue(&source, &path, chunk_size)?, locale),
        Command::Run { task, max_chunks } => print_transfer(&engine.run(task, max_chunks)?, locale),
        Command::Tasks => print_transfer(&engine.tasks()?, locale),
        Command::Cancel { task } => print_transfer(&engine.cancel(task)?, locale),
        Command::List => print_json(&engine.files()?),
        Command::Workspace => print_json(&engine.workspace()?),
        Command::Maintain => print_json(&cache::maintain_all(&cli.data_dir, &mut engine)?),
        Command::ContentBackupExport { output } => {
            print_json(&engine.export_content_backup(&output)?)
        }
        Command::ContentBackupCoverage => print_json(&engine.content_backup_coverage()?),
        Command::ContentBackupRestore { directory } => {
            print_json(&engine.restore_content_backup(&directory)?)
        }
        Command::SyncSnapshotExport { output } => {
            print_json(&engine.export_sync_snapshot(&output)?)
        }
        Command::SyncSnapshotImport { source, local_root } => print_json(
            &engine.import_sync_snapshot_with_local_root(&source, local_root.as_deref())?,
        ),
        Command::SyncVectorShow { profile } => {
            let local_replica_id = engine.sync_replica_id()?;
            let profiles = match profile {
                Some(id) => vec![engine.sync_profile(id)?],
                None => engine.sync_profiles()?,
            };
            let entries = profiles
                .into_iter()
                .map(|profile| {
                    Ok(json!({
                        "id": profile.id,
                        "name": profile.name,
                        "vector": engine.sync_version_vector(profile.id)?,
                    }))
                })
                .collect::<Result<Vec<_>, tele_drive_core::Error>>()?;
            print_json(&json!({
                "local_replica_id": local_replica_id,
                "profiles": entries
            }))
        }
        Command::SyncSnapshotPublish {
            tdlib,
            chat,
            receipt,
            snapshot,
        } => {
            return print_json(&sync::snapshot_publish(
                &tdlib,
                &cli.data_dir,
                chat,
                &snapshot,
                &receipt,
                locale,
            )?);
        }
        Command::SyncSnapshotFetch {
            tdlib,
            receipt,
            output,
        } => {
            return print_json(&sync::snapshot_fetch(
                &tdlib,
                &cli.data_dir,
                &receipt,
                &output,
                locale,
            )?);
        }
        Command::HistoryPrune { keep } => {
            print_json(&json!({"removed": engine.prune_remote_history(keep)?}))
        }
        Command::SyncEventsPrune { keep } => {
            print_json(&json!({"removed": engine.prune_sync_events(keep)?}))
        }
        Command::MigrationExport {
            output,
            source_account,
            target_account,
            path,
            source_space,
            target_space,
        } => {
            let path = match path.as_str() {
                "same-group" | "same_group_takeover" => {
                    tele_drive_core::MigrationPath::SameGroupTakeover
                }
                "server-copy" | "server_side_copy" => {
                    tele_drive_core::MigrationPath::ServerSideCopy
                }
                "download-reupload" | "download_reupload" => {
                    tele_drive_core::MigrationPath::DownloadReupload
                }
                _ => return Err(i18n::message("error.invalid").into()),
            };
            let source_space_id = source_space
                .as_deref()
                .map(migration::space_identity)
                .transpose()?
                .map(|(operation_id, _)| operation_id);
            let target_space_id = target_space
                .as_deref()
                .map(migration::space_identity)
                .transpose()?
                .map(|(operation_id, _)| operation_id);
            print_json(&engine.export_migration_bundle_with_options(
                &output,
                &source_account,
                &target_account,
                &tele_drive_core::backup::MigrationBundleOptions {
                    path,
                    source_space_id,
                    target_space_id,
                },
            )?)
        }
        Command::MigrationImport { directory } => {
            print_json(&engine.restore_migration_bundle(&directory)?)
        }
        Command::ImportedList => print_json(&engine.imported_files()?),
        Command::ImportedRelink {
            id,
            chat,
            message,
            file_id,
        } => print_json(&engine.relink_import(id, chat, message, file_id)?),
        Command::Trash => print_json(&engine.trash()?),
        Command::RestoreTrash { id, destination } => {
            print_json(&engine.restore_trash(id, destination.as_deref())?)
        }
        Command::EmptyTrash { id } => print_json(&json!({"removed": engine.empty_trash(id)?})),
        Command::Mkdir { path } => print_json(&engine.create_directory(&path)?),
        Command::Directories => print_json(&engine.directories()?),
        Command::MoveDirectory {
            source,
            destination,
        } => print_json(&engine.rename_directory(&source, &destination)?),
        Command::Get { path, destination } => print_json(&engine.export(&path, &destination)?),
        Command::Rename {
            source,
            destination,
        } => print_json(&engine.rename(&source, &destination)?),
        Command::RemotePlan {
            path,
            operation,
            remote_part_size,
            materialize_dir,
        } => {
            let manifest = engine.remote_manifest(&path, operation, remote_part_size)?;
            if let Some(directory) = materialize_dir {
                std::fs::create_dir_all(&directory)?;
                let mut parts = Vec::new();
                for part in &manifest.parts {
                    let target = directory.join(format!("part-{:06}.bin", part.ordinal));
                    engine.write_remote_part(&path, &manifest, part.ordinal, &target)?;
                    parts.push(target);
                }
                print_json(&json!({"manifest": manifest, "materialized_parts": parts}))
            } else {
                print_json(&manifest)
            }
        }
        Command::Read {
            path,
            offset,
            length,
            output,
        } => {
            let bytes = engine.read_range(&path, offset, length)?;
            match output {
                Some(path) => {
                    let mut file = OpenOptions::new().write(true).create_new(true).open(path)?;
                    file.write_all(&bytes)?;
                    file.sync_all()?;
                }
                None => io::stdout().lock().write_all(&bytes)?,
            }
            Ok(())
        }
        Command::EncryptionEnable { .. }
        | Command::EncryptionDisable
        | Command::EncryptionStatus
        | Command::EncryptionEncryptLocal
        | Command::DiagnosticsExport { .. }
        | Command::LogsTail { .. }
        | Command::LogsExport { .. }
        | Command::ReleaseKeygen { .. }
        | Command::ReleaseManifest { .. }
        | Command::UpdateCheck { .. }
        | Command::UpdateFetch { .. }
        | Command::UpdateInstall { .. }
        | Command::Doctor { .. }
        | Command::TelegramForumInspect { .. }
        | Command::TelegramImport { .. }
        | Command::ImportedDownload { .. }
        | Command::TelegramSpaceInit { .. }
        | Command::TelegramSpaceTakeover { .. }
        | Command::TelegramCopyMessage { .. }
        | Command::TelegramCopyMultipart { .. }
        | Command::MigrationPlan { .. }
        | Command::MigrationJobs
        | Command::MigrationStatus { .. }
        | Command::MigrationApply { .. }
        | Command::MigrationExportEncrypted { .. }
        | Command::MigrationImportEncrypted { .. }
        | Command::MigrationApplyEncrypted { .. }
        | Command::BackupAudit { .. }
        | Command::BackupAuditScheduleSet { .. }
        | Command::BackupAuditScheduleList
        | Command::BackupAuditScheduleRemove { .. }
        | Command::BackupAuditRun { .. }
        | Command::BackupAuditRunDue { .. }
        | Command::BackupAuditHistory { .. }
        | Command::SyncSnapshotDiscover { .. }
        | Command::SyncSnapshotPull { .. }
        | Command::SyncSnapshotWatchSet { .. }
        | Command::SyncSnapshotWatchList
        | Command::SyncSnapshotWatchRemove { .. }
        | Command::SyncSnapshotWatchRun { .. }
        | Command::SyncSnapshotWatchRunDue { .. }
        | Command::TelegramSpaceTopic { .. }
        | Command::TelegramSpaceUpload { .. }
        | Command::TelegramSpaceMultipartUpload { .. }
        | Command::RecoveryExport { .. }
        | Command::RecoveryInspect { .. }
        | Command::RecoveryRestore { .. }
        | Command::CatalogueAdd { .. }
        | Command::CatalogueList { .. }
        | Command::CatalogueExport { .. }
        | Command::CataloguePublish { .. }
        | Command::CatalogueFetch { .. }
        | Command::TelegramStore(..)
        | Command::CatalogueMove { .. }
        | Command::CatalogueDirectories { .. }
        | Command::Cache { .. }
        | Command::AccountState
        | Command::CatalogueDiscover { .. }
        | Command::CatalogueImportLocal { .. }
        | Command::CatalogueExportLocal { .. }
        | Command::CachePolicy { .. }
        | Command::SyncProfileSet { .. }
        | Command::SyncProfiles
        | Command::SyncProfileRemove { .. }
        | Command::SyncPlan { .. }
        | Command::SyncRun { .. }
        | Command::SyncRunDue { .. }
        | Command::SyncRuns { .. }
        | Command::CryptoInit { .. }
        | Command::CryptoExport { .. }
        | Command::CryptoChangePassphrase { .. }
        | Command::CryptoEncrypt { .. }
        | Command::CryptoDecrypt { .. }
        | Command::CryptoReencrypt { .. }
        | Command::CryptoReencryptDirectory { .. }
        | Command::CryptoRange { .. }
        | Command::ContentBackupVerify { .. }
        | Command::ContentBackupExportEncrypted { .. }
        | Command::ContentBackupVerifyEncrypted { .. }
        | Command::ContentBackupRestoreEncrypted { .. }
        | Command::TdlibCheck { .. }
        | Command::Login { .. }
        | Command::TelegramUpload { .. }
        | Command::TelegramMultipartUpload { .. }
        | Command::TelegramMultipartDownload { .. }
        | Command::TelegramReconcile { .. }
        | Command::TelegramRange { .. }
        | Command::TelegramDownload { .. }
        | Command::Network { .. } => {
            unreachable!("diagnostics are handled before opening a repository")
        }
    }
}
