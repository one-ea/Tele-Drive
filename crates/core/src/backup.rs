//! Independent content backup and verification for M4.
//!
//! The backup contains actual file bytes for the effective local content
//! (staging overlay preferred over immutable completed files), plus empty
//! directories. Remote references that have no local content are reported as
//! outside the backup boundary instead of being silently claimed recoverable.

use super::*;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::time::{SystemTime, UNIX_EPOCH};

/// Format marker for content backup manifests.
pub const CONTENT_BACKUP_FORMAT: &str = "tele-drive-content-backup";
/// Content backup manifest version.
pub const CONTENT_BACKUP_VERSION: u32 = 1;
/// Encrypted content backup manifest format marker.
pub const ENCRYPTED_CONTENT_BACKUP_FORMAT: &str = "tele-drive-encrypted-content-backup";
/// Encrypted content backup manifest version.
pub const ENCRYPTED_CONTENT_BACKUP_VERSION: u32 = 1;

/// One file copied into an independent content backup.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ContentBackupFile {
    /// Canonical virtual path.
    pub path: String,
    /// Backup-relative file name under `files/`.
    pub backup_name: String,
    /// Byte length.
    pub size: u64,
    /// Whole-file SHA-256.
    pub sha256: String,
    /// Effective source: `completed` or `staged`.
    pub source: String,
}

/// Portable manifest for an independent content backup.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ContentBackupManifest {
    /// Stable format marker.
    pub format: String,
    /// Manifest version.
    pub version: u32,
    /// Creation time in Unix seconds.
    pub created_at: u64,
    /// Backed-up files.
    pub files: Vec<ContentBackupFile>,
    /// Empty or existing directory paths preserved by the backup.
    pub directories: Vec<String>,
    /// Remote references that have no local content and are outside the backup.
    pub remote_only: Vec<String>,
}

/// One encrypted file entry in an independent content backup.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EncryptedContentBackupFile {
    /// Canonical virtual path.
    pub path: String,
    /// Backup-relative encrypted file name under `files/`.
    pub backup_name: String,
    /// Plaintext byte length.
    pub size: u64,
    /// Plaintext whole-file SHA-256.
    pub sha256: String,
    /// Complete ciphertext byte length.
    pub ciphertext_size: u64,
    /// Effective source: `completed` or `staged`.
    pub source: String,
}

/// Portable manifest for an encrypted independent content backup.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EncryptedContentBackupManifest {
    /// Stable format marker.
    pub format: String,
    /// Manifest version.
    pub version: u32,
    /// Creation time in Unix seconds.
    pub created_at: u64,
    /// Plaintext chunk size used by the authenticated encryption format.
    pub chunk_size: u32,
    /// Encrypted files.
    pub files: Vec<EncryptedContentBackupFile>,
    /// Directories preserved by the backup.
    pub directories: Vec<String>,
    /// Remote-only references outside local content backup coverage.
    pub remote_only: Vec<String>,
}

/// Coverage boundary for independent content recovery.
#[derive(Debug, Clone, Serialize)]
pub struct BackupCoverage {
    /// Number of effective local files (staged overlay preferred).
    pub local_files: u64,
    /// Total effective local content bytes.
    pub local_bytes: u64,
    /// Number of local directories preserved.
    pub directories: u64,
    /// Total latest remote references observed.
    pub remote_references: u64,
    /// Remote references that also have local effective content.
    pub remote_covered: u64,
    /// Remote references with no local content (not recoverable from backup alone).
    pub remote_only: u64,
    /// Paths of remote-only references.
    pub remote_only_paths: Vec<String>,
    /// Coverage ratio in basis points (10_000 = 100%). With no remote
    /// references the local backup is considered complete (10_000).
    pub coverage_basis_points: u32,
}

/// Result of exporting an independent content backup.
#[derive(Debug, Clone, Serialize)]
pub struct ContentBackupReport {
    /// Backup directory.
    pub directory: String,
    /// Number of files backed up.
    pub files: u64,
    /// Total bytes backed up.
    pub bytes: u64,
    /// Remote-only references not covered by local content.
    pub remote_only_references: u64,
    /// Total latest remote references observed.
    pub total_remote_references: u64,
    /// Recovery coverage boundary before or during export.
    pub coverage: BackupCoverage,
}

/// Result of verifying an independent content backup.
#[derive(Debug, Clone, Serialize)]
pub struct ContentBackupVerification {
    /// Whether every backed-up file matches its manifest.
    pub valid: bool,
    /// Number of files checked.
    pub files: u64,
    /// Total bytes checked.
    pub bytes: u64,
    /// Files whose content or size does not match.
    pub mismatches: Vec<String>,
    /// Files missing from the backup.
    pub missing: Vec<String>,
    /// Remote-only references recorded in the manifest.
    pub remote_only_references: u64,
}

fn default_migration_path() -> MigrationPath {
    MigrationPath::DownloadReupload
}

/// Migration bundle metadata accompanying an independent content backup.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MigrationManifest {
    /// Stable format marker.
    pub format: String,
    /// Migration format version.
    pub version: u32,
    /// Source Telegram account identifier.
    pub source_account_id: String,
    /// Intended target Telegram account identifier.
    pub target_account_id: String,
    /// Selected migration path.
    #[serde(default = "default_migration_path")]
    pub path: MigrationPath,
    /// Stable source space identifier, if known.
    #[serde(default)]
    pub source_space_id: Option<String>,
    /// Stable target space identifier, if known.
    #[serde(default)]
    pub target_space_id: Option<String>,
    /// Whether file payloads are encrypted with an authenticated vault key.
    #[serde(default)]
    pub encrypted: bool,
    /// Creation time in Unix seconds.
    pub created_at: u64,
}

/// Optional metadata for a migration bundle.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MigrationBundleOptions {
    /// Selected migration path.
    pub path: MigrationPath,
    /// Stable source space identifier, if known.
    pub source_space_id: Option<String>,
    /// Stable target space identifier, if known.
    pub target_space_id: Option<String>,
}

impl Default for MigrationBundleOptions {
    fn default() -> Self {
        Self {
            path: MigrationPath::DownloadReupload,
            source_space_id: None,
            target_space_id: None,
        }
    }
}

/// Result of exporting a migration bundle.
#[derive(Debug, Clone, Serialize)]
pub struct MigrationExportReport {
    /// Content backup report.
    pub backup: ContentBackupReport,
    /// Source account identifier.
    pub source_account_id: String,
    /// Intended target account identifier.
    pub target_account_id: String,
    /// Selected migration path.
    pub path: MigrationPath,
    /// Stable source space identifier, if known.
    pub source_space_id: Option<String>,
    /// Stable target space identifier, if known.
    pub target_space_id: Option<String>,
    /// Whether file payloads are encrypted.
    pub encrypted: bool,
    /// Migration manifest path.
    pub manifest: String,
}

/// Result of importing a migration bundle into the local repository.
#[derive(Debug, Clone, Serialize)]
pub struct MigrationRestoreReport {
    /// Source account identifier.
    pub source_account_id: String,
    /// Intended target account identifier.
    pub target_account_id: String,
    /// Selected migration path.
    pub path: MigrationPath,
    /// Stable source space identifier, if known.
    pub source_space_id: Option<String>,
    /// Stable target space identifier, if known.
    pub target_space_id: Option<String>,
    /// Whether file payloads were encrypted.
    pub encrypted: bool,
    /// Restored content report.
    pub restore: ContentRestoreReport,
}

/// Result of restoring an independent content backup into a repository.
#[derive(Debug, Clone, Serialize)]
pub struct ContentRestoreReport {
    /// Files restored into the repository catalogue.
    pub restored: u64,
    /// Existing identical files skipped.
    pub skipped_existing: u64,
    /// Bytes restored.
    pub bytes: u64,
    /// Restored file paths.
    pub files: Vec<String>,
}

fn valid_sha256(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn now_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

fn hash_file(path: &Path) -> Result<(u64, String)> {
    let mut file = File::open(path)?;
    hash_reader(&mut file)
}

fn safe_backup_name(name: &str) -> bool {
    name.starts_with("files/")
        && name.len() > 6
        && !name.contains("..")
        && !name.contains('\\')
        && name.chars().all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '/' | '.' | '_' | '-')
        })
}

fn manifest_path(directory: &Path) -> PathBuf {
    directory.join("manifest.json")
}

/// Load and validate an independent content backup manifest without opening
/// the source repository. Used by migration/apply workflows to resume per file.
pub fn load_content_backup_manifest(directory: &Path) -> Result<ContentBackupManifest> {
    load_manifest(directory)
}

/// Load and validate an encrypted independent content backup manifest without
/// decrypting file payloads.
pub fn load_encrypted_content_backup_manifest(
    directory: &Path,
) -> Result<EncryptedContentBackupManifest> {
    load_encrypted_manifest(directory)
}

fn load_manifest(directory: &Path) -> Result<ContentBackupManifest> {
    let bytes = fs::read(manifest_path(directory))?;
    let manifest: ContentBackupManifest = serde_json::from_slice(&bytes)
        .map_err(|_| Error::Integrity("invalid content backup manifest".into()))?;
    if manifest.format != CONTENT_BACKUP_FORMAT || manifest.version != CONTENT_BACKUP_VERSION {
        return Err(Error::Integrity(
            "unsupported content backup manifest".into(),
        ));
    }
    let mut paths = BTreeSet::new();
    for file in &manifest.files {
        if normalize_path(&file.path)? != file.path
            || !safe_backup_name(&file.backup_name)
            || !paths.insert(file.path.to_lowercase())
            || !valid_sha256(&file.sha256)
        {
            return Err(Error::Integrity("invalid content backup entry".into()));
        }
    }
    for directory in &manifest.directories {
        if normalize_path(directory)? != *directory {
            return Err(Error::Integrity("invalid content backup directory".into()));
        }
    }
    Ok(manifest)
}

fn load_migration_manifest(directory: &Path) -> Result<MigrationManifest> {
    let manifest_bytes = fs::read(directory.join("migration.json"))?;
    let manifest: MigrationManifest = serde_json::from_slice(&manifest_bytes)
        .map_err(|_| Error::Integrity("invalid migration manifest".into()))?;
    if manifest.format != "tele-drive-migration"
        || manifest.version != 1
        || manifest.source_account_id.trim().is_empty()
        || manifest.target_account_id.trim().is_empty()
        || manifest.source_account_id == manifest.target_account_id
    {
        return Err(Error::Integrity("invalid migration manifest".into()));
    }
    Ok(manifest)
}

fn write_migration_manifest(destination: &Path, manifest: &MigrationManifest) -> Result<PathBuf> {
    let bytes = serde_json::to_vec_pretty(manifest)
        .map_err(|_| Error::Integrity("unable to serialize migration manifest".into()))?;
    let path = destination.join("migration.json");
    let result = (|| -> Result<()> {
        let mut file = File::create(&path)?;
        file.write_all(&bytes)?;
        file.sync_all()?;
        Ok(())
    })();
    if let Err(error) = result {
        let _ = fs::remove_dir_all(destination);
        return Err(error);
    }
    Ok(path)
}

fn load_encrypted_manifest(directory: &Path) -> Result<EncryptedContentBackupManifest> {
    let bytes = fs::read(manifest_path(directory))?;
    let manifest: EncryptedContentBackupManifest = serde_json::from_slice(&bytes)
        .map_err(|_| Error::Integrity("invalid encrypted content backup manifest".into()))?;
    if manifest.format != ENCRYPTED_CONTENT_BACKUP_FORMAT
        || manifest.version != ENCRYPTED_CONTENT_BACKUP_VERSION
        || manifest.chunk_size == 0
        || manifest.chunk_size > MAX_CHUNK_SIZE
    {
        return Err(Error::Integrity(
            "unsupported encrypted content backup manifest".into(),
        ));
    }
    let mut paths = BTreeSet::new();
    for file in &manifest.files {
        if normalize_path(&file.path)? != file.path
            || !safe_backup_name(&file.backup_name)
            || !paths.insert(file.path.to_lowercase())
            || !valid_sha256(&file.sha256)
            || file.ciphertext_size == 0
            || !matches!(file.source.as_str(), "completed" | "staged")
        {
            return Err(Error::Integrity(
                "invalid encrypted content backup entry".into(),
            ));
        }
    }
    for directory in &manifest.directories {
        if normalize_path(directory)? != *directory {
            return Err(Error::Integrity(
                "invalid encrypted content backup directory".into(),
            ));
        }
    }
    for path in &manifest.remote_only {
        if normalize_path(path)? != *path {
            return Err(Error::Integrity(
                "invalid encrypted content backup remote boundary".into(),
            ));
        }
    }
    Ok(manifest)
}

/// Verify an encrypted independent content backup with a vault master key.
pub fn verify_encrypted_content_backup(
    directory: &Path,
    key: &[u8; 32],
) -> Result<ContentBackupVerification> {
    let manifest = load_encrypted_manifest(directory)?;
    let mut mismatches = Vec::new();
    let mut missing = Vec::new();
    let mut bytes = 0_u64;
    let temporary = tempfile::tempdir()?;
    for (index, file) in manifest.files.iter().enumerate() {
        let path = directory.join(&file.backup_name);
        match fs::metadata(&path) {
            Ok(_) => {
                let plain = temporary.path().join(format!("verify-{index}.bin"));
                match crate::crypto::decrypt_file(key, &path, &plain) {
                    Ok(size) => {
                        let (actual_size, actual_sha) = hash_file(&plain)?;
                        bytes = bytes.saturating_add(actual_size);
                        if size != file.size
                            || actual_size != file.size
                            || !actual_sha.eq_ignore_ascii_case(&file.sha256)
                        {
                            mismatches.push(file.path.clone());
                        }
                    }
                    Err(_) => mismatches.push(file.path.clone()),
                }
                let _ = fs::remove_file(&plain);
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                missing.push(file.path.clone());
            }
            Err(error) => return Err(error.into()),
        }
    }
    Ok(ContentBackupVerification {
        valid: mismatches.is_empty() && missing.is_empty(),
        files: manifest.files.len() as u64,
        bytes,
        mismatches,
        missing,
        remote_only_references: manifest.remote_only.len() as u64,
    })
}

/// Verify an independent content backup without opening a repository.
pub fn verify_content_backup(directory: &Path) -> Result<ContentBackupVerification> {
    let manifest = load_manifest(directory)?;
    let mut mismatches = Vec::new();
    let mut missing = Vec::new();
    let mut bytes = 0_u64;
    for file in &manifest.files {
        let path = directory.join(&file.backup_name);
        match hash_file(&path) {
            Ok((size, sha256)) => {
                bytes = bytes.saturating_add(size);
                if size != file.size || !sha256.eq_ignore_ascii_case(&file.sha256) {
                    mismatches.push(file.path.clone());
                }
            }
            Err(Error::Io(error)) if error.kind() == std::io::ErrorKind::NotFound => {
                missing.push(file.path.clone());
            }
            Err(error) => return Err(error),
        }
    }
    Ok(ContentBackupVerification {
        valid: mismatches.is_empty() && missing.is_empty(),
        files: manifest.files.len() as u64,
        bytes,
        mismatches,
        missing,
        remote_only_references: manifest.remote_only.len() as u64,
    })
}

fn coverage_basis_points(covered: u64, total: u64) -> u32 {
    if total == 0 {
        10_000
    } else {
        ((u128::from(covered) * 10_000) / u128::from(total)) as u32
    }
}

/// Compute structured alerts for a joint backup coverage and second-admin audit.
pub fn audit_alerts(
    coverage: &BackupCoverage,
    second_admin_checked: bool,
    can_manage_space: Option<bool>,
) -> Vec<BackupAuditAlert> {
    let mut alerts = Vec::new();
    if coverage.remote_only > 0 {
        alerts.push(BackupAuditAlert {
            code: "remote_only_content".into(),
            severity: "warning".into(),
            message: format!(
                "{} remote reference(s) have no local content and are outside independent backup coverage",
                coverage.remote_only
            ),
        });
    } else if coverage.coverage_basis_points < 10_000 {
        alerts.push(BackupAuditAlert {
            code: "coverage_incomplete".into(),
            severity: "warning".into(),
            message: format!(
                "backup coverage is {}.{:02}% of remote references",
                coverage.coverage_basis_points / 100,
                coverage.coverage_basis_points % 100
            ),
        });
    }
    if second_admin_checked && can_manage_space != Some(true) {
        alerts.push(BackupAuditAlert {
            code: "second_administrator_not_manager".into(),
            severity: "critical".into(),
            message: "second administrator lacks topic management rights or the check did not confirm them"
                .into(),
        });
    }
    alerts
}

impl Engine {
    /// Report how much of the local catalogue and remote reference boundary is
    /// covered by effective local content without writing a backup.
    pub fn content_backup_coverage(&self) -> Result<BackupCoverage> {
        let staged: BTreeMap<String, StagedFile> = self
            .workspace()?
            .into_iter()
            .map(|entry| (entry.path.to_lowercase(), entry))
            .collect();
        let completed: BTreeMap<String, FileEntry> = self
            .files()?
            .into_iter()
            .map(|entry| (entry.path.to_lowercase(), entry))
            .collect();
        let mut keys: BTreeSet<String> = BTreeSet::new();
        keys.extend(staged.keys().cloned());
        keys.extend(completed.keys().cloned());
        let local_bytes = keys.iter().fold(0_u64, |total, key| {
            let size = staged
                .get(key)
                .map(|entry| entry.size)
                .or_else(|| completed.get(key).map(|entry| entry.size))
                .unwrap_or(0);
            total.saturating_add(size)
        });
        let remote_versions = self.latest_remote_versions()?;
        let remote_only_paths: Vec<String> = remote_versions
            .iter()
            .filter(|version| !keys.contains(&comparison_key(&version.path)))
            .map(|version| version.path.clone())
            .collect();
        let remote_references = remote_versions.len() as u64;
        let remote_only = remote_only_paths.len() as u64;
        let remote_covered = remote_references.saturating_sub(remote_only);
        Ok(BackupCoverage {
            local_files: keys.len() as u64,
            local_bytes,
            directories: self.directories()?.len() as u64,
            remote_references,
            remote_covered,
            remote_only,
            remote_only_paths,
            coverage_basis_points: coverage_basis_points(remote_covered, remote_references),
        })
    }

    /// Export actual local content into an independent backup directory.
    ///
    /// Staging overlays are preferred over immutable completed files. Remote
    /// references without local content are listed in `remote_only` and are
    /// outside the backup boundary.
    pub fn export_content_backup(&mut self, destination: &Path) -> Result<ContentBackupReport> {
        if destination.exists() {
            return Err(Error::Conflict(destination.display().to_string()));
        }
        let parent = destination
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        fs::create_dir_all(parent)?;
        fs::create_dir(destination).map_err(|error| {
            if error.kind() == std::io::ErrorKind::AlreadyExists {
                Error::Conflict(destination.display().to_string())
            } else {
                Error::Io(error)
            }
        })?;
        let result = (|| -> Result<ContentBackupReport> {
            let files_directory = destination.join("files");
            fs::create_dir_all(&files_directory)?;
            let staged: BTreeMap<String, StagedFile> = self
                .workspace()?
                .into_iter()
                .map(|entry| (entry.path.to_lowercase(), entry))
                .collect();
            let completed: BTreeMap<String, FileEntry> = self
                .files()?
                .into_iter()
                .map(|entry| (entry.path.to_lowercase(), entry))
                .collect();
            let mut keys: BTreeSet<String> = BTreeSet::new();
            keys.extend(staged.keys().cloned());
            keys.extend(completed.keys().cloned());
            let mut manifest_files = Vec::new();
            let mut backed_up_keys = BTreeSet::new();
            let mut bytes = 0_u64;
            for (index, key) in keys.into_iter().enumerate() {
                let backup_name = format!("files/{index:06}.bin");
                let output_path = destination.join(&backup_name);
                if let Some(entry) = staged.get(&key) {
                    let mut output = File::create(&output_path)?;
                    let (size, sha256) = self.copy_staging_to(entry.id, &mut output)?;
                    output.sync_all()?;
                    manifest_files.push(ContentBackupFile {
                        path: entry.path.clone(),
                        backup_name,
                        size,
                        sha256,
                        source: "staged".into(),
                    });
                    bytes = bytes.saturating_add(size);
                    backed_up_keys.insert(comparison_key(&entry.path));
                } else if let Some(entry) = completed.get(&key) {
                    let mut output = File::create(&output_path)?;
                    let mut hasher = Sha256::new();
                    let mut size = 0_u64;
                    self.visit_chunks(entry, 0, entry.size, |chunk| {
                        output.write_all(chunk)?;
                        hasher.update(chunk);
                        size += chunk.len() as u64;
                        Ok(())
                    })?;
                    output.sync_all()?;
                    let sha256 = hex(&hasher.finalize());
                    if size != entry.size || !sha256.eq_ignore_ascii_case(&entry.sha256) {
                        return Err(Error::Integrity(
                            "completed file content does not match its digest".into(),
                        ));
                    }
                    manifest_files.push(ContentBackupFile {
                        path: entry.path.clone(),
                        backup_name,
                        size,
                        sha256,
                        source: "completed".into(),
                    });
                    bytes = bytes.saturating_add(size);
                    backed_up_keys.insert(comparison_key(&entry.path));
                }
            }
            let directories: Vec<String> = self
                .directories()?
                .into_iter()
                .map(|entry| entry.path)
                .collect();
            let remote_versions = self.latest_remote_versions()?;
            let total_remote_references = remote_versions.len() as u64;
            let remote_only: Vec<String> = remote_versions
                .iter()
                .filter(|version| !backed_up_keys.contains(&comparison_key(&version.path)))
                .map(|version| version.path.clone())
                .collect();
            let remote_covered = total_remote_references.saturating_sub(remote_only.len() as u64);
            let coverage = BackupCoverage {
                local_files: manifest_files.len() as u64,
                local_bytes: bytes,
                directories: directories.len() as u64,
                remote_references: total_remote_references,
                remote_covered,
                remote_only: remote_only.len() as u64,
                remote_only_paths: remote_only.clone(),
                coverage_basis_points: coverage_basis_points(
                    remote_covered,
                    total_remote_references,
                ),
            };
            let manifest = ContentBackupManifest {
                format: CONTENT_BACKUP_FORMAT.into(),
                version: CONTENT_BACKUP_VERSION,
                created_at: now_seconds(),
                files: manifest_files,
                directories,
                remote_only: remote_only.clone(),
            };
            let bytes_manifest = serde_json::to_vec_pretty(&manifest)
                .map_err(|_| Error::Integrity("unable to serialize backup manifest".into()))?;
            let mut manifest_file = File::create(manifest_path(destination))?;
            manifest_file.write_all(&bytes_manifest)?;
            manifest_file.sync_all()?;
            Ok(ContentBackupReport {
                directory: destination.display().to_string(),
                files: manifest.files.len() as u64,
                bytes,
                remote_only_references: remote_only.len() as u64,
                total_remote_references,
                coverage,
            })
        })();
        if result.is_err() {
            let _ = fs::remove_dir_all(destination);
        }
        result
    }

    /// Export effective local content as an authenticated-encrypted independent
    /// backup. Each file is encrypted with chunked XChaCha20-Poly1305 and the
    /// manifest stores only plaintext digests/sizes and ciphertext sizes.
    pub fn export_encrypted_content_backup(
        &mut self,
        destination: &Path,
        key: &[u8; 32],
        chunk_size: usize,
    ) -> Result<ContentBackupReport> {
        if chunk_size == 0 || chunk_size > MAX_CHUNK_SIZE as usize {
            return Err(Error::Invalid("invalid encryption chunk size".into()));
        }
        if destination.exists() {
            return Err(Error::Conflict(destination.display().to_string()));
        }
        let parent = destination
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        fs::create_dir_all(parent)?;
        fs::create_dir(destination).map_err(|error| {
            if error.kind() == std::io::ErrorKind::AlreadyExists {
                Error::Conflict(destination.display().to_string())
            } else {
                Error::Io(error)
            }
        })?;
        let result = (|| -> Result<ContentBackupReport> {
            let files_directory = destination.join("files");
            fs::create_dir_all(&files_directory)?;
            let staged: BTreeMap<String, StagedFile> = self
                .workspace()?
                .into_iter()
                .map(|entry| (entry.path.to_lowercase(), entry))
                .collect();
            let completed: BTreeMap<String, FileEntry> = self
                .files()?
                .into_iter()
                .map(|entry| (entry.path.to_lowercase(), entry))
                .collect();
            let mut keys: BTreeSet<String> = BTreeSet::new();
            keys.extend(staged.keys().cloned());
            keys.extend(completed.keys().cloned());
            let mut manifest_files = Vec::new();
            let mut backed_up_keys = BTreeSet::new();
            let mut bytes = 0_u64;
            for (index, key_name) in keys.into_iter().enumerate() {
                let backup_name = format!("files/{index:06}.bin");
                let output_path = destination.join(&backup_name);
                let (path, source, plain_size, plain_sha, ciphertext_size) = if let Some(entry) =
                    staged.get(&key_name)
                {
                    let temporary = tempfile::tempdir()?;
                    let source_path = temporary.path().join("staged-plain.bin");
                    let (size, sha) = self.export_staged(&entry.path, &source_path)?;
                    let report =
                        crate::crypto::encrypt_file(key, &source_path, &output_path, chunk_size)?;
                    if report.original_size != size {
                        return Err(Error::SourceChanged);
                    }
                    (
                        entry.path.clone(),
                        "staged".to_string(),
                        size,
                        sha,
                        report.ciphertext_size,
                    )
                } else if let Some(entry) = completed.get(&key_name) {
                    let temporary = tempfile::tempdir()?;
                    let plain_path = temporary.path().join("plain.bin");
                    self.export(&entry.path, &plain_path)?;
                    let (size, sha) = hash_file(&plain_path)?;
                    if size != entry.size || !sha.eq_ignore_ascii_case(&entry.sha256) {
                        return Err(Error::Integrity(
                            "completed file content does not match its digest".into(),
                        ));
                    }
                    let report =
                        crate::crypto::encrypt_file(key, &plain_path, &output_path, chunk_size)?;
                    (
                        entry.path.clone(),
                        "completed".to_string(),
                        size,
                        sha,
                        report.ciphertext_size,
                    )
                } else {
                    continue;
                };
                manifest_files.push(EncryptedContentBackupFile {
                    path: path.clone(),
                    backup_name,
                    size: plain_size,
                    sha256: plain_sha,
                    ciphertext_size,
                    source,
                });
                bytes = bytes.saturating_add(plain_size);
                backed_up_keys.insert(comparison_key(&path));
            }
            let directories: Vec<String> = self
                .directories()?
                .into_iter()
                .map(|entry| entry.path)
                .collect();
            let remote_versions = self.latest_remote_versions()?;
            let total_remote_references = remote_versions.len() as u64;
            let remote_only: Vec<String> = remote_versions
                .iter()
                .filter(|version| !backed_up_keys.contains(&comparison_key(&version.path)))
                .map(|version| version.path.clone())
                .collect();
            let remote_covered = total_remote_references.saturating_sub(remote_only.len() as u64);
            let coverage = BackupCoverage {
                local_files: manifest_files.len() as u64,
                local_bytes: bytes,
                directories: directories.len() as u64,
                remote_references: total_remote_references,
                remote_covered,
                remote_only: remote_only.len() as u64,
                remote_only_paths: remote_only.clone(),
                coverage_basis_points: coverage_basis_points(
                    remote_covered,
                    total_remote_references,
                ),
            };
            let manifest = EncryptedContentBackupManifest {
                format: ENCRYPTED_CONTENT_BACKUP_FORMAT.into(),
                version: ENCRYPTED_CONTENT_BACKUP_VERSION,
                created_at: now_seconds(),
                chunk_size: chunk_size as u32,
                files: manifest_files,
                directories,
                remote_only,
            };
            let bytes_manifest = serde_json::to_vec_pretty(&manifest)
                .map_err(|_| Error::Integrity("unable to serialize backup manifest".into()))?;
            let mut manifest_file = File::create(manifest_path(destination))?;
            manifest_file.write_all(&bytes_manifest)?;
            manifest_file.sync_all()?;
            Ok(ContentBackupReport {
                directory: destination.display().to_string(),
                files: manifest.files.len() as u64,
                bytes,
                remote_only_references: manifest.remote_only.len() as u64,
                total_remote_references,
                coverage,
            })
        })();
        if result.is_err() {
            let _ = fs::remove_dir_all(destination);
        }
        result
    }

    /// Verify and restore an encrypted independent content backup.
    pub fn restore_encrypted_content_backup(
        &mut self,
        directory: &Path,
        key: &[u8; 32],
    ) -> Result<ContentRestoreReport> {
        let verification = verify_encrypted_content_backup(directory, key)?;
        if !verification.valid {
            return Err(Error::Integrity(
                "encrypted content backup failed verification before restore".into(),
            ));
        }
        let manifest = load_encrypted_manifest(directory)?;
        for directory_path in &manifest.directories {
            self.create_directory(directory_path)?;
        }
        let temporary = tempfile::tempdir()?;
        let mut restored = 0_u64;
        let mut skipped_existing = 0_u64;
        let mut bytes = 0_u64;
        let mut restored_files = Vec::new();
        for (index, file) in manifest.files.iter().enumerate() {
            if let Some(staged) = self.staged_file(&file.path)? {
                let (size, sha256) = self.staging_digest(staged.id)?;
                if size == file.size && sha256.eq_ignore_ascii_case(&file.sha256) {
                    skipped_existing += 1;
                    continue;
                }
                return Err(Error::Conflict(file.path.clone()));
            }
            match self.file(&file.path) {
                Ok(existing) => {
                    if existing.size == file.size
                        && existing.sha256.eq_ignore_ascii_case(&file.sha256)
                    {
                        skipped_existing += 1;
                        continue;
                    }
                    return Err(Error::Conflict(file.path.clone()));
                }
                Err(Error::NotFound(_)) => {}
                Err(error) => return Err(error),
            }
            let plain = temporary.path().join(format!("restore-{index}.bin"));
            crate::crypto::decrypt_file(key, &directory.join(&file.backup_name), &plain)?;
            let task = self.enqueue(&plain, &file.path, DEFAULT_CHUNK_SIZE)?;
            self.run(task.id, None)?;
            let restored_entry = self.file(&file.path)?;
            if restored_entry.size != file.size
                || !restored_entry.sha256.eq_ignore_ascii_case(&file.sha256)
            {
                return Err(Error::Integrity(
                    "restored content does not match encrypted backup manifest".into(),
                ));
            }
            let _ = fs::remove_file(&plain);
            restored += 1;
            bytes = bytes.saturating_add(file.size);
            restored_files.push(file.path.clone());
        }
        Ok(ContentRestoreReport {
            restored,
            skipped_existing,
            bytes,
            files: restored_files,
        })
    }

    /// Export a resumable migration bundle for download/re-upload migration.
    ///
    /// The bundle contains actual local content plus source/target account
    /// metadata. Restoring it verifies every digest before publishing files;
    /// re-running skips identical existing files and never deletes the source.
    pub fn export_migration_bundle(
        &mut self,
        destination: &Path,
        source_account_id: &str,
        target_account_id: &str,
    ) -> Result<MigrationExportReport> {
        self.export_migration_bundle_with_options(
            destination,
            source_account_id,
            target_account_id,
            &MigrationBundleOptions::default(),
        )
    }

    /// Export a migration bundle with an explicit strategy and space mapping.
    pub fn export_migration_bundle_with_options(
        &mut self,
        destination: &Path,
        source_account_id: &str,
        target_account_id: &str,
        options: &MigrationBundleOptions,
    ) -> Result<MigrationExportReport> {
        let source_account_id = source_account_id.trim();
        let target_account_id = target_account_id.trim();
        if source_account_id.is_empty() || target_account_id.is_empty() {
            return Err(Error::Invalid(
                "migration account identifiers are required".into(),
            ));
        }
        if source_account_id == target_account_id {
            return Err(Error::Invalid(
                "migration source and target accounts must differ".into(),
            ));
        }
        let backup = self.export_content_backup(destination)?;
        let manifest = MigrationManifest {
            format: "tele-drive-migration".into(),
            version: 1,
            source_account_id: source_account_id.to_string(),
            target_account_id: target_account_id.to_string(),
            path: options.path,
            source_space_id: options.source_space_id.clone(),
            target_space_id: options.target_space_id.clone(),
            encrypted: false,
            created_at: now_seconds(),
        };
        let path = write_migration_manifest(destination, &manifest)?;
        Ok(MigrationExportReport {
            backup,
            source_account_id: manifest.source_account_id,
            target_account_id: manifest.target_account_id,
            path: manifest.path,
            source_space_id: manifest.source_space_id,
            target_space_id: manifest.target_space_id,
            encrypted: false,
            manifest: path.display().to_string(),
        })
    }

    /// Export a migration bundle whose file payloads are encrypted with the
    /// vault master key. The manifest and account/space metadata stay readable.
    pub fn export_encrypted_migration_bundle_with_options(
        &mut self,
        destination: &Path,
        source_account_id: &str,
        target_account_id: &str,
        options: &MigrationBundleOptions,
        key: &[u8; 32],
        chunk_size: usize,
    ) -> Result<MigrationExportReport> {
        let source_account_id = source_account_id.trim();
        let target_account_id = target_account_id.trim();
        if source_account_id.is_empty() || target_account_id.is_empty() {
            return Err(Error::Invalid(
                "migration account identifiers are required".into(),
            ));
        }
        if source_account_id == target_account_id {
            return Err(Error::Invalid(
                "migration source and target accounts must differ".into(),
            ));
        }
        let backup = self.export_encrypted_content_backup(destination, key, chunk_size)?;
        let manifest = MigrationManifest {
            format: "tele-drive-migration".into(),
            version: 1,
            source_account_id: source_account_id.to_string(),
            target_account_id: target_account_id.to_string(),
            path: options.path,
            source_space_id: options.source_space_id.clone(),
            target_space_id: options.target_space_id.clone(),
            encrypted: true,
            created_at: now_seconds(),
        };
        let path = write_migration_manifest(destination, &manifest)?;
        Ok(MigrationExportReport {
            backup,
            source_account_id: manifest.source_account_id,
            target_account_id: manifest.target_account_id,
            path: manifest.path,
            source_space_id: manifest.source_space_id,
            target_space_id: manifest.target_space_id,
            encrypted: true,
            manifest: path.display().to_string(),
        })
    }

    /// Verify and import a plaintext migration bundle into this repository.
    pub fn restore_migration_bundle(&mut self, directory: &Path) -> Result<MigrationRestoreReport> {
        let manifest = load_migration_manifest(directory)?;
        if manifest.encrypted {
            return Err(Error::Integrity(
                "encrypted migration bundle requires a vault key".into(),
            ));
        }
        let restore = self.restore_content_backup(directory)?;
        Ok(MigrationRestoreReport {
            source_account_id: manifest.source_account_id,
            target_account_id: manifest.target_account_id,
            path: manifest.path,
            source_space_id: manifest.source_space_id,
            target_space_id: manifest.target_space_id,
            encrypted: false,
            restore,
        })
    }

    /// Verify, decrypt and import an encrypted migration bundle into this
    /// repository. Every file is authenticated before it is published locally.
    pub fn restore_encrypted_migration_bundle(
        &mut self,
        directory: &Path,
        key: &[u8; 32],
    ) -> Result<MigrationRestoreReport> {
        let manifest = load_migration_manifest(directory)?;
        if !manifest.encrypted {
            return Err(Error::Integrity(
                "plaintext migration bundle cannot use encrypted restore".into(),
            ));
        }
        let restore = self.restore_encrypted_content_backup(directory, key)?;
        Ok(MigrationRestoreReport {
            source_account_id: manifest.source_account_id,
            target_account_id: manifest.target_account_id,
            path: manifest.path,
            source_space_id: manifest.source_space_id,
            target_space_id: manifest.target_space_id,
            encrypted: true,
            restore,
        })
    }

    /// Verify a content backup and restore its files into an empty or matching
    /// repository. Existing files with a different digest are rejected.
    pub fn restore_content_backup(&mut self, directory: &Path) -> Result<ContentRestoreReport> {
        let verification = verify_content_backup(directory)?;
        if !verification.valid {
            return Err(Error::Integrity(
                "content backup failed verification before restore".into(),
            ));
        }
        let manifest = load_manifest(directory)?;
        for directory_path in &manifest.directories {
            self.create_directory(directory_path)?;
        }
        let mut restored = 0_u64;
        let mut skipped_existing = 0_u64;
        let mut bytes = 0_u64;
        let mut restored_files = Vec::new();
        for file in &manifest.files {
            if let Some(staged) = self.staged_file(&file.path)? {
                let (size, sha256) = self.staging_digest(staged.id)?;
                if size == file.size && sha256.eq_ignore_ascii_case(&file.sha256) {
                    skipped_existing += 1;
                    continue;
                }
                return Err(Error::Conflict(file.path.clone()));
            }
            match self.file(&file.path) {
                Ok(existing) => {
                    if existing.size == file.size
                        && existing.sha256.eq_ignore_ascii_case(&file.sha256)
                    {
                        skipped_existing += 1;
                        continue;
                    }
                    return Err(Error::Conflict(file.path.clone()));
                }
                Err(Error::NotFound(_)) => {}
                Err(error) => return Err(error),
            }
            let source = directory.join(&file.backup_name);
            let task = self.enqueue(&source, &file.path, DEFAULT_CHUNK_SIZE)?;
            self.run(task.id, None)?;
            let restored_entry = self.file(&file.path)?;
            if restored_entry.size != file.size
                || !restored_entry.sha256.eq_ignore_ascii_case(&file.sha256)
            {
                return Err(Error::Integrity(
                    "restored content does not match backup manifest".into(),
                ));
            }
            restored += 1;
            bytes = bytes.saturating_add(file.size);
            restored_files.push(file.path.clone());
        }
        Ok(ContentRestoreReport {
            restored,
            skipped_existing,
            bytes,
            files: restored_files,
        })
    }
}
