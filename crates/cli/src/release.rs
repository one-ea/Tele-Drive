//! Signed release manifests and resumable update downloads.
//!
//! The release manifest is a small JSON envelope signed with Ed25519 over a
//! canonical serialization of its typed payload. Artifacts carry their exact
//! byte size and SHA-256 digest; update checks verify the source signature
//! before comparing versions, and downloads verify both size and digest before
//! atomically publishing a file. Interrupted downloads keep a `.part` file so
//! a later attempt can resume with an HTTP Range request.

use std::{
    collections::HashSet,
    error::Error,
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    time::Duration,
};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use chrono::{SecondsFormat, Utc};
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use reqwest::{
    StatusCode,
    blocking::Client,
    header::{CONTENT_RANGE, RANGE},
    redirect::Policy,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

pub const MANIFEST_SCHEMA: &str = "tele-drive-release-manifest-v1";
pub const PRIVATE_KEY_SCHEMA: &str = "tele-drive-release-private-key-v1";
pub const PUBLIC_KEY_SCHEMA: &str = "tele-drive-release-public-key-v1";
const MAX_MANIFEST_BYTES: u64 = 1024 * 1024;
const MAX_ARTIFACTS: usize = 64;
const MAX_ARTIFACT_BYTES: u64 = 32 * 1024 * 1024 * 1024;
const COPY_BUFFER: usize = 64 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ReleaseArtifact {
    pub kind: String,
    pub name: String,
    pub platform: String,
    pub sha256: String,
    pub size: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ReleasePayload {
    pub schema: String,
    pub version: String,
    pub channel: String,
    pub published_at: String,
    #[serde(default)]
    pub notes: String,
    pub artifacts: Vec<ReleaseArtifact>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct SignedReleaseManifest {
    pub payload: ReleasePayload,
    pub signature: String,
}

#[derive(Serialize, Deserialize)]
struct PrivateKeyFile {
    schema: String,
    algorithm: String,
    private_key: String,
    public_key: String,
}

#[derive(Serialize, Deserialize)]
struct PublicKeyFile {
    schema: String,
    algorithm: String,
    public_key: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Version<'a> {
    major: u64,
    minor: u64,
    patch: u64,
    prerelease: Option<&'a str>,
}

/// Generate a new Ed25519 release signing key pair. Existing key files are
/// never overwritten.
pub fn keygen(private_key: &Path, public_key: &Path) -> Result<Value, Box<dyn Error>> {
    if private_key.exists() || public_key.exists() {
        return Err("release_key_exists".into());
    }
    if let Some(parent) = private_key
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        fs::create_dir_all(parent)?;
    }
    if let Some(parent) = public_key
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        fs::create_dir_all(parent)?;
    }
    let mut seed = [0_u8; 32];
    getrandom::getrandom(&mut seed).map_err(|error| format!("release_random_failed: {error}"))?;
    let signing = SigningKey::from_bytes(&seed);
    let public = signing.verifying_key().to_bytes();
    let private_file = PrivateKeyFile {
        schema: PRIVATE_KEY_SCHEMA.into(),
        algorithm: "ed25519".into(),
        private_key: STANDARD.encode(seed),
        public_key: STANDARD.encode(public),
    };
    let public_file = PublicKeyFile {
        schema: PUBLIC_KEY_SCHEMA.into(),
        algorithm: "ed25519".into(),
        public_key: STANDARD.encode(public),
    };
    write_new_json(private_key, &serde_json::to_value(&private_file)?)?;
    if let Err(error) = write_new_json(public_key, &serde_json::to_value(&public_file)?) {
        let _ = fs::remove_file(private_key);
        return Err(error);
    }
    Ok(json!({
        "status": "created",
        "algorithm": "ed25519",
        "private_key": private_key,
        "public_key_file": public_key,
        "public_key": STANDARD.encode(public),
        "warning": "keep the private key outside the repository and back it up securely"
    }))
}

/// Build and sign a release manifest from existing artifact files.
#[expect(
    clippy::too_many_arguments,
    reason = "release manifest fields are explicit for callers and tests"
)]
pub fn create_signed_manifest(
    version: &str,
    channel: &str,
    notes: &str,
    platform: &str,
    base_url: Option<&str>,
    artifact_specs: &[(String, PathBuf)],
    private_key: &Path,
    published_at: Option<&str>,
) -> Result<SignedReleaseManifest, Box<dyn Error>> {
    if artifact_specs.is_empty() {
        return Err("release_artifacts_empty".into());
    }
    if artifact_specs.len() > MAX_ARTIFACTS {
        return Err("release_artifacts_too_many".into());
    }
    if let Some(base) = base_url {
        validate_download_url(base)?;
    }
    let mut artifacts = Vec::with_capacity(artifact_specs.len());
    for (kind, path) in artifact_specs {
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or("release_artifact_name_invalid")?
            .to_string();
        let (size, sha256) = file_digest(path)?;
        let url = base_url.map(|base| format!("{}/{}", base.trim_end_matches('/'), name));
        artifacts.push(ReleaseArtifact {
            kind: kind.clone(),
            name,
            platform: platform.to_string(),
            sha256,
            size,
            url,
        });
    }
    let payload = ReleasePayload {
        schema: MANIFEST_SCHEMA.into(),
        version: version.to_string(),
        channel: channel.to_string(),
        published_at: published_at
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true)),
        notes: notes.to_string(),
        artifacts,
    };
    let canonical = canonical_payload(&payload)?;
    let signing = load_signing_key(private_key)?;
    let signature = signing.sign(&canonical).to_bytes();
    Ok(SignedReleaseManifest {
        payload,
        signature: STANDARD.encode(signature),
    })
}

/// Parse a `KIND=PATH` artifact argument for manifest creation.
pub fn parse_artifact_spec(value: &str) -> Result<(String, PathBuf), Box<dyn Error>> {
    let (kind, path) = value
        .split_once('=')
        .ok_or("release_artifact_spec_invalid")?;
    if kind.trim().is_empty() || path.trim().is_empty() {
        return Err("release_artifact_spec_invalid".into());
    }
    Ok((kind.trim().to_string(), PathBuf::from(path.trim())))
}

/// Write a signed manifest to disk, creating parent directories as needed.
pub fn save_manifest(
    output: &Path,
    manifest: &SignedReleaseManifest,
) -> Result<(), Box<dyn Error>> {
    if let Some(parent) = output
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        fs::create_dir_all(parent)?;
    }
    let mut bytes = serde_json::to_vec_pretty(manifest)?;
    bytes.push(b'\n');
    fs::write(output, bytes)?;
    Ok(())
}

/// Verify a manifest signature and report whether the manifest version is
/// newer than the supplied current version. When `artifact_dir` is supplied,
/// every listed artifact must exist with the exact size and SHA-256 digest.
pub fn check(
    manifest_source: &str,
    public_key: &Path,
    current_version: &str,
    artifact_dir: Option<&Path>,
) -> Result<Value, Box<dyn Error>> {
    let current = parse_version(current_version)?;
    let (manifest, remote) = load_manifest(manifest_source)?;
    let payload = verify_manifest(&manifest, public_key)?;
    let candidate = parse_version(&payload.version)?;
    let ordering = compare_versions(&candidate, &current);
    let (status, update_available) = match ordering {
        std::cmp::Ordering::Greater => ("update_available", true),
        std::cmp::Ordering::Equal => ("up_to_date", false),
        std::cmp::Ordering::Less => ("downgrade", false),
    };
    let mut artifacts = Vec::with_capacity(payload.artifacts.len());
    for artifact in &payload.artifacts {
        let verified = if let Some(directory) = artifact_dir {
            let path = directory.join(&artifact.name);
            verify_artifact_file(&path, artifact)?;
            true
        } else {
            false
        };
        artifacts.push(json!({
            "kind": artifact.kind,
            "name": artifact.name,
            "platform": artifact.platform,
            "sha256": artifact.sha256,
            "size": artifact.size,
            "url": artifact.url,
            "verified": verified
        }));
    }
    Ok(json!({
        "status": status,
        "update_available": update_available,
        "signature_valid": true,
        "current_version": current_version,
        "version": payload.version,
        "channel": payload.channel,
        "published_at": payload.published_at,
        "notes": payload.notes,
        "source_kind": if remote { "remote" } else { "local" },
        "artifacts": artifacts,
        "artifacts_verified": artifact_dir.map(|_| payload.artifacts.len())
    }))
}

/// Verify a signed manifest and download one artifact to `destination`.
/// Existing `.part` files resume with a Range request; a completed file is
/// only published after its size and SHA-256 match the signed manifest.
pub fn fetch_artifact(
    manifest_source: &str,
    public_key: &Path,
    destination: &Path,
    kind: Option<&str>,
    version: Option<&str>,
    current_version: Option<&str>,
) -> Result<Value, Box<dyn Error>> {
    let (manifest, _) = load_manifest(manifest_source)?;
    let payload = verify_manifest(&manifest, public_key)?;
    if let Some(expected) = version
        && expected != payload.version
    {
        return Err(format!(
            "release_version_mismatch: expected {expected}, manifest has {}",
            payload.version
        )
        .into());
    }
    if let Some(current) = current_version {
        let current = parse_version(current)?;
        let candidate = parse_version(&payload.version)?;
        if compare_versions(&candidate, &current) != std::cmp::Ordering::Greater {
            return Ok(json!({
                "status": "up_to_date",
                "current_version": current_version,
                "version": payload.version,
                "signature_valid": true,
                "downloaded": false
            }));
        }
    }
    let wanted_kind = kind.unwrap_or("installer");
    let platform = current_platform();
    let artifact = payload
        .artifacts
        .iter()
        .find(|artifact| artifact.kind == wanted_kind && artifact.platform == platform)
        .ok_or_else(|| {
            format!(
                "release_artifact_missing: no {wanted_kind} artifact for {platform} in version {}",
                payload.version
            )
        })?;
    let url = artifact
        .url
        .as_deref()
        .ok_or("release_artifact_url_missing")?;
    validate_download_url(url)?;
    fs::create_dir_all(destination)?;
    let final_path = destination.join(&artifact.name);
    let part_path = destination.join(format!("{}.part", artifact.name));
    if final_path.exists() {
        verify_artifact_file(&final_path, artifact)?;
        return Ok(json!({
            "status": "already_present",
            "path": final_path,
            "name": artifact.name,
            "kind": artifact.kind,
            "version": payload.version,
            "size": artifact.size,
            "sha256": artifact.sha256,
            "resumed_from": 0,
            "downloaded_bytes": 0,
            "signature_valid": true
        }));
    }
    let mut existing = match fs::metadata(&part_path) {
        Ok(metadata) => metadata.len(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => 0,
        Err(error) => return Err(error.into()),
    };
    if existing > artifact.size {
        fs::remove_file(&part_path)?;
        existing = 0;
    }
    let mut resumed_from = existing;
    let client = download_client()?;
    let mut request = client.get(url);
    if existing > 0 {
        request = request.header(RANGE, format!("bytes={existing}-"));
    }
    let mut response = request
        .send()
        .map_err(|error| format!("release_download_failed: {error}"))?;
    validate_download_url(response.url().as_str())?;
    let status = response.status();
    if existing > 0 && status == StatusCode::RANGE_NOT_SATISFIABLE {
        verify_partial_complete(&part_path, artifact)?;
        publish_part(&part_path, &final_path, artifact)?;
        return Ok(download_result(
            "downloaded",
            &final_path,
            artifact,
            &payload.version,
            resumed_from,
            0,
        ));
    }
    if existing > 0 && status == StatusCode::PARTIAL_CONTENT {
        let range = response
            .headers()
            .get(CONTENT_RANGE)
            .and_then(|value| value.to_str().ok())
            .ok_or("release_range_header_missing")?;
        let expected_prefix = format!("bytes {existing}-");
        if !range.starts_with(&expected_prefix) {
            return Err("release_range_mismatch".into());
        }
    } else if status == StatusCode::OK {
        // The server ignored Range or this is a fresh download. Start over.
        existing = 0;
        resumed_from = 0;
    } else {
        return Err(format!("release_download_http_status: {status}").into());
    }
    if let Some(length) = response.content_length()
        && existing.saturating_add(length) > artifact.size
    {
        let _ = fs::remove_file(&part_path);
        return Err("release_download_too_large".into());
    }
    let mut hasher = Sha256::new();
    if existing > 0 {
        let mut previous = File::open(&part_path)?;
        let mut buffer = vec![0_u8; COPY_BUFFER];
        let mut hashed = 0_u64;
        loop {
            let count = previous.read(&mut buffer)?;
            if count == 0 {
                break;
            }
            hasher.update(&buffer[..count]);
            hashed += count as u64;
        }
        if hashed != existing {
            let _ = fs::remove_file(&part_path);
            return Err("release_partial_file_changed".into());
        }
    }
    let mut output = if existing > 0 {
        OpenOptions::new().append(true).open(&part_path)?
    } else {
        OpenOptions::new()
            .create(true)
            .truncate(true)
            .write(true)
            .open(&part_path)?
    };
    let mut written = existing;
    let mut downloaded = 0_u64;
    let mut buffer = vec![0_u8; COPY_BUFFER];
    loop {
        let count = match response.read(&mut buffer) {
            Ok(count) => count,
            Err(error) => {
                let _ = output.flush();
                return Err(format!("release_download_interrupted: {error}").into());
            }
        };
        if count == 0 {
            break;
        }
        written = written
            .checked_add(count as u64)
            .ok_or("release_download_too_large")?;
        if written > artifact.size {
            drop(output);
            let _ = fs::remove_file(&part_path);
            return Err("release_download_too_large".into());
        }
        output.write_all(&buffer[..count])?;
        hasher.update(&buffer[..count]);
        downloaded += count as u64;
    }
    output.sync_all()?;
    drop(output);
    if written != artifact.size {
        return Err(format!(
            "release_download_incomplete: expected {}, received {written}",
            artifact.size
        )
        .into());
    }
    let actual = hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    if !actual.eq_ignore_ascii_case(&artifact.sha256) {
        let _ = fs::remove_file(&part_path);
        return Err("release_artifact_digest_mismatch".into());
    }
    publish_part(&part_path, &final_path, artifact)?;
    Ok(download_result(
        "downloaded",
        &final_path,
        artifact,
        &payload.version,
        resumed_from,
        downloaded,
    ))
}

/// Verify a signed manifest, download the requested artifact if needed, and
/// optionally launch the verified installer.
///
/// Only an artifact whose size and SHA-256 match the signed manifest is ever
/// launched. Installers are started detached; `silent` passes `/S` (plus
/// `/UPDATE` and `/R` for detected NSIS installers so the new version
/// overwrites the existing installation in place and restarts) to the installer.
/// Non-installer artifacts are never launched.
#[expect(
    clippy::too_many_arguments,
    reason = "Update installation inputs mirror manifest and artifact selection"
)]
pub fn install_update(
    manifest_source: &str,
    public_key: &Path,
    current_version: &str,
    destination_dir: &Path,
    kind: Option<&str>,
    version: Option<&str>,
    launch: bool,
    silent: bool,
) -> Result<Value, Box<dyn Error>> {
    let mut report = fetch_artifact(
        manifest_source,
        public_key,
        destination_dir,
        kind,
        version,
        Some(current_version),
    )?;
    if report["status"] == "up_to_date" {
        report["launched"] = false.into();
        return Ok(report);
    }
    let artifact_kind = report["kind"].as_str().unwrap_or_default();
    if artifact_kind != "installer" {
        return Err("release_install_unsupported_kind".into());
    }
    let path = report["path"]
        .as_str()
        .map(Path::new)
        .ok_or("release_artifact_path_missing")?;
    let metadata = fs::symlink_metadata(path).map_err(|_| "release_artifact_missing")?;
    if !metadata.file_type().is_file() {
        return Err("release_artifact_missing".into());
    }
    if launch {
        let process_id = launch_installer(path, silent)?;
        report["launched"] = true.into();
        report["silent"] = silent.into();
        report["process_id"] = process_id.into();
    } else {
        report["launched"] = false.into();
    }
    Ok(report)
}

fn is_nsis_installer(path: &Path) -> Result<bool, Box<dyn Error>> {
    use std::io::Read;
    const MARKER: &[u8] = b"NullsoftInst";
    const PREFIX_BYTES: u64 = 2 * 1024 * 1024;
    let mut file = File::open(path)?;
    let mut buffer = vec![0_u8; 64 * 1024];
    let mut scanned = 0_u64;
    let mut carry: Vec<u8> = Vec::new();
    while scanned < PREFIX_BYTES {
        let limit = (PREFIX_BYTES - scanned).min(buffer.len() as u64) as usize;
        let count = file.read(&mut buffer[..limit])?;
        if count == 0 {
            break;
        }
        scanned += count as u64;
        let mut combined = Vec::with_capacity(carry.len() + count);
        combined.extend_from_slice(&carry);
        combined.extend_from_slice(&buffer[..count]);
        if combined
            .windows(MARKER.len())
            .any(|window| window == MARKER)
        {
            return Ok(true);
        }
        let keep = MARKER.len().saturating_sub(1).min(combined.len());
        carry = combined[combined.len() - keep..].to_vec();
    }
    Ok(false)
}

fn installer_arguments(path: &Path, silent: bool) -> Result<Vec<String>, Box<dyn Error>> {
    let extension = path
        .extension()
        .and_then(|value| value.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    match extension.as_str() {
        "exe" => {
            if !silent {
                return Ok(Vec::new());
            }
            let mut arguments = vec!["/S".to_string()];
            // Tauri's NSIS installer needs /UPDATE to overwrite the previous
            // installation in place without running the old uninstaller, and
            // /R because .onInstSuccess only relaunches the app in silent or
            // passive mode when it receives /R. Keep this limited to detected
            // NSIS executables; test .cmd/.bat shims only get /S.
            if is_nsis_installer(path)? {
                arguments.push("/UPDATE".to_string());
                arguments.push("/R".to_string());
            }
            Ok(arguments)
        }
        "cmd" | "bat" => Ok(if silent {
            vec!["/S".to_string()]
        } else {
            Vec::new()
        }),
        _ => Err("release_installer_format_unsupported".into()),
    }
}

fn launch_installer(path: &Path, silent: bool) -> Result<u32, Box<dyn Error>> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        let extension = path
            .extension()
            .and_then(|value| value.to_str())
            .map(str::to_ascii_lowercase)
            .unwrap_or_default();
        let arguments = installer_arguments(path, silent)?;
        let mut command = if extension == "exe" {
            let mut command = std::process::Command::new(path);
            command.args(&arguments);
            command
        } else if matches!(extension.as_str(), "cmd" | "bat") {
            let mut command = std::process::Command::new("cmd.exe");
            command.args(["/C", &path.to_string_lossy()]);
            command.args(&arguments);
            command
        } else {
            return Err("release_installer_format_unsupported".into());
        };
        command
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
        let child = command
            .spawn()
            .map_err(|error| format!("release_installer_launch_failed: {error}"))?;
        Ok(child.id())
    }
    #[cfg(not(windows))]
    {
        let _ = (path, silent);
        Err("release_installer_platform_unsupported".into())
    }
}

fn download_result(
    status: &str,
    path: &Path,
    artifact: &ReleaseArtifact,
    version: &str,
    resumed_from: u64,
    downloaded_bytes: u64,
) -> Value {
    json!({
        "status": status,
        "path": path,
        "name": artifact.name,
        "kind": artifact.kind,
        "version": version,
        "size": artifact.size,
        "sha256": artifact.sha256,
        "resumed_from": resumed_from,
        "downloaded_bytes": downloaded_bytes,
        "signature_valid": true
    })
}

fn publish_part(
    part_path: &Path,
    final_path: &Path,
    artifact: &ReleaseArtifact,
) -> Result<(), Box<dyn Error>> {
    verify_partial_complete(part_path, artifact)?;
    match fs::rename(part_path, final_path) {
        Ok(()) => Ok(()),
        Err(_error) if final_path.exists() => {
            verify_artifact_file(final_path, artifact)?;
            let _ = fs::remove_file(part_path);
            Ok(())
        }
        Err(error) => Err(error.into()),
    }
}

fn verify_partial_complete(path: &Path, artifact: &ReleaseArtifact) -> Result<(), Box<dyn Error>> {
    verify_artifact_file(path, artifact)
}

fn verify_artifact_file(path: &Path, artifact: &ReleaseArtifact) -> Result<(), Box<dyn Error>> {
    let metadata = fs::metadata(path).map_err(|_| "release_artifact_missing")?;
    if !metadata.is_file() || metadata.len() != artifact.size {
        return Err("release_artifact_size_mismatch".into());
    }
    let (_, digest) = file_digest(path)?;
    if !digest.eq_ignore_ascii_case(&artifact.sha256) {
        return Err("release_artifact_digest_mismatch".into());
    }
    Ok(())
}

fn download_client() -> Result<Client, Box<dyn Error>> {
    Ok(Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(1800))
        .redirect(Policy::limited(5))
        .build()?)
}

fn manifest_client() -> Result<Client, Box<dyn Error>> {
    Ok(Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(30))
        .redirect(Policy::limited(5))
        .build()?)
}

fn load_manifest(source: &str) -> Result<(SignedReleaseManifest, bool), Box<dyn Error>> {
    let (bytes, remote) = if source.starts_with("https://") || source.starts_with("http://") {
        validate_download_url(source)?;
        let client = manifest_client()?;
        let mut response = client
            .get(source)
            .send()
            .map_err(|error| format!("release_manifest_fetch_failed: {error}"))?;
        validate_download_url(response.url().as_str())?;
        if !response.status().is_success() {
            return Err(format!("release_manifest_http_status: {}", response.status()).into());
        }
        if response
            .content_length()
            .is_some_and(|length| length > MAX_MANIFEST_BYTES)
        {
            return Err("release_manifest_too_large".into());
        }
        let mut bytes = Vec::new();
        response
            .by_ref()
            .take(MAX_MANIFEST_BYTES + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() as u64 > MAX_MANIFEST_BYTES {
            return Err("release_manifest_too_large".into());
        }
        (bytes, true)
    } else {
        let metadata = fs::metadata(source).map_err(|_| "release_manifest_missing")?;
        if metadata.len() > MAX_MANIFEST_BYTES {
            return Err("release_manifest_too_large".into());
        }
        (fs::read(source)?, false)
    };
    let manifest: SignedReleaseManifest = serde_json::from_slice(&bytes)
        .map_err(|error| format!("release_manifest_invalid: {error}"))?;
    Ok((manifest, remote))
}

fn verify_manifest(
    manifest: &SignedReleaseManifest,
    public_key: &Path,
) -> Result<ReleasePayload, Box<dyn Error>> {
    let canonical = canonical_payload(&manifest.payload)?;
    let key = load_public_key(public_key)?;
    let signature_bytes = STANDARD
        .decode(manifest.signature.trim())
        .map_err(|_| "release_signature_invalid")?;
    let signature =
        Signature::from_slice(&signature_bytes).map_err(|_| "release_signature_invalid")?;
    key.verify_strict(&canonical, &signature)
        .map_err(|_| "release_signature_invalid")?;
    Ok(manifest.payload.clone())
}

fn canonical_payload(payload: &ReleasePayload) -> Result<Vec<u8>, Box<dyn Error>> {
    validate_payload(payload)?;
    Ok(serde_json::to_vec(payload)?)
}

fn validate_payload(payload: &ReleasePayload) -> Result<(), Box<dyn Error>> {
    if payload.schema != MANIFEST_SCHEMA {
        return Err("release_manifest_schema_unsupported".into());
    }
    parse_version(&payload.version)?;
    validate_token(&payload.channel, 32, "release_channel_invalid")?;
    chrono::DateTime::parse_from_rfc3339(&payload.published_at)
        .map_err(|_| "release_published_at_invalid")?;
    if payload.notes.len() > 16 * 1024 {
        return Err("release_notes_too_large".into());
    }
    if payload.artifacts.is_empty() || payload.artifacts.len() > MAX_ARTIFACTS {
        return Err("release_artifacts_invalid".into());
    }
    let mut names = HashSet::new();
    for artifact in &payload.artifacts {
        validate_token(&artifact.kind, 32, "release_artifact_kind_invalid")?;
        validate_token(&artifact.platform, 64, "release_artifact_platform_invalid")?;
        if artifact.name.is_empty()
            || artifact.name.len() > 200
            || artifact.name.starts_with('.')
            || !artifact
                .name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
        {
            return Err("release_artifact_name_invalid".into());
        }
        if !names.insert(artifact.name.clone()) {
            return Err("release_artifact_duplicate".into());
        }
        if artifact.sha256.len() != 64
            || !artifact.sha256.bytes().all(|byte| byte.is_ascii_hexdigit())
        {
            return Err("release_artifact_digest_invalid".into());
        }
        if artifact.size == 0 || artifact.size > MAX_ARTIFACT_BYTES {
            return Err("release_artifact_size_invalid".into());
        }
        if let Some(url) = &artifact.url {
            validate_download_url(url)?;
        }
    }
    Ok(())
}

fn validate_token(value: &str, maximum: usize, error: &'static str) -> Result<(), Box<dyn Error>> {
    if value.is_empty()
        || value.len() > maximum
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
    {
        return Err(error.into());
    }
    Ok(())
}

fn validate_download_url(url: &str) -> Result<(), Box<dyn Error>> {
    if url.is_empty()
        || url.len() > 2048
        || url
            .bytes()
            .any(|byte| byte.is_ascii_control() || byte.is_ascii_whitespace())
    {
        return Err("release_url_invalid".into());
    }
    let (scheme, rest) = url.split_once("://").ok_or("release_url_invalid")?;
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if authority.is_empty() || authority.contains('@') {
        return Err("release_url_invalid".into());
    }
    match scheme.to_ascii_lowercase().as_str() {
        "https" => Ok(()),
        "http" => {
            let host = if let Some(bracketed) = authority.strip_prefix('[') {
                bracketed.split(']').next().unwrap_or_default()
            } else {
                authority.split(':').next().unwrap_or_default()
            };
            if matches!(
                host.to_ascii_lowercase().as_str(),
                "localhost" | "127.0.0.1" | "::1"
            ) {
                Ok(())
            } else {
                Err("release_url_insecure: update sources must use HTTPS".into())
            }
        }
        _ => Err("release_url_invalid".into()),
    }
}

fn current_platform() -> String {
    format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH)
}

fn load_signing_key(path: &Path) -> Result<SigningKey, Box<dyn Error>> {
    let value: Value = serde_json::from_slice(&fs::read(path)?)?;
    let file: PrivateKeyFile = serde_json::from_value(value)?;
    if file.schema != PRIVATE_KEY_SCHEMA || file.algorithm != "ed25519" {
        return Err("release_private_key_invalid".into());
    }
    let seed = decode_key(&file.private_key, "release_private_key_invalid")?;
    let signing = SigningKey::from_bytes(&seed);
    let expected_public = decode_key(&file.public_key, "release_private_key_invalid")?;
    if signing.verifying_key().to_bytes() != expected_public {
        return Err("release_private_key_mismatch".into());
    }
    Ok(signing)
}

fn load_public_key(path: &Path) -> Result<VerifyingKey, Box<dyn Error>> {
    let value: Value = serde_json::from_slice(&fs::read(path)?)?;
    let file: PublicKeyFile = serde_json::from_value(value)?;
    if file.schema != PUBLIC_KEY_SCHEMA || file.algorithm != "ed25519" {
        return Err("release_public_key_invalid".into());
    }
    let bytes = decode_key(&file.public_key, "release_public_key_invalid")?;
    VerifyingKey::from_bytes(&bytes).map_err(|_| "release_public_key_invalid".into())
}

fn decode_key(value: &str, error: &'static str) -> Result<[u8; 32], Box<dyn Error>> {
    let decoded = STANDARD.decode(value.trim()).map_err(|_| error)?;
    decoded.try_into().map_err(|_| error.into())
}

fn write_new_json(path: &Path, value: &Value) -> Result<(), Box<dyn Error>> {
    let mut file = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(path)
        .map_err(|error| {
            if error.kind() == std::io::ErrorKind::AlreadyExists {
                Box::<dyn Error>::from("release_key_exists")
            } else {
                Box::<dyn Error>::from(error)
            }
        })?;
    serde_json::to_writer_pretty(&mut file, value)?;
    file.write_all(b"\n")?;
    file.sync_all()?;
    Ok(())
}

fn file_digest(path: &Path) -> Result<(u64, String), Box<dyn Error>> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0_u8; COPY_BUFFER];
    let mut size = 0_u64;
    loop {
        let count = file.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        hasher.update(&buffer[..count]);
        size += count as u64;
    }
    let digest = hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    Ok((size, digest))
}

fn parse_version(value: &str) -> Result<Version<'_>, Box<dyn Error>> {
    let (without_build, _build) = match value.split_once('+') {
        Some((left, right)) => {
            if right.is_empty() {
                return Err("release_version_invalid".into());
            }
            (left, Some(right))
        }
        None => (value, None),
    };
    let (core, prerelease) = match without_build.split_once('-') {
        Some((left, right)) => {
            if right.is_empty() {
                return Err("release_version_invalid".into());
            }
            (left, Some(right))
        }
        None => (without_build, None),
    };
    let mut parts = core.split('.');
    let major = parse_numeric(parts.next())?;
    let minor = parse_numeric(parts.next())?;
    let patch = parse_numeric(parts.next())?;
    if parts.next().is_some() {
        return Err("release_version_invalid".into());
    }
    if let Some(pre) = prerelease {
        for identifier in pre.split('.') {
            if identifier.is_empty()
                || !identifier
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
            {
                return Err("release_version_invalid".into());
            }
        }
    }
    Ok(Version {
        major,
        minor,
        patch,
        prerelease,
    })
}

fn parse_numeric(value: Option<&str>) -> Result<u64, Box<dyn Error>> {
    let value = value.ok_or("release_version_invalid")?;
    if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err("release_version_invalid".into());
    }
    if value.len() > 1 && value.starts_with('0') {
        return Err("release_version_invalid".into());
    }
    Ok(value
        .parse::<u64>()
        .map_err(|_| "release_version_invalid")?)
}

fn compare_versions(left: &Version<'_>, right: &Version<'_>) -> std::cmp::Ordering {
    (left.major, left.minor, left.patch)
        .cmp(&(right.major, right.minor, right.patch))
        .then_with(|| compare_prerelease(left.prerelease, right.prerelease))
}

fn compare_prerelease(left: Option<&str>, right: Option<&str>) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    match (left, right) {
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Greater,
        (Some(_), None) => Ordering::Less,
        (Some(left), Some(right)) => {
            let mut left_parts = left.split('.');
            let mut right_parts = right.split('.');
            loop {
                match (left_parts.next(), right_parts.next()) {
                    (None, None) => return Ordering::Equal,
                    (None, Some(_)) => return Ordering::Less,
                    (Some(_), None) => return Ordering::Greater,
                    (Some(left), Some(right)) => {
                        let left_numeric = left.bytes().all(|byte| byte.is_ascii_digit());
                        let right_numeric = right.bytes().all(|byte| byte.is_ascii_digit());
                        let ordering = match (left_numeric, right_numeric) {
                            (true, true) => {
                                let left_number = left.parse::<u64>().unwrap_or(u64::MAX);
                                let right_number = right.parse::<u64>().unwrap_or(u64::MAX);
                                left_number.cmp(&right_number)
                            }
                            (true, false) => Ordering::Less,
                            (false, true) => Ordering::Greater,
                            (false, false) => left.cmp(right),
                        };
                        if ordering != Ordering::Equal {
                            return ordering;
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signed_manifest_checks_versions_artifacts_and_tampering() -> Result<(), Box<dyn Error>> {
        let directory = tempfile::tempdir()?;
        let private = directory.path().join("release-private.json");
        let public = directory.path().join("release-public.json");
        let created = keygen(&private, &public)?;
        assert_eq!(created["status"], "created");
        assert!(keygen(&private, &public).is_err());

        let artifact_dir = directory.path().join("artifacts");
        fs::create_dir_all(&artifact_dir)?;
        let installer = artifact_dir.join("Tele-Drive_0.2.0_x64-setup.exe");
        let portable = artifact_dir.join("Tele-Drive_0.2.0_x64-portable.zip");
        fs::write(&installer, b"signed installer bytes")?;
        fs::write(&portable, b"signed portable bytes")?;
        let specs = vec![
            ("installer".to_string(), installer.clone()),
            ("portable".to_string(), portable.clone()),
        ];
        let manifest = create_signed_manifest(
            "0.2.0",
            "stable",
            "release notes",
            "windows-x86_64",
            Some("https://updates.example.test/releases"),
            &specs,
            &private,
            Some("2026-12-19T00:00:00Z"),
        )?;
        let manifest_path = directory.path().join("tele-drive-update.json");
        fs::write(&manifest_path, serde_json::to_vec_pretty(&manifest)?)?;
        let source = manifest_path.to_string_lossy().to_string();

        let report = check(&source, &public, "0.1.0", Some(&artifact_dir))?;
        assert_eq!(report["status"], "update_available");
        assert_eq!(report["update_available"], true);
        assert_eq!(report["signature_valid"], true);
        assert_eq!(report["artifacts_verified"], 2);
        assert_eq!(report["artifacts"][0]["verified"], true);
        assert_eq!(
            report["artifacts"][0]["url"],
            "https://updates.example.test/releases/Tele-Drive_0.2.0_x64-setup.exe"
        );

        let up_to_date = check(&source, &public, "0.2.0", None)?;
        assert_eq!(up_to_date["status"], "up_to_date");
        assert_eq!(up_to_date["update_available"], false);
        let downgrade = check(&source, &public, "0.3.0", None)?;
        assert_eq!(downgrade["status"], "downgrade");
        assert_eq!(downgrade["update_available"], false);

        // Tampered artifact fails verification before an update is trusted.
        fs::write(&installer, b"signed installer bytez")?;
        assert!(check(&source, &public, "0.1.0", Some(&artifact_dir)).is_err());

        // Tampered payload, signature, or a different public key fails.
        let mut tampered = manifest.clone();
        tampered.payload.version = "9.9.9".into();
        let tampered_path = directory.path().join("tampered.json");
        fs::write(&tampered_path, serde_json::to_vec(&tampered)?)?;
        assert!(check(&tampered_path.to_string_lossy(), &public, "0.1.0", None).is_err());
        let mut bad_signature = manifest.clone();
        bad_signature.signature = STANDARD.encode([0_u8; 64]);
        let bad_signature_path = directory.path().join("bad-signature.json");
        fs::write(&bad_signature_path, serde_json::to_vec(&bad_signature)?)?;
        assert!(
            check(
                &bad_signature_path.to_string_lossy(),
                &public,
                "0.1.0",
                None
            )
            .is_err()
        );
        let other_private = directory.path().join("other-private.json");
        let other_public = directory.path().join("other-public.json");
        keygen(&other_private, &other_public)?;
        assert!(check(&source, &other_public, "0.1.0", None).is_err());
        Ok(())
    }

    #[test]
    fn release_versions_follow_semver_ordering() -> Result<(), Box<dyn Error>> {
        let order = [
            "0.1.0-alpha",
            "0.1.0-alpha.1",
            "0.1.0-alpha.beta",
            "0.1.0-beta",
            "0.1.0-beta.2",
            "0.1.0-beta.11",
            "0.1.0-rc.1",
            "0.1.0",
            "0.1.1",
            "0.2.0",
            "1.0.0",
        ];
        for pair in order.windows(2) {
            let left = parse_version(pair[0])?;
            let right = parse_version(pair[1])?;
            assert_eq!(compare_versions(&left, &right), std::cmp::Ordering::Less);
        }
        assert_eq!(
            compare_versions(&parse_version("1.2.3+build.5")?, &parse_version("1.2.3")?),
            std::cmp::Ordering::Equal
        );
        for invalid in ["", "1.2", "1.2.3.4", "01.2.3", "1.2.x", "v1.2.3", "1.2.3-"] {
            assert!(parse_version(invalid).is_err(), "{invalid} should fail");
        }
        Ok(())
    }

    #[test]
    fn manifest_validation_rejects_unsafe_sources_and_names() -> Result<(), Box<dyn Error>> {
        let directory = tempfile::tempdir()?;
        let private = directory.path().join("private.json");
        let public = directory.path().join("public.json");
        keygen(&private, &public)?;
        let artifact = directory.path().join("artifact.bin");
        fs::write(&artifact, b"bytes")?;
        let specs = vec![("installer".to_string(), artifact.clone())];
        assert!(
            create_signed_manifest(
                "1.0.0",
                "stable",
                "",
                "windows-x86_64",
                Some("http://updates.example.test"),
                &specs,
                &private,
                None,
            )
            .is_err()
        );
        let manifest = create_signed_manifest(
            "1.0.0",
            "stable",
            "",
            "windows-x86_64",
            Some("http://127.0.0.1:8080/releases"),
            &specs,
            &private,
            None,
        )?;
        assert_eq!(
            manifest.payload.artifacts[0].url.as_deref(),
            Some("http://127.0.0.1:8080/releases/artifact.bin")
        );
        for invalid in [
            "http://example.com/a",
            "ftp://example.com/a",
            "https://user:pass@example.com/a",
            "https://example.com/a b",
            "not-a-url",
        ] {
            assert!(validate_download_url(invalid).is_err(), "{invalid}");
        }
        for valid in [
            "https://example.com/a",
            "http://127.0.0.1:8080/a",
            "http://localhost/a",
            "http://[::1]:8080/a",
        ] {
            assert!(validate_download_url(valid).is_ok(), "{valid}");
        }
        Ok(())
    }

    #[test]
    fn interrupted_download_resumes_and_rejects_bad_digest() -> Result<(), Box<dyn Error>> {
        use std::io::{BufRead, BufReader, Write};
        use std::net::TcpListener;
        use std::sync::mpsc;
        use std::thread;

        let directory = tempfile::tempdir()?;
        let private = directory.path().join("private.json");
        let public = directory.path().join("public.json");
        keygen(&private, &public)?;
        let payload_bytes: Vec<u8> = (0..40_000_u32)
            .map(|value| ((value * 31 + 7) % 251) as u8)
            .collect();
        let source_artifact = directory.path().join("Tele-Drive_0.2.0_x64-setup.exe");
        fs::write(&source_artifact, &payload_bytes)?;
        let digest = file_digest(&source_artifact)?.1;

        let listener = TcpListener::bind("127.0.0.1:0")?;
        let port = listener.local_addr()?.port();
        let base = format!("http://127.0.0.1:{port}");
        let manifest = create_signed_manifest(
            "0.2.0",
            "stable",
            "resume test",
            "windows-x86_64",
            Some(&base),
            &[("installer".to_string(), source_artifact.clone())],
            &private,
            Some("2026-12-19T00:00:00Z"),
        )?;
        let manifest_bytes = serde_json::to_vec(&manifest)?;
        let manifest_path = directory.path().join("update.json");
        fs::write(&manifest_path, &manifest_bytes)?;
        let (ready_tx, ready_rx) = mpsc::channel();
        let (range_tx, range_rx) = mpsc::channel();
        let payload_for_server = payload_bytes.clone();
        let manifest_for_server = manifest_bytes.clone();
        let server = thread::spawn(move || -> Result<(), String> {
            // 1. Manifest request.
            let (stream, _) = listener.accept().map_err(|error| error.to_string())?;
            let mut reader = BufReader::new(stream.try_clone().map_err(|e| e.to_string())?);
            let mut line = String::new();
            reader
                .read_line(&mut line)
                .map_err(|error| error.to_string())?;
            loop {
                line.clear();
                reader
                    .read_line(&mut line)
                    .map_err(|error| error.to_string())?;
                if line == "\r\n" || line.is_empty() {
                    break;
                }
            }
            drop(reader);
            let mut stream = stream;
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                manifest_for_server.len()
            )
            .map_err(|error| error.to_string())?;
            stream
                .write_all(&manifest_for_server)
                .map_err(|error| error.to_string())?;
            let _ = ready_tx.send(());

            // 2. First artifact request: send a partial body, then drop.
            let (stream, _) = listener.accept().map_err(|error| error.to_string())?;
            let mut reader = BufReader::new(stream.try_clone().map_err(|e| e.to_string())?);
            let mut line = String::new();
            reader
                .read_line(&mut line)
                .map_err(|error| error.to_string())?;
            loop {
                line.clear();
                reader
                    .read_line(&mut line)
                    .map_err(|error| error.to_string())?;
                if line == "\r\n" || line.is_empty() {
                    break;
                }
            }
            drop(reader);
            let mut stream = stream;
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                payload_for_server.len()
            )
            .map_err(|error| error.to_string())?;
            stream
                .write_all(&payload_for_server[..7_000])
                .map_err(|error| error.to_string())?;
            stream.flush().map_err(|error| error.to_string())?;
            drop(stream);

            // 3. Resumed artifact request with Range.
            let (mut stream, _) = listener.accept().map_err(|error| error.to_string())?;
            let mut reader = BufReader::new(stream.try_clone().map_err(|e| e.to_string())?);
            let mut line = String::new();
            reader
                .read_line(&mut line)
                .map_err(|error| error.to_string())?;
            let mut range = None;
            loop {
                line.clear();
                reader
                    .read_line(&mut line)
                    .map_err(|error| error.to_string())?;
                if line == "\r\n" || line.is_empty() {
                    break;
                }
                if let Some(value) = line.strip_prefix("range:") {
                    range = Some(value.trim().to_string());
                }
            }
            let _ = range_tx.send(range.clone());
            let start = range
                .and_then(|value| value.strip_prefix("bytes=").map(ToOwned::to_owned))
                .and_then(|value| value.strip_suffix('-').map(ToOwned::to_owned))
                .and_then(|value| value.parse::<usize>().ok())
                .ok_or_else(|| "missing range header".to_string())?;
            drop(reader);
            let remaining = &payload_for_server[start..];
            write!(
                stream,
                "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {}-{}/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                start,
                payload_for_server.len() - 1,
                payload_for_server.len(),
                remaining.len()
            )
            .map_err(|error| error.to_string())?;
            stream
                .write_all(remaining)
                .map_err(|error| error.to_string())?;
            Ok(())
        });

        let manifest_url = format!("{base}/update.json");
        let report = check(&manifest_url, &public, "0.1.0", None)?;
        assert_eq!(report["source_kind"], "remote");
        assert_eq!(report["status"], "update_available");
        ready_rx.recv().map_err(|error| error.to_string())?;

        let destination = directory.path().join("downloads");
        let interrupted = fetch_artifact(
            &manifest_path.to_string_lossy(),
            &public,
            &destination,
            Some("installer"),
            Some("0.2.0"),
            Some("0.1.0"),
        );
        assert!(interrupted.is_err());
        let part = destination.join("Tele-Drive_0.2.0_x64-setup.exe.part");
        assert_eq!(fs::metadata(&part)?.len(), 7_000);

        let resumed = fetch_artifact(
            &manifest_path.to_string_lossy(),
            &public,
            &destination,
            Some("installer"),
            Some("0.2.0"),
            Some("0.1.0"),
        )?;
        assert_eq!(resumed["status"], "downloaded");
        assert_eq!(resumed["resumed_from"], 7_000);
        assert_eq!(resumed["downloaded_bytes"], 33_000);
        assert_eq!(resumed["sha256"], digest);
        assert_eq!(
            range_rx.recv().map_err(|error| error.to_string())?,
            Some("bytes=7000-".into())
        );
        let downloaded = destination.join("Tele-Drive_0.2.0_x64-setup.exe");
        assert_eq!(fs::read(&downloaded)?, payload_bytes);
        assert!(!part.exists());

        let again = fetch_artifact(
            &manifest_path.to_string_lossy(),
            &public,
            &destination,
            Some("installer"),
            None,
            Some("0.1.0"),
        )?;
        assert_eq!(again["status"], "already_present");
        let up_to_date = fetch_artifact(
            &manifest_path.to_string_lossy(),
            &public,
            &destination,
            Some("installer"),
            None,
            Some("0.2.0"),
        )?;
        assert_eq!(up_to_date["status"], "up_to_date");
        server.join().map_err(|_| "server thread panicked")??;

        // A file with the wrong digest is rejected before an update is trusted.
        let bad_dir = directory.path().join("bad");
        fs::create_dir_all(&bad_dir)?;
        let wrong_file = bad_dir.join("Tele-Drive_0.2.0_x64-setup.exe");
        fs::write(&wrong_file, vec![1_u8; payload_bytes.len()])?;
        assert!(
            check(
                &manifest_path.to_string_lossy(),
                &public,
                "0.1.0",
                Some(&bad_dir)
            )
            .is_err()
        );

        // Installing without launching reuses the verified artifact; up-to-date
        // checks do not launch anything.
        let prepared = install_update(
            &manifest_path.to_string_lossy(),
            &public,
            "0.1.0",
            &destination,
            Some("installer"),
            None,
            false,
            true,
        )?;
        assert_eq!(prepared["status"], "already_present");
        assert_eq!(prepared["launched"], false);
        let current = install_update(
            &manifest_path.to_string_lossy(),
            &public,
            "0.2.0",
            &destination,
            Some("installer"),
            None,
            false,
            true,
        )?;
        assert_eq!(current["status"], "up_to_date");
        assert_eq!(current["launched"], false);
        let unsupported = install_update(
            &manifest_path.to_string_lossy(),
            &public,
            "0.1.0",
            &destination,
            Some("portable"),
            None,
            false,
            true,
        );
        assert!(unsupported.is_err());
        Ok(())
    }

    #[test]
    fn installer_arguments_restart_only_detected_silent_nsis_exe() -> Result<(), Box<dyn Error>> {
        let directory = tempfile::tempdir()?;
        let nsis = directory.path().join("Tele-Drive_0.2.0_x64-setup.exe");
        fs::write(&nsis, b"MZ installer stub NullsoftInst setup")?;
        assert_eq!(
            installer_arguments(&nsis, true)?,
            vec!["/S".to_string(), "/UPDATE".to_string(), "/R".to_string()]
        );
        assert!(installer_arguments(&nsis, false)?.is_empty());
        let plain = directory.path().join("other.exe");
        fs::write(&plain, b"MZ other installer")?;
        assert_eq!(installer_arguments(&plain, true)?, vec!["/S".to_string()]);
        let shim = directory.path().join("installer.cmd");
        fs::write(&shim, b"@exit /b 0")?;
        assert_eq!(installer_arguments(&shim, true)?, vec!["/S".to_string()]);
        assert!(installer_arguments(&shim, false)?.is_empty());
        assert!(installer_arguments(&directory.path().join("setup.msi"), true).is_err());
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn verified_installer_launch_passes_silent_flag() -> Result<(), Box<dyn Error>> {
        let directory = tempfile::tempdir()?;
        let script = directory.path().join("installer.cmd");
        fs::write(&script, "@echo %1> \"%~dp0launched.txt\"\r\n@exit /b 0\r\n")?;
        let process_id = launch_installer(&script, true)?;
        assert!(process_id > 0);
        let marker = directory.path().join("launched.txt");
        for _ in 0..100 {
            if marker.exists() {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let content = fs::read_to_string(&marker)?;
        assert_eq!(content.trim(), "/S");
        Ok(())
    }
}
