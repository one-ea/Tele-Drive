//! Portable remote references without sessions, credentials or staging paths.

use crate::{
    i18n::{Locale, message},
    telegram,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    error::Error,
    fs::{self, File},
    io::Read,
    path::Path,
};

const LIMIT: u64 = 8 * 1024 * 1024;

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Package {
    format: String,
    version: u32,
    files: Vec<RemoteFile>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    directories: Vec<String>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RemoteFile {
    name: String,
    chat_id: String,
    message_id: String,
    sha256: String,
    multipart: bool,
    content_sha256: String,
    #[serde(default)]
    encrypted: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Catalogue {
    format: String,
    version: u32,
    entries: Vec<CatalogueEntry>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    directories: Vec<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct CatalogueEntry {
    path: String,
    version: u64,
    reference: RemoteFile,
}

fn validate_virtual_path(path: &str) -> Result<(), Box<dyn Error>> {
    if !path.starts_with('/') || path.len() > 4096 || path == "/" {
        return Err(message("error.recovery_package").into());
    }
    for component in path[1..].split('/') {
        let package = Package {
            directories: vec![],
            format: "tele-drive-recovery".into(),
            version: 1,
            files: vec![RemoteFile {
                name: component.into(),
                chat_id: "-1".into(),
                message_id: "1".into(),
                sha256: "a".repeat(64),
                content_sha256: "a".repeat(64),
                multipart: false,
                encrypted: false,
            }],
        };
        validate(&package)?;
    }
    Ok(())
}

/// Internal multipart upload staging directories are never user-visible
/// folders and must not be exported into portable catalogues.
fn is_internal_directory(path: &str) -> bool {
    path.eq_ignore_ascii_case("/.multipart")
        || path.to_ascii_lowercase().starts_with("/.multipart/")
}

fn load_catalogue(path: &Path) -> Result<Catalogue, Box<dyn Error>> {
    let catalogue: Catalogue =
        serde_json::from_slice(&read(path)?).map_err(|_| message("error.recovery_package"))?;
    if catalogue.format != "tele-drive-catalogue"
        || catalogue.version != 1
        || catalogue.entries.len() > 10000
    {
        return Err(message("error.recovery_package").into());
    }
    let mut versions = BTreeSet::new();
    for entry in &catalogue.entries {
        validate_virtual_path(&entry.path)?;
        if entry.version == 0 || !versions.insert((entry.path.to_lowercase(), entry.version)) {
            return Err(message("error.recovery_package").into());
        }
        let reference = serde_json::from_value(serde_json::to_value(&entry.reference)?)?;
        validate(&Package {
            directories: vec![],
            format: "tele-drive-recovery".into(),
            version: 1,
            files: vec![reference],
        })?;
    }
    let paths: BTreeSet<_> = catalogue
        .entries
        .iter()
        .map(|entry| entry.path.to_lowercase())
        .collect();
    for path in &paths {
        let mut prefix = path.as_str();
        while let Some((parent, _)) = prefix.rsplit_once('/') {
            if paths.contains(parent) {
                return Err(message("error.recovery_package").into());
            }
            prefix = parent;
        }
    }
    let mut directories = BTreeSet::new();
    for directory in &catalogue.directories {
        validate_virtual_path(directory)?;
        let key = directory.to_lowercase();
        if !directories.insert(key.clone())
            || paths
                .iter()
                .any(|file| key == *file || key.starts_with(&(file.clone() + "/")))
        {
            return Err(message("error.recovery_package").into());
        }
    }
    if directories.len() > 10000 {
        return Err(message("error.recovery_package").into());
    }
    Ok(catalogue)
}

pub fn catalogue_add(
    catalogue: &Path,
    path: &str,
    receipt: &Path,
) -> Result<Value, Box<dyn Error>> {
    validate_virtual_path(path)?;
    let mut lock_name = catalogue.as_os_str().to_os_string();
    lock_name.push(".lock");
    let lock = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(Path::new(&lock_name))?;
    lock.try_lock().map_err(|_| message("error.receipt_busy"))?;
    let mut index = if catalogue.exists() {
        load_catalogue(catalogue)?
    } else {
        Catalogue {
            directories: vec![],
            format: "tele-drive-catalogue".into(),
            version: 1,
            entries: vec![],
        }
    };
    let parent = catalogue
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let temporary = tempfile::tempdir_in(parent)?;
    let package_path = temporary.path().join("reference.json");
    export(&[receipt.to_path_buf()], &package_path)?;
    let mut package = load(&package_path)?;
    let reference = package
        .files
        .pop()
        .ok_or_else(|| message("error.recovery_package"))?;
    let key = path.to_lowercase();
    if index.directories.iter().any(|directory| {
        let directory = directory.to_lowercase();
        directory == key || directory.starts_with(&(key.clone() + "/"))
    }) {
        return Err(message("error.conflict").into());
    }
    for entry in &index.entries {
        let existing = entry.path.to_lowercase();
        if existing.starts_with(&(key.clone() + "/")) || key.starts_with(&(existing + "/")) {
            return Err(message("error.conflict").into());
        }
    }
    if let Some(existing) = index.entries.iter().find(|entry| {
        entry.path.to_lowercase() == key
            && entry.reference.chat_id == reference.chat_id
            && entry.reference.message_id == reference.message_id
            && entry.reference.multipart == reference.multipart
            && entry.reference.encrypted == reference.encrypted
            && entry
                .reference
                .sha256
                .eq_ignore_ascii_case(&reference.sha256)
            && entry
                .reference
                .content_sha256
                .eq_ignore_ascii_case(&reference.content_sha256)
    }) {
        return Ok(
            json!({"status":"already_registered","path":existing.path,"version":existing.version}),
        );
    }
    let version = index
        .entries
        .iter()
        .filter(|entry| entry.path.to_lowercase() == key)
        .map(|entry| entry.version)
        .max()
        .unwrap_or(0)
        .checked_add(1)
        .ok_or_else(|| message("error.recovery_package"))?;
    index.entries.push(CatalogueEntry {
        path: path.into(),
        version,
        reference,
    });
    if index.entries.len() > 10000 {
        return Err(message("error.recovery_package").into());
    }
    let value = serde_json::to_value(index)?;
    if serde_json::to_vec(&value)?.len() as u64 > LIMIT {
        return Err(message("error.recovery_package").into());
    }
    crate::telegram::save_metadata(catalogue, &value)?;
    Ok(json!({"status":"registered","path":path,"version":version}))
}

pub fn catalogue_list(path: &Path) -> Result<Value, Box<dyn Error>> {
    Ok(serde_json::to_value(load_catalogue(path)?)?)
}

pub fn catalogue_directories(catalogue: &Path, root: &Path) -> Result<Value, Box<dyn Error>> {
    let mut lock_name = catalogue.as_os_str().to_os_string();
    lock_name.push(".lock");
    let lock = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(Path::new(&lock_name))?;
    lock.try_lock().map_err(|_| message("error.receipt_busy"))?;
    let mut index = load_catalogue(catalogue)?;
    let engine = tele_drive_core::Engine::open(root)?;
    let mut directories: std::collections::BTreeMap<_, _> = index
        .directories
        .into_iter()
        .map(|p| (p.to_lowercase(), p))
        .collect();
    for entry in engine.directories()? {
        if is_internal_directory(&entry.path) {
            continue;
        }
        validate_virtual_path(&entry.path)?;
        let key = entry.path.to_lowercase();
        if index.entries.iter().any(|file| {
            key == file.path.to_lowercase() || key.starts_with(&(file.path.to_lowercase() + "/"))
        }) {
            return Err(message("error.conflict").into());
        }
        directories.entry(key).or_insert(entry.path);
    }
    if directories.len() > 10000 {
        return Err(message("error.recovery_package").into());
    }
    index.directories = directories.into_values().collect();
    let count = index.directories.len();
    let value = serde_json::to_value(index)?;
    if serde_json::to_vec(&value)?.len() as u64 > LIMIT {
        return Err(message("error.recovery_package").into());
    }
    crate::telegram::save_metadata(catalogue, &value)?;
    Ok(json!({"status":"directories_registered","directories":count}))
}

pub fn catalogue_move(
    catalogue: &Path,
    source: &str,
    destination: &str,
) -> Result<Value, Box<dyn Error>> {
    validate_virtual_path(source)?;
    validate_virtual_path(destination)?;
    let mut lock_name = catalogue.as_os_str().to_os_string();
    lock_name.push(".lock");
    let lock = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(Path::new(&lock_name))?;
    lock.try_lock().map_err(|_| message("error.receipt_busy"))?;
    let mut index = load_catalogue(catalogue)?;
    let source_key = source.to_lowercase();
    let destination_key = destination.to_lowercase();
    let is_tree = index.directories.iter().any(|path| {
        let key = path.to_lowercase();
        key == source_key || key.starts_with(&(source_key.clone() + "/"))
    }) || index.entries.iter().any(|entry| {
        entry
            .path
            .to_lowercase()
            .starts_with(&(source_key.clone() + "/"))
    });
    if is_tree {
        return move_catalogue_tree(catalogue, index, source, destination);
    }
    if index.directories.iter().any(|directory| {
        let key = directory.to_lowercase();
        key == destination_key || key.starts_with(&(destination_key.clone() + "/"))
    }) {
        return Err(message("error.conflict").into());
    }
    if !index
        .entries
        .iter()
        .any(|entry| entry.path.to_lowercase() == source_key)
    {
        return Err(message("error.not_found").into());
    }
    for entry in &index.entries {
        let existing = entry.path.to_lowercase();
        if existing == source_key {
            continue;
        }
        if existing == destination_key
            || existing.starts_with(&(destination_key.clone() + "/"))
            || destination_key.starts_with(&(existing + "/"))
        {
            return Err(message("error.conflict").into());
        }
    }
    let mut moved = 0;
    for entry in &mut index.entries {
        if entry.path.to_lowercase() == source_key {
            entry.path = destination.into();
            moved += 1;
        }
    }
    crate::telegram::save_metadata(catalogue, &serde_json::to_value(index)?)?;
    Ok(json!({"status":"moved","path":destination,"versions":moved,"content_reuploaded":false}))
}

fn move_catalogue_tree(
    catalogue: &Path,
    mut index: Catalogue,
    source: &str,
    destination: &str,
) -> Result<Value, Box<dyn Error>> {
    let source_key = source.to_lowercase();
    let destination_key = destination.to_lowercase();
    let belongs = |path: &str| {
        let key = path.to_lowercase();
        key == source_key || key.starts_with(&(source_key.clone() + "/"))
    };
    if destination_key.starts_with(&(source_key.clone() + "/")) {
        return Err(message("error.conflict").into());
    }
    for path in index
        .directories
        .iter()
        .chain(index.entries.iter().map(|entry| &entry.path))
    {
        if belongs(path) {
            continue;
        }
        let key = path.to_lowercase();
        if key == destination_key || key.starts_with(&(destination_key.clone() + "/")) {
            return Err(message("error.conflict").into());
        }
    }
    for entry in &index.entries {
        if !belongs(&entry.path) && destination_key.starts_with(&(entry.path.to_lowercase() + "/"))
        {
            return Err(message("error.conflict").into());
        }
    }
    let depth = source.trim_start_matches('/').split('/').count();
    let remap = |path: &str| {
        let suffix = path
            .trim_start_matches('/')
            .split('/')
            .skip(depth)
            .collect::<Vec<_>>()
            .join("/");
        if suffix.is_empty() {
            destination.to_owned()
        } else {
            format!("{destination}/{suffix}")
        }
    };
    let mut versions = 0;
    let mut directories = 0;
    for entry in &mut index.entries {
        if belongs(&entry.path) {
            entry.path = remap(&entry.path);
            validate_virtual_path(&entry.path)?;
            versions += 1;
        }
    }
    for path in &mut index.directories {
        if belongs(path) {
            *path = remap(path);
            validate_virtual_path(path)?;
            directories += 1;
        }
    }
    let value = serde_json::to_value(index)?;
    if serde_json::to_vec(&value)?.len() as u64 > LIMIT {
        return Err(message("error.recovery_package").into());
    }
    crate::telegram::save_metadata(catalogue, &value)?;
    Ok(
        json!({"status":"moved","path":destination,"versions":versions,"directories":directories,"content_reuploaded":false}),
    )
}

pub struct StoreEncryption<'a> {
    pub key: &'a [u8; 32],
    pub chunk_size: usize,
}

pub struct StoreRequest<'a> {
    pub space: &'a Path,
    pub catalogue: &'a Path,
    pub path: &'a str,
    pub receipt: &'a Path,
    pub source: &'a Path,
    pub part_size: u64,
    pub encryption: Option<StoreEncryption<'a>>,
}

fn sha256_path(path: &Path) -> Result<(u64, String), Box<dyn Error>> {
    use sha2::{Digest, Sha256};
    let mut input = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = [0_u8; 65536];
    let mut size = 0_u64;
    loop {
        let count = input.read(&mut buffer)?;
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
        .collect();
    Ok((size, digest))
}

pub fn store(
    library: &Path,
    root: &Path,
    request: StoreRequest<'_>,
    locale: Locale,
) -> Result<Value, Box<dyn Error>> {
    validate_virtual_path(request.path)?;
    let relative = request.path.trim_start_matches('/');
    let (directory, _) = relative
        .split_once('/')
        .ok_or_else(|| message("error.topic_name"))?;
    if request.catalogue.exists() {
        let index = load_catalogue(request.catalogue)?;
        let key = request.path.to_lowercase();
        if index.entries.iter().any(|entry| {
            let existing = entry.path.to_lowercase();
            existing.starts_with(&(key.clone() + "/")) || key.starts_with(&(existing + "/"))
        }) {
            return Err(message("error.conflict").into());
        }
    }
    // The receipt binds a logical destination before the upload. Retrying an
    // index commit must never register its content under a different path.
    let mut intent_name = request.receipt.as_os_str().to_os_string();
    intent_name.push(".store.json");
    let intent_path = Path::new(&intent_name);
    let mut lock_name = intent_name.clone();
    lock_name.push(".lock");
    let lock = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(Path::new(&lock_name))?;
    lock.try_lock().map_err(|_| message("error.receipt_busy"))?;
    let catalogue_parent = request
        .catalogue
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let catalogue = catalogue_parent.canonicalize()?.join(
        request
            .catalogue
            .file_name()
            .ok_or_else(|| message("error.recovery_package"))?,
    );
    let intent =
        json!({"format":"tele-drive-store","version":1,"path":request.path,"catalogue":catalogue});
    if intent_path.exists() {
        let previous: Value = serde_json::from_slice(&read(intent_path)?)?;
        if previous != intent {
            return Err(message("error.receipt_mismatch").into());
        }
    } else {
        crate::telegram::save_metadata(intent_path, &intent)?;
    }
    let mut marker_name = request.receipt.as_os_str().to_os_string();
    marker_name.push(".encrypted.json");
    let marker_path = Path::new(&marker_name);
    if request.receipt.exists() {
        let receipt: Value = serde_json::from_slice(&read(request.receipt)?)?;
        if receipt["status"] == "uploaded" {
            let receipt_encrypted = receipt["encrypted"].as_bool().unwrap_or(false);
            if receipt_encrypted != request.encryption.is_some()
                || (receipt_encrypted
                    && receipt["plaintext_sha256"].as_str().is_none_or(|value| {
                        value.len() != 64 || !value.bytes().all(|byte| byte.is_ascii_hexdigit())
                    }))
            {
                return Err(message("error.receipt_mismatch").into());
            }
            let (chat, target) = telegram::directory_target(request.space, directory)?;
            let multipart = receipt["manifest"].is_object();
            let valid_upload = if multipart {
                receipt["version"] == 1
                    && receipt["manifest"]["remote_part_size"] == request.part_size
                    && receipt["manifest_message_id"]
                        .as_str()
                        .is_some_and(|value| !value.is_empty())
                    && receipt["manifest_sha256"].as_str().is_some_and(|value| {
                        value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
                    })
            } else {
                receipt["version"] == 2
                    && receipt["message_id"]
                        .as_str()
                        .is_some_and(|value| !value.is_empty())
                    && receipt["sha256"].as_str().is_some_and(|value| {
                        value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
                    })
            };
            if !valid_upload
                || receipt["chat_id"]
                    .as_str()
                    .and_then(|value| value.parse::<i64>().ok())
                    != Some(chat)
                || receipt["directory_target"] != target
            {
                return Err(message("error.receipt_mismatch").into());
            }
            // A completed store operation may have been moved in the catalogue.
            // Replaying its old intent must not resurrect the previous path.
            if request.catalogue.exists() {
                let index = load_catalogue(request.catalogue)?;
                let message_key = if multipart {
                    "manifest_message_id"
                } else {
                    "message_id"
                };
                let sha_key = if multipart {
                    "manifest_sha256"
                } else {
                    "sha256"
                };
                if let Some(existing) = index.entries.iter().find(|entry| {
                    entry.reference.multipart == multipart
                        && entry.reference.chat_id
                            == receipt["chat_id"].as_str().unwrap_or_default()
                        && entry.reference.message_id
                            == receipt[message_key].as_str().unwrap_or_default()
                        && entry.reference.sha256 == receipt[sha_key].as_str().unwrap_or_default()
                }) {
                    catalogue_import_local(request.catalogue, root)?;
                    return Ok(
                        json!({"status":"stored","upload":receipt,"remote_checked":false,
                        "registration":{"status":"already_registered","path":existing.path,"version":existing.version}}),
                    );
                }
            }
            let registration = catalogue_add(request.catalogue, request.path, request.receipt)?;
            catalogue_import_local(request.catalogue, root)?;
            return Ok(
                json!({"status":"stored","upload":receipt,"registration":registration,"remote_checked":false}),
            );
        }
    }
    let report = if let Some(encryption) = request.encryption.as_ref() {
        let (plain_size, plain_sha256) = sha256_path(request.source)?;
        if marker_path.exists() {
            let marker: Value = serde_json::from_slice(&read(marker_path)?)?;
            if marker["plaintext_sha256"] != plain_sha256.as_str()
                || marker["plaintext_size"] != plain_size
            {
                return Err(message("error.source_changed").into());
            }
        } else {
            if request.receipt.exists() {
                return Err(message("error.receipt_mismatch").into());
            }
            crate::telegram::save_metadata(
                marker_path,
                &json!({
                    "format": "tele-drive-encrypted-store",
                    "version": 1,
                    "plaintext_sha256": plain_sha256,
                    "plaintext_size": plain_size
                }),
            )?;
        }
        let telegram_dir = root.join("telegram");
        fs::create_dir_all(&telegram_dir)?;
        let temporary = tempfile::tempdir_in(&telegram_dir)?;
        let encrypted_path = temporary.path().join("encrypted.bin");
        let encryption_report = tele_drive_core::crypto::encrypt_file(
            encryption.key,
            request.source,
            &encrypted_path,
            encryption.chunk_size,
        )?;
        if encryption_report.original_size != plain_size {
            return Err(message("error.source_changed").into());
        }
        telegram::directory_multipart_upload(
            library,
            root,
            telegram::DirectoryMultipartUpload {
                space: request.space,
                directory,
                source: &encrypted_path,
                receipt: request.receipt,
                part_size: request.part_size,
            },
            locale,
        )?;
        let mut receipt_value: Value = serde_json::from_slice(&read(request.receipt)?)?;
        receipt_value["encrypted"] = true.into();
        receipt_value["plaintext_sha256"] = plain_sha256.into();
        receipt_value["plaintext_size"] = plain_size.into();
        crate::telegram::save_metadata(request.receipt, &receipt_value)?;
        let _ = fs::remove_file(marker_path);
        receipt_value
    } else {
        if marker_path.exists() {
            return Err(message("error.receipt_mismatch").into());
        }
        let direct_single = crate::cache::policy(root)?.upload_mode
            == crate::cache::UploadMode::Direct
            && fs::symlink_metadata(request.source).is_ok_and(|metadata| {
                metadata.file_type().is_file() && metadata.len() <= request.part_size
            });
        if direct_single {
            if request.receipt.exists() {
                return Err(message("error.receipt_mismatch").into());
            }
            telegram::directory_upload(
                library,
                root,
                request.space,
                directory,
                request.source,
                request.receipt,
                locale,
            )?;
            serde_json::from_slice(&read(request.receipt)?)?
        } else {
            telegram::directory_multipart_upload(
                library,
                root,
                telegram::DirectoryMultipartUpload {
                    space: request.space,
                    directory,
                    source: request.source,
                    receipt: request.receipt,
                    part_size: request.part_size,
                },
                locale,
            )?
        }
    };
    let registration = catalogue_add(request.catalogue, request.path, request.receipt)?;
    catalogue_import_local(request.catalogue, root)?;
    Ok(json!({"status":"stored","upload":report,"registration":registration}))
}

pub fn catalogue_publish(
    library: &Path,
    root: &Path,
    catalogue: &Path,
    chat: i64,
    receipt: &Path,
    locale: Locale,
) -> Result<Value, Box<dyn Error>> {
    // Copy one validated snapshot. Concurrent registrations cannot change the
    // exact bytes that are being uploaded after validation.
    let index = load_catalogue(catalogue)?;
    let snapshot = tempfile::tempdir()?;
    let path = snapshot.path().join("tele-drive-catalogue-v1.json");
    fs::write(&path, serde_json::to_vec(&index)?)?;
    telegram::upload(library, root, chat, &path, receipt, locale)
}

pub fn validate_catalogue_snapshot(path: &Path) -> Result<(), Box<dyn Error>> {
    load_catalogue(path).map(|_| ())
}

pub fn catalogue_fetch(
    library: &Path,
    root: &Path,
    package: &Path,
    output: &Path,
    locale: Locale,
) -> Result<Value, Box<dyn Error>> {
    // The confirmed publication receipt supplies the expected snapshot digest.
    let receipt: Value = serde_json::from_slice(&read(package)?)?;
    if receipt["version"] != 2 || receipt["status"] != "uploaded" {
        return Err(message("error.recovery_package").into());
    }
    let chat = receipt["chat_id"]
        .as_str()
        .and_then(|v| v.parse::<i64>().ok())
        .filter(|id| *id != 0)
        .ok_or_else(|| message("error.recovery_package"))?;
    let id = receipt["message_id"]
        .as_str()
        .and_then(|v| v.parse::<i64>().ok())
        .filter(|id| *id > 0)
        .ok_or_else(|| message("error.recovery_package"))?;
    let sha = receipt["sha256"]
        .as_str()
        .ok_or_else(|| message("error.recovery_package"))?;
    if receipt["size"].as_u64().is_none_or(|size| size > LIMIT) {
        return Err(message("error.recovery_package").into());
    }
    if output.exists() {
        return Err(message("error.recovery_destination").into());
    }
    let parent = output
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let temporary = tempfile::tempdir_in(parent)?;
    let path = temporary.path().join("catalogue.json");
    telegram::download_metadata(library, root, chat, id, sha, &path, locale)?;
    let index = load_catalogue(&path)?;
    let mut destination = tempfile::NamedTempFile::new_in(parent)?;
    std::io::copy(&mut File::open(&path)?, destination.as_file_mut())?;
    destination.as_file().sync_all()?;
    destination.persist_noclobber(output)?;
    Ok(json!({"status":"catalogue_restored","entries":index.entries.len()}))
}

pub fn catalogue_export(path: &Path, output: &Path) -> Result<Value, Box<dyn Error>> {
    let catalogue = load_catalogue(path)?;
    let mut latest = std::collections::BTreeMap::new();
    for entry in catalogue.entries {
        let key = entry.path.to_lowercase();
        if latest
            .get(&key)
            .is_none_or(|existing: &CatalogueEntry| existing.version < entry.version)
        {
            latest.insert(key, entry);
        }
    }
    let mut files = Vec::new();
    for entry in latest.into_values() {
        let mut reference = entry.reference;
        reference.name = entry.path.trim_start_matches('/').into();
        files.push(reference);
    }
    let package = Package {
        directories: catalogue
            .directories
            .into_iter()
            .map(|path| path.trim_start_matches('/').to_owned())
            .collect(),
        format: "tele-drive-recovery".into(),
        version: 2,
        files,
    };
    validate(&package)?;
    let parent = output
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let mut temporary = tempfile::NamedTempFile::new_in(parent)?;
    use std::io::Write;
    let bytes = serde_json::to_vec_pretty(&package)?;
    if bytes.len() as u64 > LIMIT {
        return Err(message("error.recovery_package").into());
    }
    temporary.write_all(&bytes)?;
    temporary.as_file().sync_all()?;
    temporary.persist_noclobber(output)?;
    Ok(json!({"status":"exported","files":package.files.len(),"original_paths_preserved":true}))
}

pub fn catalogue_import_local(path: &Path, root: &Path) -> Result<Value, Box<dyn Error>> {
    let catalogue = load_catalogue(path)?;
    let versions = catalogue
        .entries
        .into_iter()
        .map(|entry| {
            Ok(tele_drive_core::RemoteVersion {
                path: entry.path,
                version: entry.version,
                chat_id: entry.reference.chat_id.parse()?,
                message_id: entry.reference.message_id.parse()?,
                sha256: entry.reference.sha256,
                content_sha256: entry.reference.content_sha256,
                multipart: entry.reference.multipart,
                encrypted: entry.reference.encrypted,
            })
        })
        .collect::<Result<Vec<_>, Box<dyn Error>>>()?;
    let mut engine = tele_drive_core::Engine::open(root)?;
    let current = engine.remote_versions()?;
    for incoming in &versions {
        if let Some(existing) = current.iter().find(|existing| {
            existing.chat_id == incoming.chat_id
                && existing.message_id == incoming.message_id
                && existing.sha256.eq_ignore_ascii_case(&incoming.sha256)
                && existing
                    .content_sha256
                    .eq_ignore_ascii_case(&incoming.content_sha256)
                && existing.multipart == incoming.multipart
                && existing.path.to_lowercase() != incoming.path.to_lowercase()
        }) {
            engine.move_remote_path(&existing.path, &incoming.path)?;
        }
    }
    engine.import_remote_index(&catalogue.directories, &versions)?;
    Ok(
        json!({"status":"imported","versions":versions.len(),"directories":engine.directories()?.len(),"bindings":engine.directory_bindings()?.len()}),
    )
}

fn build_local_catalogue(engine: &tele_drive_core::Engine) -> Result<Catalogue, Box<dyn Error>> {
    let entries = engine
        .remote_versions()?
        .into_iter()
        .map(|version| CatalogueEntry {
            reference: RemoteFile {
                name: version.path.rsplit('/').next().unwrap_or_default().into(),
                chat_id: version.chat_id.to_string(),
                message_id: version.message_id.to_string(),
                sha256: version.sha256,
                content_sha256: version.content_sha256,
                multipart: version.multipart,
                encrypted: version.encrypted,
            },
            path: version.path,
            version: version.version,
        })
        .collect::<Vec<_>>();
    let mut directories = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for path in engine
        .directories()?
        .into_iter()
        .map(|directory| directory.path)
        .chain(
            engine
                .directory_bindings()?
                .into_iter()
                .map(|binding| binding.logical_path),
        )
    {
        if is_internal_directory(&path) {
            continue;
        }
        if seen.insert(path.to_lowercase()) {
            directories.push(path);
        }
    }
    Ok(Catalogue {
        format: "tele-drive-catalogue".into(),
        version: 1,
        entries,
        directories,
    })
}

pub fn catalogue_export_local(root: &Path, output: &Path) -> Result<Value, Box<dyn Error>> {
    let engine = tele_drive_core::Engine::open(root)?;
    let index = build_local_catalogue(&engine)?;
    let bytes = serde_json::to_vec_pretty(&index)?;
    if bytes.len() as u64 > LIMIT {
        return Err(message("error.recovery_package").into());
    }
    use std::io::Write;
    let parent = output
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let mut temporary = tempfile::NamedTempFile::new_in(parent)?;
    temporary.write_all(&bytes)?;
    load_catalogue(temporary.path())?;
    temporary.as_file().sync_all()?;
    temporary.persist_noclobber(output)?;
    Ok(
        json!({"status":"exported","versions":index.entries.len(),"directories":index.directories.len(),"bindings":engine.directory_bindings()?.len()}),
    )
}

/// Export the latest remote versions from an already-open engine as a portable
/// recovery package, atomically replacing an existing package when requested.
pub fn export_local_recovery_package(
    engine: &tele_drive_core::Engine,
    output: &Path,
    overwrite: bool,
) -> Result<Value, Box<dyn Error>> {
    let index = build_local_catalogue(engine)?;
    let mut latest = std::collections::BTreeMap::new();
    for entry in index.entries {
        let key = entry.path.to_lowercase();
        if latest
            .get(&key)
            .is_none_or(|existing: &CatalogueEntry| existing.version < entry.version)
        {
            latest.insert(key, entry);
        }
    }
    let mut files = Vec::new();
    for entry in latest.into_values() {
        let mut reference = entry.reference;
        reference.name = entry.path.trim_start_matches('/').into();
        files.push(reference);
    }
    let package = Package {
        directories: index
            .directories
            .iter()
            .map(|path| path.trim_start_matches('/').to_owned())
            .collect(),
        format: "tele-drive-recovery".into(),
        version: 2,
        files,
    };
    validate(&package)?;
    let bytes = serde_json::to_vec_pretty(&package)?;
    if bytes.len() as u64 > LIMIT {
        return Err(message("error.recovery_package").into());
    }
    use std::io::Write;
    let parent = output
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;
    let mut temporary = tempfile::NamedTempFile::new_in(parent)?;
    temporary.write_all(&bytes)?;
    temporary.as_file().sync_all()?;
    if overwrite {
        temporary
            .persist(output)
            .map_err(|error| -> Box<dyn Error> { error.error.into() })?;
    } else {
        temporary.persist_noclobber(output)?;
    }
    Ok(json!({
        "status": "exported",
        "files": package.files.len(),
        "directories": index.directories.len(),
        "output": output
    }))
}

pub fn catalogue_export_version(
    catalogue: &Path,
    output: &Path,
    path: &str,
    version: u64,
) -> Result<Value, Box<dyn Error>> {
    validate_virtual_path(path)?;
    let catalogue = load_catalogue(catalogue)?;
    let key = path.to_lowercase();
    let entry = catalogue
        .entries
        .into_iter()
        .find(|entry| entry.path.to_lowercase() == key && entry.version == version)
        .ok_or_else(|| message("error.not_found"))?;
    let mut reference = entry.reference;
    reference.name = entry.path.trim_start_matches('/').into();
    let package = Package {
        format: "tele-drive-recovery".into(),
        version: 2,
        files: vec![reference],
        directories: vec![],
    };
    validate(&package)?;
    let parent = output
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let mut temporary = tempfile::NamedTempFile::new_in(parent)?;
    use std::io::Write;
    let bytes = serde_json::to_vec_pretty(&package)?;
    if bytes.len() as u64 > LIMIT {
        return Err(message("error.recovery_package").into());
    }
    temporary.write_all(&bytes)?;
    temporary.as_file().sync_all()?;
    temporary.persist_noclobber(output)?;
    Ok(
        json!({"status":"exported","files":1,"path":entry.path,"file_version":version,"original_paths_preserved":true}),
    )
}

fn read(path: &Path) -> Result<Vec<u8>, Box<dyn Error>> {
    let mut bytes = Vec::new();
    File::open(path)?.take(LIMIT + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > LIMIT {
        return Err(message("error.recovery_package").into());
    }
    Ok(bytes)
}

fn validate(package: &Package) -> Result<(), Box<dyn Error>> {
    if package.version == 2 && package.format == "tele-drive-recovery" {
        if (package.files.is_empty() && package.directories.is_empty())
            || package.files.len() > 10_000
            || package.directories.len() > 10000
        {
            return Err(message("error.recovery_package").into());
        }
        let mut names = BTreeSet::new();
        for file in &package.files {
            if file.name.starts_with('/')
                || file.name.len() > 4096
                || !names.insert(file.name.to_lowercase())
            {
                return Err(message("error.recovery_package").into());
            }
            for component in file.name.split('/') {
                let mut reference: RemoteFile =
                    serde_json::from_value(serde_json::to_value(file)?)?;
                reference.name = component.into();
                validate(&Package {
                    directories: vec![],
                    format: package.format.clone(),
                    version: 1,
                    files: vec![reference],
                })?;
            }
        }
        for name in &names {
            let mut prefix = name.as_str();
            while let Some((parent, _)) = prefix.rsplit_once('/') {
                if names.contains(parent) {
                    return Err(message("error.recovery_package").into());
                }
                prefix = parent;
            }
        }
        let mut directories = BTreeSet::new();
        for directory in &package.directories {
            if directory.starts_with('/') || !directories.insert(directory.to_lowercase()) {
                return Err(message("error.recovery_package").into());
            }
            validate_virtual_path(&format!("/{directory}"))?;
            let key = directory.to_lowercase();
            if names
                .iter()
                .any(|file| key == *file || key.starts_with(&(file.clone() + "/")))
            {
                return Err(message("error.recovery_package").into());
            }
        }
        return Ok(());
    }
    if package.format != "tele-drive-recovery"
        || package.version != 1
        || package.files.is_empty()
        || package.files.len() > 10_000
        || !package.directories.is_empty()
    {
        return Err(message("error.recovery_package").into());
    }
    let mut names = BTreeSet::new();
    for file in &package.files {
        let path = Path::new(&file.name);
        if file.name.is_empty()
            || file.name.len() > 200
            || path.components().count() != 1
            || matches!(file.name.as_str(), "." | "..")
            || file.name.ends_with(['.', ' '])
            || file
                .name
                .chars()
                .any(|c| c.is_control() || "\\/:*?\"<>|".contains(c))
            || !names.insert(file.name.to_lowercase())
            || matches!(
                file.name.to_ascii_lowercase().as_str(),
                ".tele-drive-recovery-report.json" | ".tele-drive-recovery.lock"
            )
            || file.chat_id.parse::<i64>().ok().is_none_or(|id| id == 0)
            || file.message_id.parse::<i64>().ok().is_none_or(|id| id <= 0)
            || file.sha256.len() != 64
            || !file.sha256.bytes().all(|b| b.is_ascii_hexdigit())
            || file.content_sha256.len() != 64
            || !file.content_sha256.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err(message("error.recovery_package").into());
        }
        if !file.multipart
            && !file.encrypted
            && !file.sha256.eq_ignore_ascii_case(&file.content_sha256)
        {
            return Err(message("error.recovery_package").into());
        }
        let base = file
            .name
            .split('.')
            .next()
            .unwrap_or_default()
            .to_ascii_uppercase();
        if matches!(base.as_str(), "CON" | "PRN" | "AUX" | "NUL")
            || (base.len() == 4
                && (base.starts_with("COM") || base.starts_with("LPT"))
                && matches!(base.as_bytes()[3], b'1'..=b'9'))
        {
            return Err(message("error.recovery_package").into());
        }
    }
    Ok(())
}

pub fn export(receipts: &[std::path::PathBuf], output: &Path) -> Result<Value, Box<dyn Error>> {
    let mut files = Vec::new();
    for (index, path) in receipts.iter().enumerate() {
        let receipt: Value = serde_json::from_slice(&read(path)?)?;
        if receipt["status"] != "uploaded" {
            return Err(message("error.recovery_package").into());
        }
        let multipart = receipt["version"] == 1 && receipt["manifest"].is_object();
        if !multipart && receipt["version"] != 2 {
            return Err(message("error.recovery_package").into());
        }
        let encrypted = receipt["encrypted"].as_bool().unwrap_or(false);
        let content_sha256 = if encrypted {
            receipt["plaintext_sha256"]
                .as_str()
                .filter(|value| {
                    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
                })
                .ok_or_else(|| message("error.recovery_package"))?
                .to_string()
        } else {
            (if multipart {
                &receipt["manifest"]["file_sha256"]
            } else {
                &receipt["sha256"]
            })
            .as_str()
            .ok_or_else(|| message("error.recovery_package"))?
            .to_string()
        };
        files.push(RemoteFile {
            // Receipt formats do not yet carry trustworthy original names.
            name: format!("recovered-{:06}.bin", index + 1),
            chat_id: receipt["chat_id"]
                .as_str()
                .ok_or_else(|| message("error.recovery_package"))?
                .into(),
            message_id: receipt[if multipart {
                "manifest_message_id"
            } else {
                "message_id"
            }]
            .as_str()
            .ok_or_else(|| message("error.recovery_package"))?
            .into(),
            sha256: receipt[if multipart {
                "manifest_sha256"
            } else {
                "sha256"
            }]
            .as_str()
            .ok_or_else(|| message("error.recovery_package"))?
            .into(),
            multipart,
            content_sha256,
            encrypted,
        });
    }
    let package = Package {
        directories: vec![],
        format: "tele-drive-recovery".into(),
        version: 1,
        files,
    };
    validate(&package)?;
    let bytes = serde_json::to_vec_pretty(&package)?;
    if bytes.len() as u64 > LIMIT {
        return Err(message("error.recovery_package").into());
    }
    let parent = output
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let mut temporary = tempfile::NamedTempFile::new_in(parent)?;
    use std::io::Write;
    temporary.write_all(&bytes)?;
    temporary.as_file().sync_all()?;
    temporary.persist_noclobber(output)?;
    Ok(
        json!({"status":"exported","files":package.files.len(),"contains_content":false,"contains_secrets":false}),
    )
}

fn load(path: &Path) -> Result<Package, Box<dyn Error>> {
    let package =
        serde_json::from_slice(&read(path)?).map_err(|_| message("error.recovery_package"))?;
    validate(&package)?;
    Ok(package)
}

pub fn inspect(path: &Path) -> Result<Value, Box<dyn Error>> {
    Ok(serde_json::to_value(load(path)?)?)
}

pub fn restore(
    library: &Path,
    root: &Path,
    package: &Path,
    destination: &Path,
    locale: Locale,
) -> Result<Value, Box<dyn Error>> {
    let key = crate::encryption::unlock_from_env(root)?;
    restore_with_key(library, root, package, destination, key.as_ref(), locale)
}

pub fn restore_with_key(
    library: &Path,
    root: &Path,
    package: &Path,
    destination: &Path,
    key: Option<&[u8; 32]>,
    locale: Locale,
) -> Result<Value, Box<dyn Error>> {
    let package = load(package)?;
    if package.files.iter().any(|file| file.encrypted) && key.is_none() {
        return Err(message("error.vault_material").into());
    }
    fs::create_dir_all(destination)?;
    let destination = destination.canonicalize()?;
    let report_path = destination.join(".tele-drive-recovery-report.json");
    if fs::symlink_metadata(&report_path).is_ok_and(|metadata| !metadata.file_type().is_file()) {
        return Err(message("error.recovery_destination").into());
    }
    let lock = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(destination.join(".tele-drive-recovery.lock"))?;
    lock.try_lock().map_err(|_| message("error.receipt_busy"))?;
    let mut results = Vec::new();
    let mut directory_results = Vec::new();
    for directory in &package.directories {
        let result = (|| -> Result<(), Box<dyn Error>> {
            let mut parent = destination.clone();
            for component in directory.split('/') {
                parent.push(component);
                match fs::symlink_metadata(&parent) {
                    Ok(metadata) if metadata.file_type().is_dir() => {}
                    Ok(_) => return Err(message("error.recovery_destination").into()),
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                        fs::create_dir(&parent)?
                    }
                    Err(error) => return Err(error.into()),
                }
            }
            Ok(())
        })();
        directory_results.push(match result {
            Ok(()) => json!({"name":directory,"status":"ready"}),
            Err(error) => json!({"name":directory,"status":"failed","diagnostic":locale.error_json(error.as_ref())}),
        });
    }
    let mut pending = Vec::new();
    // Each successful download is published independently. Existing regular
    // files must match the content digest before a restart can reuse them.
    for file in package.files {
        let preparation = (|| -> Result<bool, Box<dyn Error>> {
            let mut parent = destination.clone();
            let components: Vec<_> = file.name.split('/').collect();
            for component in components.iter().take(components.len().saturating_sub(1)) {
                parent.push(component);
                match fs::symlink_metadata(&parent) {
                    Ok(metadata) if metadata.file_type().is_dir() => {}
                    Ok(_) => return Err(message("error.recovery_destination").into()),
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                        fs::create_dir(&parent)?
                    }
                    Err(error) => return Err(error.into()),
                }
            }
            let output = destination.join(&file.name);
            let metadata = match fs::symlink_metadata(&output) {
                Ok(metadata) => Some(metadata),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
                Err(error) => return Err(error.into()),
            };
            if let Some(metadata) = metadata {
                if !metadata.file_type().is_file() {
                    return Err(message("error.recovery_destination").into());
                }
                use sha2::{Digest, Sha256};
                let mut hash = Sha256::new();
                let mut input = File::open(&output)?;
                let mut buffer = [0_u8; 65536];
                loop {
                    let count = input.read(&mut buffer)?;
                    if count == 0 {
                        break;
                    }
                    hash.update(&buffer[..count]);
                }
                let actual = hash
                    .finalize()
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect::<String>();
                if !actual.eq_ignore_ascii_case(&file.content_sha256) {
                    return Err(message("error.recovery_destination").into());
                }
                return Ok(true);
            }
            Ok(false)
        })();
        match preparation {
            Ok(true) => results.push(json!({"name":file.name,"status":"verified_existing"})),
            Ok(false) => {
                let output = destination.join(&file.name);
                pending.push((file, output));
            }
            Err(error) => results.push(json!({"name":file.name,"status":"failed","diagnostic":locale.error_json(error.as_ref())})),
        }
    }
    let requests = pending
        .iter()
        .map(|(file, output)| {
            Ok(telegram::RecoveryDownload {
                chat: file.chat_id.parse()?,
                message: file.message_id.parse()?,
                sha256: &file.sha256,
                destination: output,
                multipart: file.multipart,
                content_sha256: &file.content_sha256,
                encrypted: file.encrypted,
            })
        })
        .collect::<Result<Vec<_>, Box<dyn Error>>>()?;
    let mut progress = json!({"status":"in_progress","files":results,"directories":directory_results,
        "pending_files":pending.iter().map(|(file,_)|file.name.as_str()).collect::<Vec<_>>()});
    crate::telegram::save_metadata(&report_path, &progress)?;
    let reports = telegram::recovery_downloads(library, root, &requests, key, locale, |reports| {
        let mut files = results.clone();
        files.extend(
            pending
                .iter()
                .zip(reports)
                .map(|((file, _), report)| recovery_file_result(&file.name, report)),
        );
        let next = json!({"status":"in_progress","files":files,"directories":directory_results,
            "pending_files":pending.iter().skip(reports.len()).map(|(file,_)|file.name.as_str()).collect::<Vec<_>>()});
        crate::telegram::save_metadata(&report_path, &next)?;
        progress = next;
        Ok(())
    });
    let reports = match reports {
        Ok(reports) => reports,
        Err(error) => {
            // Session initialization or shutdown can fail after some files
            // have completed. Preserve the most recent per-file checkpoint.
            save_interrupted_report(&report_path, &mut progress, error.as_ref(), locale)?;
            return Err(error);
        }
    };
    for ((file, output), report) in pending.into_iter().zip(reports) {
        if report["status"] == "failed" {
            results.push(recovery_file_result(&file.name, &report));
            continue;
        }
        let verification = (|| -> Result<(), Box<dyn Error>> {
            if !fs::symlink_metadata(&output)?.file_type().is_file() {
                return Err(message("error.recovery_destination").into());
            }
            let mut input = File::open(&output)?;
            use sha2::{Digest, Sha256};
            let mut hash = Sha256::new();
            let mut buffer = [0_u8; 65536];
            loop {
                let count = input.read(&mut buffer)?;
                if count == 0 {
                    break;
                }
                hash.update(&buffer[..count]);
            }
            let actual = hash
                .finalize()
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>();
            if !actual.eq_ignore_ascii_case(&file.content_sha256) {
                return Err(message("error.integrity").into());
            }
            Ok(())
        })();
        match verification {
            Ok(()) => results.push(json!({"name":file.name,"report":report})),
            Err(error) => results.push(json!({"name":file.name,"status":"failed","diagnostic":locale.error_json(error.as_ref())})),
        }
    }
    let failed = results
        .iter()
        .filter(|result| result["status"] == "failed")
        .count();
    let failed_directories = directory_results
        .iter()
        .filter(|result| result["status"] == "failed")
        .count();
    let report = json!({"status":if failed==0 && failed_directories==0 {"restored"} else {"partial"},"failed_files":failed,"files":results,
        "failed_directories":failed_directories,"directories":directory_results});
    crate::telegram::save_metadata(&report_path, &report)?;
    Ok(report)
}

fn recovery_file_result(name: &str, report: &Value) -> Value {
    if report["status"] == "failed" {
        json!({"name":name,"status":"failed","diagnostic":report["diagnostic"]})
    } else {
        json!({"name":name,"report":report})
    }
}

fn save_interrupted_report(
    path: &Path,
    progress: &mut Value,
    error: &(dyn Error + 'static),
    locale: Locale,
) -> Result<(), Box<dyn Error>> {
    // Reports include diagnostics and can exceed the portable package limit.
    // Use the last successfully saved checkpoint without parsing it as input.
    progress["status"] = "interrupted".into();
    progress["diagnostic"] = locale.error_json(error);
    crate::telegram::save_metadata(path, progress)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oversized_catalogue_export_preserves_destination_and_cleans_temporary_files()
    -> Result<(), Box<dyn Error>> {
        let directory = tempfile::tempdir()?;
        let catalogue = directory.path().join("catalogue.json");
        let output = directory.path().join("recovery.json");
        let component = "a".repeat(200);
        let index = Catalogue {
            format: "tele-drive-catalogue".into(),
            version: 1,
            entries: vec![],
            directories: (0..10000)
                .map(|index| {
                    format!("/{component}/{component}/{component}/{component}/{index:028}")
                })
                .collect(),
        };
        let bytes = serde_json::to_vec(&index)?;
        assert!(bytes.len() as u64 <= LIMIT);
        fs::write(&catalogue, bytes)?;
        assert!(load_catalogue(&catalogue).is_ok());
        assert!(catalogue_export(&catalogue, &output).is_err());
        assert!(!output.exists());
        fs::write(&output, b"previous package")?;
        assert!(catalogue_export(&catalogue, &output).is_err());
        assert_eq!(fs::read(&output)?, b"previous package");
        assert_eq!(fs::read_dir(directory.path())?.count(), 2);
        Ok(())
    }

    #[test]
    fn interruption_preserves_large_checkpoint_and_uniform_failure_results()
    -> Result<(), Box<dyn Error>> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("report.json");
        let failure = json!({"status":"failed","diagnostic":{"code":"error.integrity"}});
        let mut progress = json!({"status":"in_progress",
            "files":[recovery_file_result("bad.bin", &failure),
                recovery_file_result("valid.bin", &json!({"status":"verified"}))],
            "directories":[{"name":"Empty","status":"ready"}],
            "pending_files":["pending.bin"],
            "diagnostic_history":"x".repeat(LIMIT as usize)
        });
        crate::telegram::save_metadata(&path, &progress)?;
        assert!(fs::metadata(&path)?.len() > LIMIT);
        assert!(read(&path).is_err());
        let error = std::io::Error::other(message("error.integrity"));
        save_interrupted_report(&path, &mut progress, &error, Locale::En)?;
        let saved: Value = serde_json::from_reader(File::open(&path)?)?;
        assert_eq!(saved["status"], "interrupted");
        assert_eq!(saved["files"][0]["status"], "failed");
        assert_eq!(saved["files"][0]["diagnostic"], failure["diagnostic"]);
        assert_eq!(saved["files"][1]["report"]["status"], "verified");
        assert_eq!(saved["pending_files"], json!(["pending.bin"]));
        assert_eq!(saved["directories"], progress["directories"]);
        assert_eq!(saved["diagnostic_history"], progress["diagnostic_history"]);
        Ok(())
    }

    #[test]
    fn directory_conflict_keeps_progress_and_can_be_retried_without_session()
    -> Result<(), Box<dyn Error>> {
        let directory = tempfile::tempdir()?;
        let package = directory.path().join("package.json");
        fs::write(
            &package,
            serde_json::to_vec(&json!({
                "format":"tele-drive-recovery","version":2,
                "directories":["blocked/child","Archive/空目录"],"files":[]
            }))?,
        )?;
        let destination = directory.path().join("restored");
        fs::create_dir(&destination)?;
        fs::write(destination.join("blocked"), b"keep")?;
        let root = directory.path().join("unused-session");
        let report = restore(
            Path::new("unused.dll"),
            &root,
            &package,
            &destination,
            Locale::En,
        )?;
        assert_eq!(report["status"], "partial");
        assert_eq!(report["failed_files"], 0);
        assert_eq!(report["failed_directories"], 1);
        assert_eq!(report["directories"][1]["status"], "ready");
        assert!(destination.join("Archive/空目录").is_dir());
        assert_eq!(fs::read(destination.join("blocked"))?, b"keep");
        let saved: Value = serde_json::from_slice(&fs::read(
            destination.join(".tele-drive-recovery-report.json"),
        )?)?;
        assert_eq!(saved, report);
        fs::remove_file(destination.join("blocked"))?;
        let report = restore(
            Path::new("unused.dll"),
            &root,
            &package,
            &destination,
            Locale::En,
        )?;
        assert_eq!(report["status"], "restored");
        assert_eq!(report["failed_directories"], 0);
        assert!(destination.join("blocked/child").is_dir());
        assert!(!root.exists());
        Ok(())
    }

    #[test]
    fn catalogue_tree_move_preserves_versions_empty_directories_and_references()
    -> Result<(), Box<dyn Error>> {
        let directory = tempfile::tempdir()?;
        let catalogue = directory.path().join("catalogue.json");
        let reference = || RemoteFile {
            name: "file.bin".into(),
            chat_id: "-100".into(),
            message_id: "123".into(),
            sha256: "a".repeat(64),
            content_sha256: "a".repeat(64),
            multipart: false,
            encrypted: false,
        };
        let index = Catalogue {
            format: "tele-drive-catalogue".into(),
            version: 1,
            directories: vec![
                "/资料".into(),
                "/资料/空目录".into(),
                "/资料/子目录".into(),
                "/Existing".into(),
            ],
            entries: vec![
                CatalogueEntry {
                    path: "/资料/子目录/file.bin".into(),
                    version: 1,
                    reference: reference(),
                },
                CatalogueEntry {
                    path: "/资料/子目录/file.bin".into(),
                    version: 2,
                    reference: reference(),
                },
            ],
        };
        fs::write(&catalogue, serde_json::to_vec(&index)?)?;
        let original = fs::read(&catalogue)?;
        for destination in ["/资料/内部", "/Existing"] {
            assert!(catalogue_move(&catalogue, "/资料", destination).is_err());
            assert_eq!(fs::read(&catalogue)?, original);
        }
        let report = catalogue_move(&catalogue, "/资料", "/Archive/资料")?;
        assert_eq!(report["versions"], 2);
        assert_eq!(report["directories"], 3);
        let moved = load_catalogue(&catalogue)?;
        assert!(
            moved
                .entries
                .iter()
                .all(|entry| entry.path == "/Archive/资料/子目录/file.bin"
                    && entry.reference.message_id == "123")
        );
        assert!(
            moved
                .directories
                .iter()
                .any(|path| path == "/Archive/资料/空目录")
        );
        let package_path = directory.path().join("package.json");
        catalogue_export(&catalogue, &package_path)?;
        let package = load(&package_path)?;
        assert_eq!(package.files.len(), 1);
        assert_eq!(package.files[0].name, "Archive/资料/子目录/file.bin");
        assert!(
            package
                .directories
                .iter()
                .any(|path| path == "Archive/资料/空目录")
        );
        catalogue_move(&catalogue, "/Archive", "/archive")?;
        assert!(
            load_catalogue(&catalogue)?
                .entries
                .iter()
                .all(|entry| entry.path.starts_with("/archive/"))
        );
        Ok(())
    }

    #[test]
    fn session_failure_preserves_verified_files_and_pending_names() -> Result<(), Box<dyn Error>> {
        let directory = tempfile::tempdir()?;
        let package_path = directory.path().join("package.json");
        let destination = directory.path().join("restored");
        fs::create_dir(&destination)?;
        let reference = |name: &str| RemoteFile {
            name: name.into(),
            chat_id: "-100".into(),
            message_id: "123".into(),
            multipart: false,
            encrypted: false,
            sha256: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad".into(),
            content_sha256: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
                .into(),
        };
        let package = Package {
            format: "tele-drive-recovery".into(),
            version: 1,
            directories: vec![],
            files: vec![reference("complete.bin"), reference("pending.bin")],
        };
        fs::write(&package_path, serde_json::to_vec(&package)?)?;
        fs::write(destination.join("complete.bin"), b"abc")?;
        let root = directory.path().join("unavailable-session");
        fs::create_dir(&root)?;
        fs::write(root.join("network.json"), b"invalid configuration")?;
        assert!(
            restore(
                Path::new("unused.dll"),
                &root,
                &package_path,
                &destination,
                Locale::En,
            )
            .is_err()
        );
        let report: Value = serde_json::from_slice(&fs::read(
            destination.join(".tele-drive-recovery-report.json"),
        )?)?;
        assert_eq!(report["status"], "interrupted");
        assert_eq!(report["files"][0]["status"], "verified_existing");
        assert_eq!(report["pending_files"][0], "pending.bin");
        assert!(!destination.join("pending.bin").exists());
        Ok(())
    }

    #[test]
    fn completed_store_replay_preserves_moved_path_without_session_or_local_blobs()
    -> Result<(), Box<dyn Error>> {
        let dir = tempfile::tempdir()?;
        let space = dir.path().join("space.json");
        let receipt = dir.path().join("upload.json");
        let catalogue = dir.path().join("catalogue.json");
        let target = json!({"account_id":"42","forum_topic_id":"7","topic_name":"Documents","directory_id":"c".repeat(64),"space_id":"d".repeat(64)});
        fs::write(
            &space,
            serde_json::to_vec(
                &json!({"version":1,"kind":"tele-drive-space","status":"ready","chat_id":"-100","account_id":"42","operation_id":"d".repeat(64),
            "directories":{"documents":{"name":"Documents","status":"ready","forum_topic_id":"7","topic_name":"Documents","directory_id":"c".repeat(64)}}}),
            )?,
        )?;
        fs::write(
            &receipt,
            serde_json::to_vec(
                &json!({"version":1,"status":"uploaded","chat_id":"-100","directory_target":target,
            "manifest_message_id":"123","manifest_sha256":"a".repeat(64),"manifest":{"file_sha256":"b".repeat(64),"remote_part_size":8}}),
            )?,
        )?;
        let root = dir.path().join("unused-root");
        let missing = dir.path().join("missing-source");
        let request = || StoreRequest {
            space: &space,
            catalogue: &catalogue,
            path: "/Documents/a.bin",
            receipt: &receipt,
            source: &missing,
            part_size: 8,
            encryption: None,
        };
        assert_eq!(
            store(Path::new("unused.dll"), &root, request(), Locale::En)?["registration"]["version"],
            1
        );
        catalogue_move(&catalogue, "/Documents/a.bin", "/Archive/a.bin")?;
        let replay = store(Path::new("unused.dll"), &root, request(), Locale::En)?;
        assert_eq!(replay["registration"]["path"], "/Archive/a.bin");
        assert_eq!(replay["remote_checked"], false);
        assert_eq!(load_catalogue(&catalogue)?.entries.len(), 1);
        assert!(!root.join("telegram").exists());
        let engine = tele_drive_core::Engine::open(&root)?;
        assert_eq!(engine.remote_versions()?.len(), 1);
        assert_eq!(engine.remote_versions()?[0].path, "/Archive/a.bin");
        Ok(())
    }

    #[test]
    fn encrypted_catalogue_roundtrips_through_remote_index_and_recovery_package()
    -> Result<(), Box<dyn Error>> {
        let directory = tempfile::tempdir()?;
        let root = directory.path().join("repository");
        let catalogue = directory.path().join("catalogue.json");
        let receipt = directory.path().join("encrypted-receipt.json");
        let plaintext_sha = "b".repeat(64);
        let ciphertext_sha = "c".repeat(64);
        fs::write(
            &receipt,
            serde_json::to_vec(&json!({
                "version": 1,
                "status": "uploaded",
                "chat_id": "-100",
                "operation_id": "a".repeat(64),
                "manifest_message_id": "123",
                "manifest_sha256": "d".repeat(64),
                "encrypted": true,
                "plaintext_sha256": plaintext_sha,
                "plaintext_size": 42,
                "manifest": {"file_sha256": ciphertext_sha, "remote_part_size": 8}
            }))?,
        )?;
        let registered = catalogue_add(&catalogue, "/Docs/secret.bin", &receipt)?;
        assert_eq!(registered["status"], "registered");
        catalogue_import_local(&catalogue, &root)?;
        let index = load_catalogue(&catalogue)?;
        assert!(index.entries[0].reference.encrypted);
        assert_eq!(index.entries[0].reference.content_sha256, plaintext_sha);
        let engine = tele_drive_core::Engine::open(&root)?;
        let version = engine
            .latest_remote_versions()?
            .into_iter()
            .find(|version| version.path == "/Docs/secret.bin")
            .ok_or("missing encrypted remote version")?;
        assert!(version.encrypted);
        assert_eq!(version.content_sha256, plaintext_sha);
        assert_eq!(version.sha256, "d".repeat(64));
        drop(engine);
        let package = directory.path().join("package.json");
        catalogue_export(&catalogue, &package)?;
        let loaded = load(&package)?;
        assert!(loaded.files[0].encrypted);
        assert_eq!(loaded.files[0].content_sha256, plaintext_sha);
        let exported_catalogue = directory.path().join("exported-catalogue.json");
        catalogue_export_local(&root, &exported_catalogue)?;
        let exported = load_catalogue(&exported_catalogue)?;
        assert!(exported.entries[0].reference.encrypted);
        Ok(())
    }

    #[test]
    fn encrypted_receipt_exports_plaintext_digest_and_encrypted_flag() -> Result<(), Box<dyn Error>>
    {
        let directory = tempfile::tempdir()?;
        let receipt = directory.path().join("encrypted-receipt.json");
        let plaintext = "b".repeat(64);
        let ciphertext = "c".repeat(64);
        fs::write(
            &receipt,
            serde_json::to_vec(&json!({
                "version": 1,
                "status": "uploaded",
                "chat_id": "-100",
                "operation_id": "a".repeat(64),
                "manifest_message_id": "123",
                "manifest_sha256": "d".repeat(64),
                "encrypted": true,
                "plaintext_sha256": plaintext,
                "plaintext_size": 42,
                "manifest": {
                    "file_sha256": ciphertext,
                    "remote_part_size": 8
                }
            }))?,
        )?;
        let package = directory.path().join("package.json");
        export(&[receipt], &package)?;
        let loaded = load(&package)?;
        assert_eq!(loaded.files.len(), 1);
        assert!(loaded.files[0].encrypted);
        assert_eq!(loaded.files[0].content_sha256, plaintext);
        assert_eq!(loaded.files[0].sha256, "d".repeat(64));
        assert!(loaded.files[0].multipart);

        let bad_receipt = directory.path().join("bad-receipt.json");
        fs::write(
            &bad_receipt,
            serde_json::to_vec(&json!({
                "version": 1,
                "status": "uploaded",
                "chat_id": "-100",
                "manifest_message_id": "123",
                "manifest_sha256": "d".repeat(64),
                "encrypted": true,
                "manifest": {"file_sha256": ciphertext, "remote_part_size": 8}
            }))?,
        )?;
        assert!(export(&[bad_receipt], &directory.path().join("bad-package.json")).is_err());
        Ok(())
    }

    #[test]
    fn catalogue_is_idempotent_versions_changes_and_exports_latest() -> Result<(), Box<dyn Error>> {
        let dir = tempfile::tempdir()?;
        let receipt = dir.path().join("receipt.json");
        let catalogue = dir.path().join("catalogue.json");
        let mut value = json!({"version":2,"status":"uploaded","chat_id":"-100","message_id":"123","sha256":"a".repeat(64)});
        fs::write(&receipt, serde_json::to_vec(&value)?)?;
        assert_eq!(
            catalogue_add(&catalogue, "/Documents/a.bin", &receipt)?["version"],
            1
        );
        assert_eq!(
            catalogue_add(&catalogue, "/Documents/a.bin", &receipt)?["status"],
            "already_registered"
        );
        value["message_id"] = "124".into();
        fs::write(&receipt, serde_json::to_vec(&value)?)?;
        assert_eq!(
            catalogue_add(&catalogue, "/Documents/a.bin", &receipt)?["version"],
            2
        );
        value["message_id"] = "123".into();
        fs::write(&receipt, serde_json::to_vec(&value)?)?;
        assert_eq!(
            catalogue_add(&catalogue, "/Documents/a.bin", &receipt)?["version"],
            1
        );
        assert_eq!(load_catalogue(&catalogue)?.entries.len(), 2);
        assert!(catalogue_add(&catalogue, "/Documents/a.bin/child", &receipt).is_err());
        assert_eq!(load_catalogue(&catalogue)?.entries.len(), 2);
        let output = dir.path().join("latest.json");
        catalogue_export(&catalogue, &output)?;
        let package = load(&output)?;
        assert_eq!(package.files.len(), 1);
        assert_eq!(package.files[0].message_id, "124");
        assert_eq!(package.version, 2);
        assert_eq!(package.files[0].name, "Documents/a.bin");
        catalogue_move(&catalogue, "/Documents/a.bin", "/Archive/renamed.bin")?;
        let moved = load_catalogue(&catalogue)?;
        assert!(
            moved
                .entries
                .iter()
                .all(|entry| entry.path == "/Archive/renamed.bin")
        );
        assert_eq!(moved.entries.len(), 2);
        assert_eq!(moved.entries[1].reference.message_id, "124");
        let historical = dir.path().join("historical.json");
        catalogue_export_version(&catalogue, &historical, "/Archive/renamed.bin", 1)?;
        let restored = load(&historical)?;
        assert_eq!(restored.files[0].message_id, "123");
        assert_eq!(restored.files[0].name, "Archive/renamed.bin");
        assert!(
            catalogue_export_version(
                &catalogue,
                &dir.path().join("missing.json"),
                "/Archive/renamed.bin",
                3
            )
            .is_err()
        );
        let mut package = package;
        package.files[0].name = "Documents/../escape".into();
        assert!(validate(&package).is_err());
        Ok(())
    }

    #[test]
    fn empty_directory_snapshot_restores_without_telegram() -> Result<(), Box<dyn Error>> {
        let dir = tempfile::tempdir()?;
        let root = dir.path().join("repo");
        let catalogue = dir.path().join("catalogue.json");
        let package = dir.path().join("package.json");
        fs::write(
            &catalogue,
            serde_json::to_vec(&Catalogue {
                format: "tele-drive-catalogue".into(),
                version: 1,
                entries: vec![],
                directories: vec![],
            })?,
        )?;
        let mut engine = tele_drive_core::Engine::open(&root)?;
        engine.create_directory("/Empty/Nested")?;
        drop(engine);
        catalogue_directories(&catalogue, &root)?;
        catalogue_export(&catalogue, &package)?;
        let destination = dir.path().join("restored");
        assert_eq!(
            restore(
                Path::new("unused.dll"),
                &dir.path().join("unused"),
                &package,
                &destination,
                Locale::En
            )?["status"],
            "restored"
        );
        assert!(destination.join("Empty/Nested").is_dir());
        assert!(!dir.path().join("unused").exists());
        Ok(())
    }

    #[test]
    fn exports_only_references_and_rejects_incomplete_receipts_and_unsafe_names()
    -> Result<(), Box<dyn Error>> {
        let dir = tempfile::tempdir()?;
        let receipt = dir.path().join("receipt.json");
        let output = dir.path().join("recovery.json");
        let mut value = json!({"version":2,"status":"uploaded","chat_id":"-100","message_id":"123","sha256":"a".repeat(64),
            "staging_path":"private/path","api_hash":"secret-value","account_id":"42"});
        fs::write(&receipt, serde_json::to_vec(&value)?)?;
        export(std::slice::from_ref(&receipt), &output)?;
        let bytes = fs::read_to_string(&output)?;
        for private in ["secret-value", "private/path", "account_id", "staging_path"] {
            assert!(!bytes.contains(private));
        }
        assert!(export(std::slice::from_ref(&receipt), &output).is_err());
        let mut package = load(&output)?;
        for name in ["../escape", "/absolute", "CON.txt", "a\\b", "."] {
            package.files[0].name = name.into();
            assert!(validate(&package).is_err());
        }
        value["status"] = "pending".into();
        fs::write(&receipt, serde_json::to_vec(&value)?)?;
        assert!(export(&[receipt], &dir.path().join("invalid.json")).is_err());
        Ok(())
    }

    #[test]
    fn restart_reuses_only_verified_existing_content() -> Result<(), Box<dyn Error>> {
        let dir = tempfile::tempdir()?;
        let receipt = dir.path().join("receipt.json");
        let package = dir.path().join("recovery.json");
        fs::write(
            &receipt,
            serde_json::to_vec(
                &json!({"version":2,"status":"uploaded","chat_id":"-100","message_id":"123",
            "sha256":"ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"}),
            )?,
        )?;
        export(&[receipt], &package)?;
        let destination = dir.path().join("restored");
        fs::create_dir(&destination)?;
        let file = destination.join("recovered-000001.bin");
        fs::write(&file, b"abc")?;
        let result = restore(
            Path::new("unused.dll"),
            &dir.path().join("unused"),
            &package,
            &destination,
            Locale::En,
        )?;
        assert_eq!(result["files"][0]["status"], "verified_existing");
        fs::write(&file, b"corrupt")?;
        let result = restore(
            Path::new("unused.dll"),
            &dir.path().join("unused"),
            &package,
            &destination,
            Locale::En,
        )?;
        assert_eq!(result["status"], "partial");
        assert_eq!(result["failed_files"], 1);
        assert_eq!(fs::read(file)?, b"corrupt");
        let mut expanded = load(&package)?;
        let mut other: RemoteFile =
            serde_json::from_value(serde_json::to_value(&expanded.files[0])?)?;
        other.name = "valid.bin".into();
        expanded.files.push(other);
        fs::write(&package, serde_json::to_vec(&expanded)?)?;
        fs::write(destination.join("valid.bin"), b"abc")?;
        let result = restore(
            Path::new("unused.dll"),
            &dir.path().join("unused"),
            &package,
            &destination,
            Locale::En,
        )?;
        assert_eq!(result["status"], "partial");
        assert_eq!(result["failed_files"], 1);
        assert!(
            result["files"]
                .as_array()
                .ok_or("files")?
                .iter()
                .any(|file| file["name"] == "valid.bin" && file["status"] == "verified_existing")
        );
        Ok(())
    }

    #[test]
    fn local_catalogue_export_skips_internal_staging_and_deduplicates_bindings()
    -> Result<(), Box<dyn Error>> {
        let directory = tempfile::tempdir()?;
        let root = directory.path().join("repository");
        let mut engine = tele_drive_core::Engine::open(&root)?;
        engine.create_directory("/Docs")?;
        engine.create_directory("/.multipart")?;
        engine.import_directory_bindings(&[tele_drive_core::DirectoryBinding {
            space_id: "space".into(),
            directory_id: "dir".into(),
            name: "Docs".into(),
            logical_path: "/Docs".into(),
            chat_id: -100,
            topic_id: 7,
            account_id: 42,
        }])?;
        engine.import_remote_index(
            &[],
            &[tele_drive_core::RemoteVersion {
                path: "/Docs/report.pdf".into(),
                version: 1,
                chat_id: -100,
                message_id: 10,
                sha256: "a".repeat(64),
                content_sha256: "b".repeat(64),
                multipart: true,
                encrypted: false,
            }],
        )?;
        drop(engine);
        let output = root.join("catalogue.json");
        let report = catalogue_export_local(&root, &output)?;
        assert_eq!(report["directories"], 1);
        let exported = load_catalogue(&output)?;
        assert_eq!(exported.directories, vec!["/Docs".to_string()]);
        let package = root.join("package.json");
        catalogue_export(&output, &package)?;
        let package = load(&package)?;
        assert_eq!(package.files.len(), 1);
        assert_eq!(package.directories, vec!["Docs".to_string()]);
        Ok(())
    }
}
