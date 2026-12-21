use std::{
    error::Error,
    fs::{self, File},
    io::{IsTerminal, Read},
    path::Path,
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tele_drive_core::remote::{RemoteFileManifest, RemotePartState};
use tele_drive_core::{DEFAULT_CHUNK_SIZE, Engine};

use super::{Transport, connection_state, with_session};
use crate::i18n::{Locale, message};

const DEADLINE: Duration = Duration::from_secs(600);

pub fn discover_catalogue(
    library: &Path,
    root: &Path,
    chat: i64,
    output: &Path,
    max_pages: u32,
    locale: Locale,
) -> Result<Value, Box<dyn Error>> {
    if chat == 0 || !(1..=100).contains(&max_pages) || output.exists() {
        return Err(message("error.transfer_input").into());
    }
    with_session(library, root, false, locale, |client, account| {
        let sender = account["user_id"]
            .as_i64()
            .ok_or_else(|| message("error.account_response"))?;
        discover_catalogue_with(client, chat, sender, output, max_pages, locale)
    })
}

type SnapshotCandidate = (i64, String, u64);
type DiscoveredSnapshot = (i64, String, u32);

fn snapshot_candidate(
    messages: &[Value],
    chat: i64,
    sender: i64,
    kind: &str,
    seen: &mut std::collections::BTreeSet<i64>,
) -> Result<Option<SnapshotCandidate>, Box<dyn Error>> {
    let marker = format!("kind {kind}");
    let mut previous = i64::MAX;
    for candidate in messages {
        let id = candidate["id"]
            .as_i64()
            .filter(|id| *id > 0)
            .ok_or_else(|| message("error.transfer_response"))?;
        if candidate["chat_id"] != chat || id > previous {
            return Err(message("error.transfer_response").into());
        }
        previous = id;
        if !seen.insert(id) {
            continue;
        }
        let document = &candidate["content"]["document"];
        if candidate["sender_id"]["user_id"] != sender
            || candidate["sender_id"]["@type"] != "messageSenderUser"
            || candidate["content"]["@type"] != "messageDocument"
            || !candidate["sending_state"].is_null()
        {
            continue;
        }
        let Some(caption) = candidate["content"]["caption"]["text"].as_str() else {
            continue;
        };
        let lines = caption.lines().collect::<Vec<_>>();
        if lines.len() != 5 || lines[0] != "Tele-Drive verification v2" || lines[4] != marker {
            continue;
        }
        let Some(sha) = lines[2].strip_prefix("sha256 ").filter(|value| {
            value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
        }) else {
            continue;
        };
        let Some(size) = lines[3]
            .strip_prefix("bytes ")
            .and_then(|value| value.parse::<u64>().ok())
            .filter(|size| *size <= 8 * 1024 * 1024)
        else {
            continue;
        };
        if document["document"]["size"] != size {
            continue;
        }
        return Ok(Some((id, sha.to_string(), size)));
    }
    Ok(None)
}

fn discover_snapshot_candidate(
    client: &mut impl Transport,
    chat: i64,
    sender: i64,
    kind: &str,
    max_pages: u32,
    locale: Locale,
) -> Result<Option<DiscoveredSnapshot>, Box<dyn Error>> {
    let mut seen = std::collections::BTreeSet::new();
    // TDLib may return a stale cached page for getChatHistory(from=0) when the
    // local session database predates newer remote messages. Search first to
    // refresh the newest remote messages, then fall back to history paging.
    client.send(&json!({
        "@type":"searchChatMessages",
        "@extra":"snapshot_search",
        "chat_id":chat,
        "topic_id":null,
        "query":"",
        "sender_id":null,
        "from_message_id":0,
        "offset":0,
        "limit":100,
        "filter":null
    }))?;
    let response = wait_for(client, "snapshot_search", locale)?;
    let messages = response["messages"]
        .as_array()
        .filter(|_| response["@type"] == "foundChatMessages")
        .ok_or_else(|| message("error.transfer_response"))?;
    if let Some((id, sha, _size)) = snapshot_candidate(messages, chat, sender, kind, &mut seen)? {
        return Ok(Some((id, sha, 1)));
    }
    let mut from = 0;
    for page in 1..max_pages {
        client.send(&json!({"@type":"getChatHistory","@extra":"snapshot_history","chat_id":chat,"from_message_id":from,"offset":0,"limit":100,"only_local":false}))?;
        let response = wait_for(client, "snapshot_history", locale)?;
        let messages = response["messages"]
            .as_array()
            .filter(|_| response["@type"] == "messages")
            .ok_or_else(|| message("error.transfer_response"))?;
        if messages.is_empty() {
            return Err(message("error.not_found").into());
        }
        if let Some((id, sha, _size)) = snapshot_candidate(messages, chat, sender, kind, &mut seen)?
        {
            return Ok(Some((id, sha, page + 1)));
        }
        let next = messages
            .iter()
            .filter_map(|candidate| candidate["id"].as_i64())
            .filter(|id| *id > 0)
            .min()
            .unwrap_or(0);
        if next == 0 || next == from {
            return Err(message("error.receipt_unresolved").into());
        }
        from = next;
    }
    Ok(None)
}

fn discover_catalogue_with(
    client: &mut impl Transport,
    chat: i64,
    sender: i64,
    output: &Path,
    max_pages: u32,
    locale: Locale,
) -> Result<Value, Box<dyn Error>> {
    let Some((id, sha, scanned_pages)) = discover_snapshot_candidate(
        client,
        chat,
        sender,
        "tele-drive-catalogue-v1",
        max_pages,
        locale,
    )?
    else {
        return Err(message("error.receipt_unresolved").into());
    };
    let parent = output
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let temporary = tempfile::tempdir_in(parent)?;
    let path = temporary.path().join("snapshot.json");
    // A marked newest snapshot that fails validation is surfaced. Do not
    // silently roll back to older metadata after access failures.
    download_with_limit(client, chat, id, &sha, &path, locale, Some(8 * 1024 * 1024))?;
    crate::recovery::validate_catalogue_snapshot(&path)?;
    let mut target = tempfile::NamedTempFile::new_in(parent)?;
    std::io::copy(&mut File::open(path)?, target.as_file_mut())?;
    target.as_file().sync_all()?;
    target.persist_noclobber(output)?;
    Ok(json!({
        "status":"catalogue_restored",
        "message_id":id.to_string(),
        "sha256":sha,
        "scanned_pages":scanned_pages,
        "selection":"newest_verified_snapshot_in_chat_history",
        "account_id":sender.to_string()
    }))
}

/// Discover and verify the newest marked synchronization snapshot in a chat.
pub fn discover_sync_snapshot(
    library: &Path,
    root: &Path,
    chat: i64,
    output: &Path,
    max_pages: u32,
    locale: Locale,
) -> Result<Value, Box<dyn Error>> {
    if chat == 0 || !(1..=100).contains(&max_pages) || output.exists() {
        return Err(message("error.transfer_input").into());
    }
    with_session(library, root, false, locale, |client, account| {
        let sender = account["user_id"]
            .as_i64()
            .ok_or_else(|| message("error.account_response"))?;
        discover_sync_snapshot_with(client, chat, sender, output, max_pages, locale)
    })
}

fn discover_sync_snapshot_with(
    client: &mut impl Transport,
    chat: i64,
    sender: i64,
    output: &Path,
    max_pages: u32,
    locale: Locale,
) -> Result<Value, Box<dyn Error>> {
    let Some((id, sha, scanned_pages)) = discover_snapshot_candidate(
        client,
        chat,
        sender,
        "tele-drive-sync-snapshot-v1",
        max_pages,
        locale,
    )?
    else {
        return Err(message("error.receipt_unresolved").into());
    };
    let parent = output
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let temporary = tempfile::tempdir_in(parent)?;
    let path = temporary.path().join("sync-snapshot.json");
    download_with_limit(client, chat, id, &sha, &path, locale, Some(8 * 1024 * 1024))?;
    Engine::load_sync_snapshot(&path)?;
    let mut target = tempfile::NamedTempFile::new_in(parent)?;
    std::io::copy(&mut File::open(&path)?, target.as_file_mut())?;
    target.as_file().sync_all()?;
    target.persist_noclobber(output)?;
    Ok(json!({
        "status":"snapshot_restored",
        "message_id":id.to_string(),
        "sha256":sha,
        "scanned_pages":scanned_pages,
        "selection":"newest_verified_sync_snapshot_in_chat_history",
        "account_id":sender.to_string()
    }))
}

pub(super) mod recovery;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct MultipartReceipt {
    version: u32,
    status: String,
    chat_id: String,
    source_path: String,
    operation_id: String,
    #[serde(default)]
    account_id: Option<String>,
    #[serde(default)]
    manifest_message_id: Option<String>,
    #[serde(default)]
    manifest_sha256: Option<String>,
    manifest: RemoteFileManifest,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    directory_target: Option<Value>,
}

fn digest(file: &mut File) -> Result<(u64, String), Box<dyn Error>> {
    let mut hasher = Sha256::new();
    let mut buffer = vec![0; 1024 * 1024];
    let mut size = 0;
    loop {
        let count = file.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        hasher.update(&buffer[..count]);
        size += count as u64;
    }
    let hash = hasher.finalize();
    let mut encoded = String::with_capacity(64);
    const HEX: &[u8; 16] = b"0123456789abcdef";
    for byte in hash {
        encoded.push(HEX[(byte >> 4) as usize] as char);
        encoded.push(HEX[(byte & 15) as usize] as char);
    }
    Ok((size, encoded))
}

pub(super) fn wait_for(
    client: &mut impl Transport,
    extra: &str,
    locale: Locale,
) -> Result<Value, Box<dyn Error>> {
    let deadline = Instant::now() + DEADLINE;
    while Instant::now() < deadline {
        let Some(response) = client.receive(0.25)? else {
            continue;
        };
        if let Some(state) = connection_state(&response) {
            eprintln!("{}", locale.text(state));
        }
        if response["@extra"] != extra {
            continue;
        }
        if response["@type"] == "error" {
            return Err(message("error.telegram_request")
                .with_code(response["code"].as_i64().unwrap_or_default())
                .into());
        }
        return Ok(response);
    }
    Err(message("error.transfer_timeout").into())
}

pub fn upload(
    library: &Path,
    root: &Path,
    chat: i64,
    source: &Path,
    receipt: &Path,
    locale: Locale,
) -> Result<Value, Box<dyn Error>> {
    upload_to(library, root, chat, source, receipt, None, locale)
}

pub fn directory_upload(
    library: &Path,
    root: &Path,
    space: &Path,
    directory: &str,
    source: &Path,
    receipt: &Path,
    locale: Locale,
) -> Result<Value, Box<dyn Error>> {
    let (chat, target) = directory_target(space, directory)?;
    upload_to(library, root, chat, source, receipt, Some(&target), locale)
}

pub fn directory_target(space: &Path, directory: &str) -> Result<(i64, Value), Box<dyn Error>> {
    // Resolve only existing mappings. Upload does not create a directory or
    // repair a missing topic as a side effect.
    let state: Value = serde_json::from_slice(&fs::read(space)?)?;
    let mapping = &state["directories"][directory.to_lowercase()];
    if state["version"] != 1
        || state["kind"] != "tele-drive-space"
        || state["status"] != "ready"
        || mapping["status"] != "ready"
        || mapping["name"] != directory
    {
        return Err(message("error.topic_settings").into());
    }
    let chat = state["chat_id"]
        .as_str()
        .and_then(|v| v.parse::<i64>().ok())
        .filter(|id| *id < 0)
        .ok_or_else(|| message("error.receipt"))?;
    let target = json!({"account_id":state["account_id"],"forum_topic_id":mapping["forum_topic_id"],
        "topic_name":mapping["topic_name"],"directory_id":mapping["directory_id"],"space_id":state["operation_id"]});
    recovery::topic_id(&target)?.ok_or_else(|| message("error.receipt"))?;
    Ok((chat, target))
}

fn upload_to(
    library: &Path,
    root: &Path,
    chat: i64,
    source: &Path,
    receipt: &Path,
    target: Option<&Value>,
    locale: Locale,
) -> Result<Value, Box<dyn Error>> {
    if chat == 0 {
        return Err(message("error.transfer_input").into());
    }
    if !super::desktop_mode()
        && (!std::io::stdin().is_terminal() || !std::io::stderr().is_terminal())
    {
        return Err(message("error.terminal").into());
    }
    super::Config::load(root)?.request()?;
    let _receipt_lock = recovery::lock_receipt(receipt)?;
    // The receipt is reserved before a network write. An uncertain operation
    // remains visible and is never automatically submitted a second time.
    let receipt_parent = receipt
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let mut reservation = tempfile::NamedTempFile::new_in(receipt_parent)?;
    serde_json::to_writer(
        reservation.as_file_mut(),
        &json!({"version":2,"status":"preparing","chat_id":chat.to_string()}),
    )?;
    reservation.as_file().sync_all()?;
    reservation.persist_noclobber(receipt)?;
    let mut preparation = json!({"version":2,"status":"preparing","chat_id":chat.to_string()});
    match source.file_name().and_then(|name| name.to_str()) {
        Some("tele-drive-catalogue-v1.json") => {
            preparation["content_kind"] = "tele-drive-catalogue-v1".into();
        }
        Some("tele-drive-sync-snapshot-v1.json") => {
            preparation["content_kind"] = "tele-drive-sync-snapshot-v1".into();
        }
        _ => {}
    }
    if let Some(target) = target {
        for field in [
            "account_id",
            "forum_topic_id",
            "topic_name",
            "directory_id",
            "space_id",
        ] {
            preparation[field] = target[field].clone();
        }
    }
    let upload_mode = crate::cache::policy(root)?.upload_mode;
    if upload_mode == crate::cache::UploadMode::Direct {
        let path = source.canonicalize()?;
        let before = fs::symlink_metadata(&path)?;
        if !before.file_type().is_file() {
            return Err(message("error.source_changed").into());
        }
        let (size, sha256) = digest(&mut File::open(&path)?)?;
        let after = fs::symlink_metadata(&path)?;
        if before.len() != after.len()
            || before.modified()? != after.modified()?
            || size != before.len()
        {
            return Err(message("error.source_changed").into());
        }
        let path_text = path.to_string_lossy().into_owned();
        preparation["upload_mode"] = "direct".into();
        preparation["source_path"] = path_text.clone().into();
        preparation["staging_path"] = path_text.into();
        replace_receipt(receipt, &preparation)?;
        let operation_id = recovery::operation_id(&path)?;
        let mut pending = preparation;
        recovery::set_status(&mut pending, recovery::ReceiptStatus::Prepared)?;
        pending["operation_id"] = operation_id.into();
        pending["size"] = size.into();
        pending["sha256"] = sha256.clone().into();
        replace_receipt(receipt, &pending)?;
        let result = with_session(library, root, false, locale, |client, account| {
            send_staged(client, &account, chat, &path, receipt, &mut pending, locale)
        });
        if result.is_ok() {
            let verified = fs::symlink_metadata(&path)
                .ok()
                .filter(|metadata| metadata.file_type().is_file() && metadata.len() == size)
                .and_then(|_| digest(&mut File::open(&path).ok()?).ok())
                .is_some_and(|(after_size, after_sha)| {
                    after_size == size && after_sha.eq_ignore_ascii_case(&sha256)
                });
            if !verified {
                let _ = recovery::set_status(&mut pending, recovery::ReceiptStatus::Unresolved);
                pending["source_changed_after_upload"] = true.into();
                let _ = replace_receipt(receipt, &pending);
                return Err(message("error.source_changed").into());
            }
        }
        return result;
    }
    let staging_root = root.join("telegram/staging");
    fs::create_dir_all(&staging_root)?;
    let mut staged = tempfile::NamedTempFile::new_in(&staging_root)?;
    preparation["staging_path"] = staged
        .path()
        .canonicalize()?
        .to_string_lossy()
        .into_owned()
        .into();
    replace_receipt(receipt, &preparation)?;
    let mut original = File::open(source)?;
    let before = original.metadata()?;
    std::io::copy(&mut original, staged.as_file_mut())?;
    staged.as_file().sync_all()?;
    let after = original.metadata()?;
    if before.len() != after.len() || before.modified()? != after.modified()? {
        return Err(message("error.source_changed").into());
    }
    let (size, sha256) = digest(&mut staged.reopen()?)?;
    use std::io::{Seek, SeekFrom};
    original.seek(SeekFrom::Start(0))?;
    let original_digest = digest(&mut original)?;
    if size != before.len() || original_digest != (size, sha256.clone()) {
        return Err(message("error.source_changed").into());
    }
    let path = staged.path().canonicalize()?;
    let operation_id = recovery::operation_id(&path)?;
    let mut pending = preparation;
    recovery::set_status(&mut pending, recovery::ReceiptStatus::Prepared)?;
    pending["operation_id"] = operation_id.into();
    pending["size"] = size.into();
    pending["sha256"] = sha256.into();
    replace_receipt(receipt, &pending)?;
    let (file, retained_path) = staged.keep()?;
    drop(file);
    let result = with_session(library, root, false, locale, |client, account| {
        send_staged(client, &account, chat, &path, receipt, &mut pending, locale)
    });
    // A failed or timed out upload retains the exact staged bytes. TDLib may
    // still have pending work. Receipt + staging are needed to reconcile it.
    if result.is_ok() {
        fs::remove_file(retained_path)?;
    }
    result
}

/// Upload a completed local file as recoverable application-level parts.
pub fn multipart_upload(
    library: &Path,
    root: &Path,
    chat: i64,
    source: &Path,
    receipt_path: &Path,
    remote_part_size: u64,
    locale: Locale,
) -> Result<Value, Box<dyn Error>> {
    multipart_upload_to(
        library,
        root,
        chat,
        source,
        receipt_path,
        remote_part_size,
        None,
        locale,
    )
}

pub struct DirectoryMultipartUpload<'a> {
    pub space: &'a Path,
    pub directory: &'a str,
    pub source: &'a Path,
    pub receipt: &'a Path,
    pub part_size: u64,
}

pub fn directory_multipart_upload(
    library: &Path,
    root: &Path,
    request: DirectoryMultipartUpload<'_>,
    locale: Locale,
) -> Result<Value, Box<dyn Error>> {
    let (chat, target) = directory_target(request.space, request.directory)?;
    multipart_upload_to(
        library,
        root,
        chat,
        request.source,
        request.receipt,
        request.part_size,
        Some(&target),
        locale,
    )
}

#[expect(
    clippy::too_many_arguments,
    reason = "Internal extension of the existing multipart upload entry point"
)]
fn multipart_upload_to(
    library: &Path,
    root: &Path,
    chat: i64,
    source: &Path,
    receipt_path: &Path,
    remote_part_size: u64,
    target: Option<&Value>,
    locale: Locale,
) -> Result<Value, Box<dyn Error>> {
    if chat == 0 || remote_part_size == 0 {
        return Err(message("error.multipart_size").into());
    }
    if !super::desktop_mode()
        && (!std::io::stdin().is_terminal() || !std::io::stderr().is_terminal())
    {
        return Err(message("error.terminal").into());
    }
    super::Config::load(root)?.request()?;
    let _receipt_lock = recovery::lock_receipt(receipt_path)?;
    let mut receipt = if receipt_path.exists() {
        load_multipart_receipt(receipt_path)?
    } else {
        let operation_id = recovery::operation_id(source)?;
        let mut engine = Engine::open(root)?;
        let local_path = format!("/.multipart/{operation_id}");
        let task = engine.enqueue(source, &local_path, DEFAULT_CHUNK_SIZE)?;
        engine.run(task.id, None)?;
        let manifest =
            engine.remote_manifest(&local_path, operation_id.clone(), remote_part_size)?;
        let receipt = MultipartReceipt {
            version: 1,
            status: "parts_pending".into(),
            chat_id: chat.to_string(),
            source_path: local_path,
            operation_id,
            account_id: None,
            manifest_message_id: None,
            manifest_sha256: None,
            manifest,
            directory_target: target.cloned(),
        };
        let mut temporary = tempfile::NamedTempFile::new_in(
            receipt_path
                .parent()
                .filter(|path| !path.as_os_str().is_empty())
                .unwrap_or_else(|| Path::new(".")),
        )?;
        serde_json::to_writer(temporary.as_file_mut(), &receipt)?;
        temporary.as_file().sync_all()?;
        temporary.persist_noclobber(receipt_path)?;
        receipt
    };
    if receipt.version != 1
        || receipt.chat_id != chat.to_string()
        || receipt.manifest.remote_part_size != remote_part_size
        || receipt.directory_target.as_ref() != target
    {
        return Err(message("error.multipart_source").into());
    }
    receipt.manifest.validate()?;
    let engine = Engine::open(root)?;
    let staging_root = root
        .join("telegram/staging/multipart")
        .join(&receipt.operation_id);
    fs::create_dir_all(&staging_root)?;
    let staging_root = staging_root.canonicalize()?;
    let _workspace_lock = recovery::lock_receipt(
        &staging_root
            .parent()
            .ok_or_else(|| message("error.multipart_receipt"))?
            .join(&receipt.operation_id),
    )?;
    with_session(library, root, false, locale, |client, account| {
        multipart_with(
            client,
            &account,
            &engine,
            receipt_path,
            &staging_root,
            &mut receipt,
            locale,
        )
    })
}

fn multipart_with(
    client: &mut impl Transport,
    account: &Value,
    engine: &Engine,
    receipt_path: &Path,
    staging_root: &Path,
    receipt: &mut MultipartReceipt,
    locale: Locale,
) -> Result<Value, Box<dyn Error>> {
    let account_id = account["user_id"]
        .as_i64()
        .ok_or_else(|| message("error.account_response"))?
        .to_string();
    if let Some(target) = &receipt.directory_target {
        if target["account_id"] != account_id.as_str() {
            return Err(message("error.receipt_account").into());
        }
        recovery::topic_id(target)?.ok_or_else(|| message("error.receipt"))?;
    }
    if receipt
        .account_id
        .as_ref()
        .is_some_and(|id| id != &account_id)
    {
        return Err(message("error.receipt_account").into());
    }
    receipt.account_id = Some(account_id.clone());
    replace_multipart_receipt(receipt_path, receipt)?;
    let chat = receipt.chat_id.parse::<i64>()?;
    // Recompute the plan from verified local blobs before sending any part.
    let expected = engine.remote_manifest(
        &receipt.source_path,
        &receipt.operation_id,
        receipt.manifest.remote_part_size,
    )?;
    if expected.file_sha256 != receipt.manifest.file_sha256
        || expected.file_size != receipt.manifest.file_size
        || expected.parts.len() != receipt.manifest.parts.len()
        || expected
            .parts
            .iter()
            .zip(&receipt.manifest.parts)
            .any(|(a, b)| {
                a.offset != b.offset
                    || a.size != b.size
                    || a.sha256 != b.sha256
                    || a.local_chunks != b.local_chunks
            })
    {
        return Err(message("error.multipart_source").into());
    }
    for index in 0..receipt.manifest.parts.len() {
        let part = receipt.manifest.parts[index].clone();
        if part.state == RemotePartState::Confirmed {
            continue;
        }
        let part_path = multipart_part_receipt_path(receipt_path, part.ordinal);
        let _lock = recovery::lock_receipt(&part_path)?;
        let stage = staging_root.join(format!("part-{:06}.bin", part.ordinal));
        let expected_sha = part
            .sha256
            .as_ref()
            .ok_or_else(|| message("error.multipart_receipt"))?;
        let operation = part_operation_id(&receipt.operation_id, part.ordinal);
        let mut child = if part_path.exists() {
            let child = recovery::load(&part_path)?;
            validate_child(
                &child,
                &operation,
                &account_id,
                chat,
                part.size,
                expected_sha,
            )?;
            child
        } else {
            if part.state != RemotePartState::Pending {
                return Err(message("error.multipart_part_pending").into());
            }
            // No send was attempted without a durable child receipt.
            if stage.exists() {
                verify_stage(&stage, part.size, expected_sha)?;
            } else {
                engine.write_remote_part(
                    &receipt.source_path,
                    &receipt.manifest,
                    part.ordinal,
                    &stage,
                )?;
            }
            let mut child = json!({"version":2,"status":"prepared","operation_id":operation,
                "account_id":account_id,"chat_id":receipt.chat_id,"size":part.size,"sha256":expected_sha,"staging_path":stage});
            apply_directory_target(&mut child, receipt.directory_target.as_ref());
            replace_receipt(&part_path, &child)?;
            child
        };
        validate_directory_target(&child, receipt.directory_target.as_ref())?;
        if child["status"] == "prepared" {
            if stage.exists() {
                verify_stage(&stage, part.size, expected_sha)?;
            } else {
                engine.write_remote_part(
                    &receipt.source_path,
                    &receipt.manifest,
                    part.ordinal,
                    &stage,
                )?;
            }
            child["staging_path"] = serde_json::to_value(&stage)?;
            replace_receipt(&part_path, &child)?;
            receipt.status = "parts_sending".into();
            receipt
                .manifest
                .transition_part(part.ordinal, RemotePartState::Sending)?;
            replace_multipart_receipt(receipt_path, receipt)?;
            send_staged(
                client, account, chat, &stage, &part_path, &mut child, locale,
            )?;
        } else if child["status"] != "uploaded" {
            child = recovery::reconcile_with(client, &mut child, &part_path, 10, false, locale)?;
        }
        if child["status"] != "uploaded" {
            return Err(message("error.multipart_part_pending").into());
        }
        if receipt.manifest.parts[index].state == RemotePartState::Pending {
            receipt
                .manifest
                .transition_part(part.ordinal, RemotePartState::Sending)?;
        }
        receipt.manifest.confirm_part(
            part.ordinal,
            child["message_id"]
                .as_str()
                .ok_or_else(|| message("error.multipart_receipt"))?,
            expected_sha,
        )?;
        receipt.status = "parts_pending".into();
        replace_multipart_receipt(receipt_path, receipt)?;
        // Keep retained staging until a later explicit cleanup policy.
    }
    receipt.status = "parts_uploaded".into();
    replace_multipart_receipt(receipt_path, receipt)?;
    publish_manifest(client, account, receipt_path, staging_root, receipt, locale)?;
    if receipt.status == "uploaded" {
        for part in &receipt.manifest.parts {
            let path = staging_root.join(format!("part-{:06}.bin", part.ordinal));
            match fs::remove_file(path) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(error.into()),
            }
        }
        match fs::remove_file(staging_root.join("manifest.json")) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
        replace_receipt(
            &staging_root.join(".tele-drive-complete"),
            &json!({
                "version":1,"operation_id":receipt.operation_id,"manifest_message_id":receipt.manifest_message_id,
                "manifest_sha256":receipt.manifest_sha256
            }),
        )?;
    }
    Ok(serde_json::to_value(receipt)?)
}

fn publish_manifest(
    client: &mut impl Transport,
    account: &Value,
    receipt_path: &Path,
    staging_root: &Path,
    receipt: &mut MultipartReceipt,
    locale: Locale,
) -> Result<(), Box<dyn Error>> {
    if !receipt.manifest.is_fully_confirmed() {
        return Err(message("error.multipart_part_pending").into());
    }
    let chat = receipt.chat_id.parse::<i64>()?;
    let envelope = json!({"format":"tele-drive-multipart","version":1,"chat_id":receipt.chat_id,
        "manifest":receipt.manifest});
    let bytes = serde_json::to_vec(&envelope)?;
    let sha = Sha256::digest(&bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    let stage = staging_root.join("manifest.json");
    let operation = part_operation_id(&receipt.operation_id, u64::MAX);
    let mut name = receipt_path.as_os_str().to_os_string();
    name.push(".manifest.json");
    let path = Path::new(&name);
    let _lock = recovery::lock_receipt(path)?;
    let mut child = if path.exists() {
        let child = recovery::load(path)?;
        validate_child(
            &child,
            &operation,
            receipt
                .account_id
                .as_deref()
                .ok_or_else(|| message("error.multipart_receipt"))?,
            chat,
            bytes.len() as u64,
            &sha,
        )?;
        child
    } else {
        if receipt.manifest_message_id.is_some() {
            return Err(message("error.multipart_receipt").into());
        }
        replace_receipt(&stage, &envelope)?;
        // Hash the exact persisted JSON bytes used by the upload.
        verify_stage(&stage, bytes.len() as u64, &sha)?;
        let mut child = json!({"version":2,"status":"prepared","operation_id":operation,
            "account_id":receipt.account_id,"chat_id":receipt.chat_id,"size":bytes.len(),"sha256":sha,"staging_path":stage});
        apply_directory_target(&mut child, receipt.directory_target.as_ref());
        replace_receipt(path, &child)?;
        child
    };
    validate_directory_target(&child, receipt.directory_target.as_ref())?;
    receipt.status = "publishing_manifest".into();
    replace_multipart_receipt(receipt_path, receipt)?;
    if child["status"] == "prepared" {
        if !stage.exists() {
            replace_receipt(&stage, &envelope)?;
        }
        verify_stage(&stage, bytes.len() as u64, &sha)?;
        child["staging_path"] = serde_json::to_value(&stage)?;
        send_staged(client, account, chat, &stage, path, &mut child, locale)?;
    } else if child["status"] != "uploaded" {
        child = recovery::reconcile_with(client, &mut child, path, 10, false, locale)?;
    }
    if child["status"] != "uploaded" {
        return Err(message("error.multipart_part_pending").into());
    }
    receipt.manifest_message_id = Some(
        child["message_id"]
            .as_str()
            .ok_or_else(|| message("error.multipart_receipt"))?
            .to_owned(),
    );
    receipt.manifest_sha256 = Some(sha);
    receipt.status = "uploaded".into();
    replace_multipart_receipt(receipt_path, receipt)?;
    Ok(())
}

fn validate_child(
    child: &Value,
    operation: &str,
    account: &str,
    chat: i64,
    size: u64,
    sha: &str,
) -> Result<(), Box<dyn Error>> {
    if child["version"] != 2
        || child["operation_id"] != operation
        || child["account_id"] != account
        || child["chat_id"]
            .as_str()
            .and_then(|id| id.parse::<i64>().ok())
            != Some(chat)
        || child["size"] != size
        || child["sha256"] != sha
    {
        return Err(message("error.receipt_mismatch").into());
    }
    Ok(())
}

const DIRECTORY_FIELDS: [&str; 4] = ["forum_topic_id", "topic_name", "directory_id", "space_id"];

fn apply_directory_target(child: &mut Value, target: Option<&Value>) {
    if let Some(target) = target {
        for field in DIRECTORY_FIELDS {
            child[field] = target[field].clone();
        }
    }
}

fn validate_directory_target(child: &Value, target: Option<&Value>) -> Result<(), Box<dyn Error>> {
    for field in DIRECTORY_FIELDS {
        if child.get(field) != target.and_then(|target| target.get(field)) {
            return Err(message("error.receipt_mismatch").into());
        }
    }
    Ok(())
}

fn verify_stage(path: &Path, size: u64, sha: &str) -> Result<(), Box<dyn Error>> {
    if digest(&mut File::open(path)?)? != (size, sha.to_owned()) {
        return Err(message("error.integrity").into());
    }
    Ok(())
}

fn load_multipart_receipt(path: &Path) -> Result<MultipartReceipt, Box<dyn Error>> {
    let receipt: MultipartReceipt =
        serde_json::from_reader(File::open(path)?.take(32 * 1024 * 1024))?;
    if receipt.version != 1
        || receipt.operation_id != receipt.manifest.operation_id
        || receipt.source_path != format!("/.multipart/{}", receipt.operation_id)
        || receipt.chat_id.parse::<i64>().ok().is_none_or(|id| id == 0)
    {
        return Err(message("error.multipart_receipt").into());
    }
    receipt.manifest.validate()?;
    Ok(receipt)
}

fn replace_multipart_receipt(
    path: &Path,
    receipt: &MultipartReceipt,
) -> Result<(), Box<dyn Error>> {
    replace_receipt(path, &serde_json::to_value(receipt)?)
}

fn multipart_part_receipt_path(path: &Path, ordinal: u64) -> std::path::PathBuf {
    let mut value = path.as_os_str().to_os_string();
    value.push(format!(".part-{ordinal:06}.json"));
    Path::new(&value).to_path_buf()
}

fn part_operation_id(operation_id: &str, ordinal: u64) -> String {
    let mut hasher = Sha256::new();
    hasher.update(operation_id.as_bytes());
    hasher.update(ordinal.to_le_bytes());
    hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

pub fn multipart_download(
    library: &Path,
    root: &Path,
    chat: i64,
    message_id: i64,
    expected: &str,
    destination: &Path,
    locale: Locale,
) -> Result<Value, Box<dyn Error>> {
    if chat == 0
        || message_id <= 0
        || expected.len() != 64
        || !expected.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return Err(message("error.transfer_input").into());
    }
    if destination.exists() {
        return Err(message("error.conflict").into());
    }
    let workspace_key = format!("{}:{message_id}:{}", chat, expected.to_ascii_lowercase());
    let workspace_id = Sha256::digest(workspace_key.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    let downloads = root.join("telegram/downloads");
    fs::create_dir_all(root.join("telegram"))?;
    ensure_directory(&root.join("telegram"))?;
    ensure_directory(&downloads)?;
    let workspace = downloads.join(workspace_id);
    ensure_directory(&workspace)?;
    let _download_lock = recovery::lock_receipt(&workspace.join("state"))?;
    ensure_directory(&workspace)?;
    if destination.exists() {
        return Err(message("error.conflict").into());
    }
    with_session(library, root, false, locale, |client, _| {
        multipart_download_with(
            client,
            chat,
            message_id,
            expected,
            destination,
            &workspace,
            locale,
        )
    })
}

fn multipart_download_with(
    client: &mut impl Transport,
    chat: i64,
    message_id: i64,
    expected: &str,
    destination: &Path,
    workspace: &Path,
    locale: Locale,
) -> Result<Value, Box<dyn Error>> {
    multipart_download_checked(
        client,
        chat,
        message_id,
        (expected, None),
        destination,
        workspace,
        locale,
    )
}

fn multipart_download_checked(
    client: &mut impl Transport,
    chat: i64,
    message_id: i64,
    expected: (&str, Option<&str>),
    destination: &Path,
    workspace: &Path,
    locale: Locale,
) -> Result<Value, Box<dyn Error>> {
    let (expected, content_sha256) = expected;
    ensure_directory(workspace)?;
    let parent = destination
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let mut output = tempfile::NamedTempFile::new_in(parent)?;
    let manifest_path = workspace.join("manifest.json");
    if !verified_cached_file(&manifest_path, None, expected)? {
        download_with_limit(
            client,
            chat,
            message_id,
            expected,
            &manifest_path,
            locale,
            Some(32 * 1024 * 1024),
        )?;
    }
    let envelope: Value =
        serde_json::from_reader(File::open(&manifest_path)?.take(32 * 1024 * 1024))?;
    if envelope["format"] != "tele-drive-multipart"
        || envelope["version"] != 1
        || envelope["chat_id"]
            .as_str()
            .and_then(|id| id.parse::<i64>().ok())
            != Some(chat)
    {
        return Err(message("error.multipart_receipt").into());
    }
    let manifest: RemoteFileManifest = serde_json::from_value(envelope["manifest"].clone())?;
    manifest.validate()?;
    if !manifest.is_fully_confirmed() {
        return Err(message("error.multipart_receipt").into());
    }
    if content_sha256.is_some_and(|expected| !expected.eq_ignore_ascii_case(&manifest.file_sha256))
    {
        return Err(message("error.integrity").into());
    }
    let mut whole = Sha256::new();
    let mut size = 0_u64;
    let mut resumed_parts = 0_usize;
    for part in &manifest.parts {
        let id = part
            .message_id
            .as_deref()
            .and_then(|id| id.parse::<i64>().ok())
            .filter(|id| *id > 0)
            .ok_or_else(|| message("error.multipart_receipt"))?;
        let sha = part
            .sha256
            .as_deref()
            .ok_or_else(|| message("error.multipart_receipt"))?;
        let path = workspace.join(format!("part-{:06}.bin", part.ordinal));
        let cached = verified_cached_part(&path, part.size, sha)?;
        if cached {
            resumed_parts += 1;
        } else {
            download_with(client, chat, id, sha, &path, locale)?;
            if !verified_cached_part(&path, part.size, sha)? {
                return Err(message("error.integrity").into());
            }
        }
        let mut input = File::open(&path)?;
        let mut buffer = vec![0; 1024 * 1024];
        loop {
            let count = input.read(&mut buffer)?;
            if count == 0 {
                break;
            }
            use std::io::Write;
            output.write_all(&buffer[..count])?;
            whole.update(&buffer[..count]);
            size += count as u64;
        }
        drop(input);
    }
    let sha = whole
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    if size != manifest.file_size || sha != manifest.file_sha256 {
        return Err(message("error.integrity").into());
    }
    output.as_file().sync_all()?;
    output.persist_noclobber(destination)?;
    for part in &manifest.parts {
        let _ = fs::remove_file(workspace.join(format!("part-{:06}.bin", part.ordinal)));
    }
    let _ = fs::remove_file(manifest_path);
    Ok(
        json!({"status":"verified","size":size,"sha256":sha,"parts":manifest.parts.len(),
            "resumed_parts":resumed_parts,"manifest_message_id":message_id.to_string(),"destination":destination,"cold_download_verified":false}),
    )
}

pub struct RecoveryDownload<'a> {
    pub chat: i64,
    pub message: i64,
    pub sha256: &'a str,
    pub destination: &'a Path,
    pub multipart: bool,
    pub content_sha256: &'a str,
    pub encrypted: bool,
}

fn publish_decrypted(
    plaintext: &Path,
    destination: &Path,
    expected_sha256: &str,
) -> Result<(u64, String), Box<dyn Error>> {
    let (size, sha256) = digest(&mut File::open(plaintext)?)?;
    if !sha256.eq_ignore_ascii_case(expected_sha256) {
        return Err(message("error.integrity").into());
    }
    let parent = destination
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let mut output = tempfile::NamedTempFile::new_in(parent)?;
    std::io::copy(&mut File::open(plaintext)?, output.as_file_mut())?;
    output.as_file().sync_all()?;
    match output.persist_noclobber(destination) {
        Ok(_) => {}
        Err(error) if error.error.kind() == std::io::ErrorKind::AlreadyExists => {
            return Err(message("error.conflict").into());
        }
        Err(error) => return Err(error.error.into()),
    }
    Ok((size, sha256))
}

#[expect(
    clippy::too_many_arguments,
    reason = "Encrypted download verification requires explicit hashes and key"
)]
fn multipart_download_encrypted_with(
    client: &mut impl Transport,
    root: &Path,
    chat: i64,
    message_id: i64,
    manifest_sha256: &str,
    plaintext_sha256: &str,
    key: &[u8; 32],
    destination: &Path,
    locale: Locale,
) -> Result<Value, Box<dyn Error>> {
    let workspace_key = format!(
        "{}:{}:{}",
        chat,
        message_id,
        manifest_sha256.to_ascii_lowercase()
    );
    let workspace_id = Sha256::digest(workspace_key.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    let downloads = root.join("telegram/downloads");
    ensure_directory(&root.join("telegram"))?;
    ensure_directory(&downloads)?;
    let workspace = downloads.join(workspace_id);
    ensure_directory(&workspace)?;
    let _lock = recovery::lock_receipt(&workspace.join("state"))?;
    let temporary = tempfile::tempdir_in(root.join("telegram"))?;
    let ciphertext = temporary.path().join("ciphertext.bin");
    let report = multipart_download_checked(
        client,
        chat,
        message_id,
        (manifest_sha256, None),
        &ciphertext,
        &workspace,
        locale,
    )?;
    let plaintext = temporary.path().join("plaintext.bin");
    let decrypted_size = tele_drive_core::crypto::decrypt_file(key, &ciphertext, &plaintext)?;
    let (size, sha256) = publish_decrypted(&plaintext, destination, plaintext_sha256)?;
    if size != decrypted_size {
        return Err(message("error.integrity").into());
    }
    Ok(json!({
        "status": "verified",
        "encrypted": true,
        "size": size,
        "sha256": sha256,
        "manifest_sha256": manifest_sha256,
        "parts": report["parts"],
        "resumed_parts": report["resumed_parts"],
        "manifest_message_id": message_id.to_string(),
        "destination": destination,
        "cold_download_verified": false
    }))
}

#[expect(
    clippy::too_many_arguments,
    reason = "Encrypted multipart download inputs mirror the plaintext entry point"
)]
pub fn multipart_download_encrypted(
    library: &Path,
    root: &Path,
    chat: i64,
    message_id: i64,
    manifest_sha256: &str,
    plaintext_sha256: &str,
    key: &[u8; 32],
    destination: &Path,
    locale: Locale,
) -> Result<Value, Box<dyn Error>> {
    if chat == 0
        || message_id <= 0
        || manifest_sha256.len() != 64
        || !manifest_sha256.bytes().all(|b| b.is_ascii_hexdigit())
        || plaintext_sha256.len() != 64
        || !plaintext_sha256.bytes().all(|b| b.is_ascii_hexdigit())
        || destination.exists()
    {
        return Err(message("error.transfer_input").into());
    }
    with_session(library, root, false, locale, |client, _| {
        multipart_download_encrypted_with(
            client,
            root,
            chat,
            message_id,
            manifest_sha256,
            plaintext_sha256,
            key,
            destination,
            locale,
        )
    })
}

#[expect(
    clippy::too_many_arguments,
    reason = "Encrypted download verification requires explicit hashes and key"
)]
fn download_encrypted_with(
    client: &mut impl Transport,
    root: &Path,
    chat: i64,
    message_id: i64,
    ciphertext_sha256: &str,
    plaintext_sha256: &str,
    key: &[u8; 32],
    destination: &Path,
    locale: Locale,
) -> Result<Value, Box<dyn Error>> {
    ensure_directory(&root.join("telegram"))?;
    let temporary = tempfile::tempdir_in(root.join("telegram"))?;
    let ciphertext = temporary.path().join("ciphertext.bin");
    let report = download_with(
        client,
        chat,
        message_id,
        ciphertext_sha256,
        &ciphertext,
        locale,
    )?;
    let plaintext = temporary.path().join("plaintext.bin");
    let decrypted_size = tele_drive_core::crypto::decrypt_file(key, &ciphertext, &plaintext)?;
    let (size, sha256) = publish_decrypted(&plaintext, destination, plaintext_sha256)?;
    if size != decrypted_size {
        return Err(message("error.integrity").into());
    }
    Ok(json!({
        "status": "verified",
        "encrypted": true,
        "size": size,
        "sha256": sha256,
        "ciphertext_sha256": ciphertext_sha256,
        "destination": destination,
        "cold_download_verified": false,
        "cipher_report": report
    }))
}

#[expect(
    clippy::too_many_arguments,
    reason = "Encrypted download inputs mirror the plaintext entry point"
)]
pub fn download_encrypted(
    library: &Path,
    root: &Path,
    chat: i64,
    message_id: i64,
    ciphertext_sha256: &str,
    plaintext_sha256: &str,
    key: &[u8; 32],
    destination: &Path,
    locale: Locale,
) -> Result<Value, Box<dyn Error>> {
    if chat == 0
        || message_id <= 0
        || ciphertext_sha256.len() != 64
        || !ciphertext_sha256.bytes().all(|b| b.is_ascii_hexdigit())
        || plaintext_sha256.len() != 64
        || !plaintext_sha256.bytes().all(|b| b.is_ascii_hexdigit())
        || destination.exists()
    {
        return Err(message("error.transfer_input").into());
    }
    with_session(library, root, false, locale, |client, _| {
        download_encrypted_with(
            client,
            root,
            chat,
            message_id,
            ciphertext_sha256,
            plaintext_sha256,
            key,
            destination,
            locale,
        )
    })
}

pub fn recovery_downloads(
    library: &Path,
    root: &Path,
    files: &[RecoveryDownload<'_>],
    key: Option<&[u8; 32]>,
    locale: Locale,
    mut checkpoint: impl FnMut(&[Value]) -> Result<(), Box<dyn Error>>,
) -> Result<Vec<Value>, Box<dyn Error>> {
    if files.is_empty() {
        return Ok(Vec::new());
    }
    let reports = with_session(library, root, false, locale, |client, _| {
        let mut reports = Vec::new();
        for file in files {
            let result = (|| -> Result<Value, Box<dyn Error>> {
                if file.encrypted {
                    let key = key.ok_or_else(|| message("error.vault_material"))?;
                    return if file.multipart {
                        multipart_download_encrypted_with(
                            client,
                            root,
                            file.chat,
                            file.message,
                            file.sha256,
                            file.content_sha256,
                            key,
                            file.destination,
                            locale,
                        )
                    } else {
                        download_encrypted_with(
                            client,
                            root,
                            file.chat,
                            file.message,
                            file.sha256,
                            file.content_sha256,
                            key,
                            file.destination,
                            locale,
                        )
                    };
                }
                Ok(if file.multipart {
                    let key = format!(
                        "{}:{}:{}",
                        file.chat,
                        file.message,
                        file.sha256.to_ascii_lowercase()
                    );
                    let id = Sha256::digest(key.as_bytes())
                        .iter()
                        .map(|byte| format!("{byte:02x}"))
                        .collect::<String>();
                    let downloads = root.join("telegram/downloads");
                    ensure_directory(&downloads)?;
                    let workspace = downloads.join(id);
                    ensure_directory(&workspace)?;
                    let _lock = recovery::lock_receipt(&workspace.join("state"))?;
                    multipart_download_checked(
                        client,
                        file.chat,
                        file.message,
                        (file.sha256, Some(file.content_sha256)),
                        file.destination,
                        &workspace,
                        locale,
                    )?
                } else {
                    download_with(
                        client,
                        file.chat,
                        file.message,
                        file.sha256,
                        file.destination,
                        locale,
                    )?
                })
            })();
            let report = match result {
                Ok(report) => report,
                Err(error) => {
                    json!({"status":"failed","diagnostic":locale.error_json(error.as_ref())})
                }
            };
            reports.push(report);
            checkpoint(&reports)?;
        }
        Ok(serde_json::to_value(reports)?)
    })?;
    Ok(serde_json::from_value(reports)?)
}

fn verified_cached_part(
    path: &Path,
    expected_size: u64,
    expected_sha: &str,
) -> Result<bool, Box<dyn Error>> {
    verified_cached_file(path, Some(expected_size), expected_sha)
}

fn verified_cached_file(
    path: &Path,
    expected_size: Option<u64>,
    expected_sha: &str,
) -> Result<bool, Box<dyn Error>> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error.into()),
    };
    if !metadata.file_type().is_file() {
        return Err(message("error.integrity").into());
    }
    if expected_size.is_some_and(|size| size != metadata.len())
        || (expected_size.is_none() && metadata.len() > 32 * 1024 * 1024)
    {
        fs::remove_file(path)?;
        return Ok(false);
    }
    let (size, sha) = digest(&mut File::open(path)?)?;
    if expected_size.is_none_or(|expected| expected == size)
        && sha.eq_ignore_ascii_case(expected_sha)
    {
        return Ok(true);
    }
    fs::remove_file(path)?;
    Ok(false)
}

fn ensure_directory(path: &Path) -> Result<(), Box<dyn Error>> {
    match fs::create_dir(path) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(error.into()),
    }
    let metadata = fs::symlink_metadata(path)?;
    if !metadata.file_type().is_dir() {
        return Err(message("error.integrity").into());
    }
    Ok(())
}

pub(super) struct ManifestDocumentRequest<'a> {
    pub chat: i64,
    pub operation_id: &'a str,
    pub envelope: &'a [u8],
    pub stage_path: &'a Path,
    pub child_receipt: &'a Path,
    pub topic: Option<(i32, &'a str)>,
}

/// Publish a JSON manifest document into a chat or forum topic with a
/// resumable child receipt. Existing uploaded checkpoints are reused after
/// validating their operation, size and digest.
pub(super) fn send_manifest_document(
    client: &mut impl Transport,
    account: &Value,
    request: ManifestDocumentRequest<'_>,
    locale: Locale,
) -> Result<String, Box<dyn Error>> {
    let account_id = account["user_id"]
        .as_i64()
        .ok_or_else(|| message("error.account_response"))?
        .to_string();
    let sha = Sha256::digest(request.envelope)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    let size = request.envelope.len() as u64;
    let parent = request
        .stage_path
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;
    if request.stage_path.exists() {
        verify_stage(request.stage_path, size, &sha)?;
    } else {
        let mut temporary = tempfile::NamedTempFile::new_in(parent)?;
        std::io::Write::write_all(&mut temporary, request.envelope)?;
        temporary.as_file().sync_all()?;
        match temporary.persist_noclobber(request.stage_path) {
            Ok(_) => {}
            Err(error) if error.error.kind() == std::io::ErrorKind::AlreadyExists => {
                verify_stage(request.stage_path, size, &sha)?;
            }
            Err(error) => return Err(error.error.into()),
        }
    }
    let mut pending = json!({
        "version": 2,
        "status": "prepared",
        "operation_id": request.operation_id,
        "account_id": account_id,
        "chat_id": request.chat.to_string(),
        "size": size,
        "sha256": sha,
        "staging_path": request.stage_path
    });
    if let Some((topic, name)) = request.topic {
        pending["forum_topic_id"] = topic.to_string().into();
        pending["topic_name"] = name.into();
    }
    let mut child = if request.child_receipt.exists() {
        let child = recovery::load(request.child_receipt)?;
        validate_child(
            &child,
            request.operation_id,
            &account_id,
            request.chat,
            size,
            &sha,
        )?;
        child
    } else {
        replace_receipt(request.child_receipt, &pending)?;
        pending
    };
    if child["status"] == "prepared" {
        send_staged(
            client,
            account,
            request.chat,
            request.stage_path,
            request.child_receipt,
            &mut child,
            locale,
        )?;
    } else if child["status"] != "uploaded" {
        child =
            recovery::reconcile_with(client, &mut child, request.child_receipt, 10, false, locale)?;
    }
    if child["status"] != "uploaded" {
        return Err(message("error.multipart_part_pending").into());
    }
    child["message_id"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| message("error.multipart_receipt").into())
}

pub(super) fn send_staged(
    client: &mut impl Transport,
    account: &Value,
    chat: i64,
    path: &Path,
    receipt_path: &Path,
    pending: &mut Value,
    locale: Locale,
) -> Result<Value, Box<dyn Error>> {
    let account_id = account["user_id"]
        .as_i64()
        .ok_or_else(|| message("error.account_response"))?;
    if let Some(recorded) = pending["account_id"]
        .as_str()
        .and_then(|value| value.parse::<i64>().ok())
        && recorded != account_id
    {
        return Err(message("error.receipt_account").into());
    }
    if account_id == chat {
        client.send(&json!({"@type":"createPrivateChat","user_id":chat,"force":false,"@extra":"transfer_self"}))?;
        let target = wait_for(client, "transfer_self", locale)?;
        if target["@type"] != "chat" || target["id"].as_i64() != Some(chat) {
            return Err(message("error.transfer_response").into());
        }
    }
    let topic = recovery::topic_id(pending)?;
    if let Some(topic) = topic {
        let details = super::forum::query(
            client,
            json!({"@type":"getChat","chat_id":chat}),
            "transfer_topic_chat",
            locale,
        )?;
        let found = super::forum::query(
            client,
            json!({"@type":"getForumTopic","chat_id":chat,"forum_topic_id":topic}),
            "transfer_topic",
            locale,
        )?;
        if details["@type"] != "chat"
            || details["id"] != chat
            || details["message_auto_delete_time"] != 0
            || details["type"]["@type"] != "chatTypeSupergroup"
            || details["type"]["is_channel"] != false
            || found["@type"] != "forumTopic"
            || found["info"]["chat_id"] != chat
            || found["info"]["forum_topic_id"] != topic
            || found["info"]["name"] != pending["topic_name"]
            || found["info"]["is_closed"] != false
            || found["info"]["is_hidden"] != false
        {
            return Err(message("error.topic_settings").into());
        }
    }
    let topic = topic.map(|id| json!({"@type":"messageTopicForum","forum_topic_id":id}));
    pending["account_id"] = account_id.to_string().into();
    recovery::set_status(pending, recovery::ReceiptStatus::Pending)?;
    replace_receipt(receipt_path, pending)?;
    client.send(&json!({"@type":"sendMessage","@extra":"transfer_send", "chat_id":chat,
        "topic_id":topic,"reply_to":null,"options":null,"reply_markup":null,
        "input_message_content":{"@type":"inputMessageDocument","document":{"@type":"inputFileLocal","path":path},
            "thumbnail":null,"disable_content_type_detection":true,
            "caption":{"@type":"formattedText","text":recovery::caption(pending)?,"entities":[]}}}))?;
    let sent = wait_sent(client, chat, locale, |id| {
        pending["temporary_message_id"] = id.to_string().into();
        replace_receipt(receipt_path, pending)
    })?;
    if !recovery::matches_receipt(&sent, pending) {
        return Err(message("error.receipt_mismatch").into());
    }
    let id = sent["id"]
        .as_i64()
        .filter(|id| *id > 0)
        .ok_or_else(|| message("error.transfer_response"))?;
    pending["message_id"] = id.to_string().into();
    recovery::set_status(pending, recovery::ReceiptStatus::Uploaded)?;
    pending["download_verified"] = false.into();
    replace_receipt(receipt_path, pending)?;
    Ok(pending.clone())
}

pub fn replace_receipt(path: &Path, value: &Value) -> Result<(), Box<dyn Error>> {
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let mut temporary = tempfile::NamedTempFile::new_in(parent)?;
    serde_json::to_writer(temporary.as_file_mut(), value)?;
    temporary.as_file().sync_all()?;
    #[cfg(test)]
    if std::env::var("TELE_DRIVE_METADATA_CRASH").as_deref() == Ok("before_replace") {
        std::process::exit(93);
    }
    // Windows readers can briefly hold a handle without FILE_SHARE_DELETE.
    // Preserve the fully written temporary file and retry only sharing/access
    // errors. Other failures leave the prior receipt intact.
    for attempt in 0..20 {
        match temporary.persist(path) {
            Ok(_) => return Ok(()),
            Err(error)
                if cfg!(windows)
                    && matches!(error.error.raw_os_error(), Some(5 | 32 | 33))
                    && attempt < 19 =>
            {
                temporary = error.file;
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(error) => return Err(error.into()),
        }
    }
    Ok(())
}

fn wait_sent(
    client: &mut impl Transport,
    chat: i64,
    locale: Locale,
    mut pending: impl FnMut(i64) -> Result<(), Box<dyn Error>>,
) -> Result<Value, Box<dyn Error>> {
    // Native send completion updates can race the correlated initial response.
    // Keep early completion events until its temporary identifier is known.
    let deadline = Instant::now() + DEADLINE;
    let mut early = std::collections::VecDeque::new();
    let initial = loop {
        if Instant::now() >= deadline {
            return Err(message("error.transfer_timeout").into());
        }
        let Some(response) = client.receive(0.25)? else {
            continue;
        };
        if let Some(state) = connection_state(&response) {
            eprintln!("{}", locale.text(state));
        }
        if response["@extra"] == "transfer_send" {
            if response["@type"] == "error" {
                return Err(message("error.telegram_request")
                    .with_code(response["code"].as_i64().unwrap_or_default())
                    .into());
            }
            break response;
        }
        if matches!(
            response["@type"].as_str(),
            Some("updateMessageSendSucceeded" | "updateMessageSendFailed")
        ) && response["message"]["chat_id"].as_i64() == Some(chat)
        {
            if early.len() >= 128 {
                return Err(message("error.transfer_response").into());
            }
            early.push_back(response);
        }
    };
    if initial["@type"] != "message" || initial["chat_id"].as_i64() != Some(chat) {
        return Err(message("error.transfer_response").into());
    }
    if initial.get("sending_state").is_none_or(Value::is_null) {
        return Ok(initial);
    }
    if initial["sending_state"]["@type"] == "messageSendingStateFailed" {
        let temporary_id = initial["id"]
            .as_i64()
            .ok_or_else(|| message("error.transfer_response"))?;
        pending(temporary_id)?;
        return Err(message("error.telegram_request")
            .with_code(
                initial["sending_state"]["error"]["code"]
                    .as_i64()
                    .unwrap_or_default(),
            )
            .into());
    }
    if initial["sending_state"]["@type"] != "messageSendingStatePending" {
        return Err(message("error.transfer_response").into());
    }
    let temporary_id = initial["id"]
        .as_i64()
        .ok_or_else(|| message("error.transfer_response"))?;
    pending(temporary_id)?;
    let deadline = Instant::now() + DEADLINE;
    while Instant::now() < deadline {
        let Some(response) = (if let Some(response) = early.pop_front() {
            Some(response)
        } else {
            client.receive(0.25)?
        }) else {
            continue;
        };
        if response["old_message_id"].as_i64() != Some(temporary_id)
            || response["message"]["chat_id"].as_i64() != Some(chat)
        {
            continue;
        }
        match response["@type"].as_str() {
            Some("updateMessageSendSucceeded") => return Ok(response["message"].clone()),
            Some("updateMessageSendFailed") => {
                return Err(message("error.telegram_request")
                    .with_code(response["error"]["code"].as_i64().unwrap_or_default())
                    .into());
            }
            _ => {}
        }
    }
    Err(message("error.transfer_timeout").into())
}

pub fn download(
    library: &Path,
    root: &Path,
    chat: i64,
    message_id: i64,
    expected: &str,
    destination: &Path,
    locale: Locale,
) -> Result<Value, Box<dyn Error>> {
    if chat == 0
        || message_id <= 0
        || expected.len() != 64
        || !expected.bytes().all(|byte| byte.is_ascii_hexdigit())
    {
        return Err(message("error.transfer_input").into());
    }
    if destination.exists() {
        return Err(message("error.conflict").into());
    }
    with_session(library, root, false, locale, |client, _| {
        download_with(client, chat, message_id, expected, destination, locale)
    })
}

pub fn download_metadata(
    library: &Path,
    root: &Path,
    chat: i64,
    message_id: i64,
    expected: &str,
    destination: &Path,
    locale: Locale,
) -> Result<Value, Box<dyn Error>> {
    if chat == 0
        || message_id <= 0
        || expected.len() != 64
        || !expected.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return Err(message("error.transfer_input").into());
    }
    if destination.exists() {
        return Err(message("error.conflict").into());
    }
    with_session(library, root, false, locale, |client, _| {
        download_with_limit(
            client,
            chat,
            message_id,
            expected,
            destination,
            locale,
            Some(8 * 1024 * 1024),
        )
    })
}

/// Delete one remote version message and, for multipart versions, all part
/// messages referenced by its manifest. This is an irreversible remote mutation.
pub fn delete_remote_message(
    library: &Path,
    root: &Path,
    chat: i64,
    message_id: i64,
    multipart: bool,
    locale: Locale,
) -> Result<Value, Box<dyn Error>> {
    if chat == 0 || message_id <= 0 {
        return Err(message("error.transfer_input").into());
    }
    with_session(library, root, false, locale, |client, _| {
        delete_remote_message_with(client, chat, message_id, multipart, locale)
    })
}

pub(super) fn delete_remote_message_with(
    client: &mut impl Transport,
    chat: i64,
    message_id: i64,
    multipart: bool,
    locale: Locale,
) -> Result<Value, Box<dyn Error>> {
    let mut ids = std::collections::BTreeSet::new();
    ids.insert(message_id);
    if multipart {
        client.send(&json!({"@type":"getMessage","chat_id":chat,"message_id":message_id,"@extra":"sync_manifest_message"}))?;
        let manifest_message = wait_for(client, "sync_manifest_message", locale)?;
        if manifest_message["@type"] != "message"
            || manifest_message["chat_id"].as_i64() != Some(chat)
            || manifest_message["id"].as_i64() != Some(message_id)
            || manifest_message["content"]["@type"] != "messageDocument"
        {
            return Err(message("error.transfer_response").into());
        }
        let document = &manifest_message["content"]["document"]["document"];
        let file_id = document["id"]
            .as_i64()
            .filter(|id| *id > 0)
            .ok_or_else(|| message("error.transfer_response"))?;
        let size = document["size"]
            .as_u64()
            .filter(|size| *size <= 32 * 1024 * 1024)
            .ok_or_else(|| message("error.transfer_response"))?;
        client.send(
            &json!({"@type":"downloadFile","file_id":file_id,"priority":32,
            "offset":0,"limit":0,"synchronous":true,"@extra":"sync_manifest_download"}),
        )?;
        let downloaded = wait_for(client, "sync_manifest_download", locale)?;
        if downloaded["@type"] != "file"
            || downloaded["id"].as_i64() != Some(file_id)
            || downloaded["local"]["is_downloading_completed"] != true
        {
            return Err(message("error.transfer_response").into());
        }
        let path = downloaded["local"]["path"]
            .as_str()
            .ok_or_else(|| message("error.transfer_response"))?;
        let bytes = fs::read(path)?;
        if bytes.len() as u64 != size {
            return Err(message("error.integrity").into());
        }
        let envelope: Value =
            serde_json::from_slice(&bytes).map_err(|_| message("error.transfer_response"))?;
        if envelope["format"] != "tele-drive-multipart"
            || envelope["version"] != 1
            || envelope["chat_id"]
                .as_str()
                .and_then(|id| id.parse::<i64>().ok())
                != Some(chat)
        {
            return Err(message("error.transfer_response").into());
        }
        let parts = envelope["manifest"]["parts"]
            .as_array()
            .filter(|parts| !parts.is_empty())
            .ok_or_else(|| message("error.transfer_response"))?;
        for part in parts {
            let id = part["message_id"]
                .as_str()
                .and_then(|id| id.parse::<i64>().ok())
                .filter(|id| *id > 0)
                .ok_or_else(|| message("error.transfer_response"))?;
            ids.insert(id);
        }
    }
    let message_ids: Vec<i64> = ids.into_iter().collect();
    client.send(
        &json!({"@type":"deleteMessages","chat_id":chat,"message_ids":message_ids,
        "revoke":true,"@extra":"sync_delete"}),
    )?;
    let response = wait_for(client, "sync_delete", locale)?;
    if response["@type"] != "ok" {
        return Err(message("error.transfer_response").into());
    }
    Ok(json!({
        "status": "deleted",
        "chat_id": chat.to_string(),
        "message_ids": message_ids.iter().map(|id| id.to_string()).collect::<Vec<_>>(),
        "revoke": true,
        "multipart": multipart
    }))
}

fn download_with(
    client: &mut impl Transport,
    chat: i64,
    message_id: i64,
    expected: &str,
    destination: &Path,
    locale: Locale,
) -> Result<Value, Box<dyn Error>> {
    download_with_limit(
        client,
        chat,
        message_id,
        expected,
        destination,
        locale,
        None,
    )
}

pub(super) fn download_with_limit(
    client: &mut impl Transport,
    chat: i64,
    message_id: i64,
    expected: &str,
    destination: &Path,
    locale: Locale,
    maximum_size: Option<u64>,
) -> Result<Value, Box<dyn Error>> {
    client.send(&json!({"@type":"getMessage","chat_id":chat,"message_id":message_id,"@extra":"transfer_message"}))?;
    let message = wait_for(client, "transfer_message", locale)?;
    let document = &message["content"]["document"]["document"];
    if message["@type"] != "message"
        || message["chat_id"].as_i64() != Some(chat)
        || message["id"].as_i64() != Some(message_id)
        || message["content"]["@type"] != "messageDocument"
    {
        return Err(crate::i18n::message("error.transfer_response").into());
    }
    let file_id = document["id"]
        .as_i64()
        .filter(|id| *id > 0)
        .ok_or_else(|| crate::i18n::message("error.transfer_response"))?;
    let remote_size = document["size"]
        .as_u64()
        .ok_or_else(|| crate::i18n::message("error.transfer_response"))?;
    if maximum_size.is_some_and(|maximum| remote_size > maximum) {
        return Err(crate::i18n::message("error.integrity").into());
    }
    let cached = document["local"]["is_downloading_completed"] == true;
    client.send(&json!({"@type":"downloadFile","file_id":file_id,"priority":32,"offset":0,"limit":0,"synchronous":true,"@extra":"transfer_download"}))?;
    let downloaded = wait_for(client, "transfer_download", locale)?;
    if downloaded["@type"] != "file"
        || downloaded["id"].as_i64() != Some(file_id)
        || downloaded["local"]["is_downloading_completed"] != true
    {
        return Err(crate::i18n::message("error.transfer_response").into());
    }
    let downloaded_size = downloaded["size"]
        .as_u64()
        .ok_or_else(|| crate::i18n::message("error.transfer_response"))?;
    if maximum_size.is_some_and(|maximum| downloaded_size > maximum) {
        return Err(crate::i18n::message("error.integrity").into());
    }
    let path = downloaded["local"]["path"]
        .as_str()
        .ok_or_else(|| crate::i18n::message("error.transfer_response"))?;
    let parent = destination
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let output = tempfile::NamedTempFile::new_in(parent)?;
    let (size, actual) = publish_verified(
        output,
        Path::new(path),
        destination,
        expected,
        Some(downloaded_size),
    )?;
    Ok(
        json!({"status":"verified","chat_id":chat.to_string(),"message_id":message_id.to_string(),"size":size,"sha256":actual,
            "cache_present_before_request":cached,"cold_download_verified":false,"destination":destination}),
    )
}

pub struct RemoteRangeRequest<'a> {
    pub chat: i64,
    pub message_id: i64,
    pub sha256: &'a str,
    pub content_sha256: &'a str,
    pub multipart: bool,
    pub encrypted: bool,
    pub key: Option<&'a [u8; 32]>,
    pub offset: u64,
    pub length: u32,
}

struct MultipartRangeReader<'a, C: Transport> {
    client: &'a mut C,
    chat: i64,
    manifest: &'a RemoteFileManifest,
    workspace: &'a Path,
    locale: Locale,
    parts_downloaded: u64,
    parts_reused: u64,
    parts_touched: Vec<u64>,
}

impl<C: Transport> MultipartRangeReader<'_, C> {
    fn read_at(&mut self, offset: u64, length: usize) -> Result<Vec<u8>, Box<dyn Error>> {
        if length == 0 {
            return Ok(Vec::new());
        }
        let end = offset
            .checked_add(length as u64)
            .ok_or_else(|| message("error.integrity"))?;
        if end > self.manifest.file_size {
            return Err(message("error.integrity").into());
        }
        let mut result = Vec::with_capacity(length);
        let mut position = offset;
        while position < end {
            let part = self
                .manifest
                .parts
                .iter()
                .find(|part| position >= part.offset && position < part.offset + part.size)
                .ok_or_else(|| message("error.multipart_receipt"))?;
            let part_id = part
                .message_id
                .as_deref()
                .and_then(|id| id.parse::<i64>().ok())
                .filter(|id| *id > 0)
                .ok_or_else(|| message("error.multipart_receipt"))?;
            let part_sha = part
                .sha256
                .as_deref()
                .ok_or_else(|| message("error.multipart_receipt"))?;
            let path = self.workspace.join(format!("part-{:06}.bin", part.ordinal));
            if !self.parts_touched.contains(&part.ordinal) {
                if verified_cached_part(&path, part.size, part_sha)? {
                    self.parts_reused += 1;
                } else {
                    download_with(
                        self.client,
                        self.chat,
                        part_id,
                        part_sha,
                        &path,
                        self.locale,
                    )?;
                    if !verified_cached_part(&path, part.size, part_sha)? {
                        return Err(message("error.integrity").into());
                    }
                    self.parts_downloaded += 1;
                }
                self.parts_touched.push(part.ordinal);
            }
            let within = position - part.offset;
            let take = ((part.offset + part.size) - position).min(end - position);
            use std::io::{Read, Seek, SeekFrom};
            let mut input = File::open(&path)?;
            input.seek(SeekFrom::Start(within))?;
            let mut buffer = vec![0_u8; take as usize];
            input.read_exact(&mut buffer)?;
            result.extend_from_slice(&buffer);
            position += take;
        }
        Ok(result)
    }
}

struct SingleRangeReader<'a, C: Transport> {
    client: &'a mut C,
    expected_ciphertext_sha: &'a str,
    locale: Locale,
    file_id: i64,
    remote_size: u64,
    completed_observed: bool,
    completed_verified: bool,
}

impl<'a, C: Transport> SingleRangeReader<'a, C> {
    fn open(
        client: &'a mut C,
        chat: i64,
        message_id: i64,
        expected_ciphertext_sha: &'a str,
        locale: Locale,
    ) -> Result<Self, Box<dyn Error>> {
        client.send(&json!({"@type":"getMessage","chat_id":chat,"message_id":message_id,"@extra":"transfer_range_message"}))?;
        let found = wait_for(client, "transfer_range_message", locale)?;
        if found["@type"] != "message"
            || found["chat_id"].as_i64() != Some(chat)
            || found["id"].as_i64() != Some(message_id)
            || found["content"]["@type"] != "messageDocument"
        {
            return Err(message("error.transfer_response").into());
        }
        let document = &found["content"]["document"]["document"];
        let file_id = document["id"]
            .as_i64()
            .filter(|id| *id > 0)
            .ok_or_else(|| message("error.transfer_response"))?;
        let remote_size = document["size"]
            .as_u64()
            .ok_or_else(|| message("error.transfer_response"))?;
        Ok(Self {
            client,
            expected_ciphertext_sha,
            locale,
            file_id,
            remote_size,
            completed_observed: false,
            completed_verified: false,
        })
    }

    fn read_at(&mut self, offset: u64, length: usize) -> Result<Vec<u8>, Box<dyn Error>> {
        if length == 0 {
            return Ok(Vec::new());
        }
        let end = offset
            .checked_add(length as u64)
            .ok_or_else(|| message("error.transfer_input"))?;
        if end > self.remote_size {
            return Err(message("error.integrity").into());
        }
        self.client.send(&json!({
            "@type":"downloadFile","file_id":self.file_id,"priority":32,
            "offset":offset,"limit":length,"synchronous":true,"@extra":"transfer_range_download"
        }))?;
        let downloaded = wait_for(self.client, "transfer_range_download", self.locale)?;
        if downloaded["@type"] != "file"
            || downloaded["id"].as_i64() != Some(self.file_id)
            || downloaded["size"].as_u64() != Some(self.remote_size)
        {
            return Err(message("error.transfer_response").into());
        }
        let local = &downloaded["local"];
        let completed = local["is_downloading_completed"] == true;
        let covered = completed
            || (local["download_offset"]
                .as_u64()
                .is_some_and(|start| start <= offset)
                && local["downloaded_prefix_size"]
                    .as_u64()
                    .is_some_and(|prefix| {
                        local["download_offset"]
                            .as_u64()
                            .and_then(|start| start.checked_add(prefix))
                            .is_some_and(|end| end >= offset + length as u64)
                    }));
        if !covered {
            return Err(message("error.transfer_response").into());
        }
        if completed {
            self.completed_observed = true;
        }
        let path = local["path"]
            .as_str()
            .ok_or_else(|| message("error.transfer_response"))?;
        if completed && !self.completed_verified {
            let (size, actual) = digest(&mut File::open(path)?)?;
            if size != self.remote_size
                || !actual.eq_ignore_ascii_case(self.expected_ciphertext_sha)
            {
                return Err(message("error.integrity").into());
            }
            self.completed_verified = true;
        }
        use std::io::{Read, Seek, SeekFrom};
        let mut input = File::open(path)?;
        input.seek(SeekFrom::Start(offset))?;
        let mut bytes = vec![0_u8; length];
        input.read_exact(&mut bytes)?;
        Ok(bytes)
    }
}

pub struct RemoteRange {
    pub bytes: Vec<u8>,
    pub report: Value,
}

/// Read a verified plaintext multipart byte range entirely from the local
/// per-file part cache. Returns `None` when the manifest or any covering part
/// is missing or fails verification, so the caller can fall back to a network
/// session; corrupt cache files are removed by verification.
pub fn remote_range_cached(
    root: &Path,
    request: &RemoteRangeRequest<'_>,
) -> Result<Option<RemoteRange>, Box<dyn Error>> {
    if !request.multipart || request.encrypted {
        return Ok(None);
    }
    let end = request
        .offset
        .checked_add(u64::from(request.length))
        .ok_or_else(|| message("error.transfer_input"))?;
    let workspace_key = format!(
        "{}:{}:{}",
        request.chat,
        request.message_id,
        request.sha256.to_ascii_lowercase()
    );
    let workspace_id = Sha256::digest(workspace_key.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    let workspace = root.join("telegram/downloads").join(workspace_id);
    let manifest_path = workspace.join("manifest.json");
    if !manifest_path.is_file() {
        return Ok(None);
    }
    let _lock = match recovery::lock_receipt(&workspace.join("state")) {
        Ok(lock) => lock,
        Err(_) => return Ok(None),
    };
    if !verified_cached_file(&manifest_path, None, request.sha256)? {
        return Ok(None);
    }
    let envelope: Value =
        serde_json::from_reader(File::open(&manifest_path)?.take(32 * 1024 * 1024))?;
    if envelope["format"] != "tele-drive-multipart"
        || envelope["version"] != 1
        || envelope["chat_id"]
            .as_str()
            .and_then(|id| id.parse::<i64>().ok())
            != Some(request.chat)
    {
        return Ok(None);
    }
    let manifest: RemoteFileManifest = serde_json::from_value(envelope["manifest"].clone())?;
    manifest.validate()?;
    if !manifest.is_fully_confirmed() {
        return Ok(None);
    }
    if !request
        .content_sha256
        .eq_ignore_ascii_case(&manifest.file_sha256)
    {
        return Err(message("error.integrity").into());
    }
    if end > manifest.file_size {
        return Err(message("error.transfer_input").into());
    }
    let mut bytes = Vec::with_capacity(request.length as usize);
    let mut parts_touched = Vec::new();
    let mut parts_reused = 0_u64;
    let mut position = request.offset;
    while position < end {
        let part = manifest
            .parts
            .iter()
            .find(|part| position >= part.offset && position < part.offset + part.size)
            .ok_or_else(|| message("error.multipart_receipt"))?;
        let part_sha = part
            .sha256
            .as_deref()
            .ok_or_else(|| message("error.multipart_receipt"))?;
        let path = workspace.join(format!("part-{:06}.bin", part.ordinal));
        if !verified_cached_part(&path, part.size, part_sha)? {
            return Ok(None);
        }
        if !parts_touched.contains(&part.ordinal) {
            parts_touched.push(part.ordinal);
            parts_reused += 1;
        }
        let within = position - part.offset;
        let take = ((part.offset + part.size) - position).min(end - position);
        use std::io::{Read, Seek, SeekFrom};
        let mut input = File::open(&path)?;
        input.seek(SeekFrom::Start(within))?;
        let mut buffer = vec![0_u8; take as usize];
        input.read_exact(&mut buffer)?;
        bytes.extend_from_slice(&buffer);
        position += take;
    }
    let whole_file = request.offset == 0 && u64::from(request.length) == manifest.file_size;
    let whole_file_verified = if whole_file {
        let actual = Sha256::digest(&bytes)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        if actual != manifest.file_sha256 {
            return Err(message("error.integrity").into());
        }
        true
    } else {
        false
    };
    let report = json!({
        "status": "range",
        "multipart": true,
        "encrypted": false,
        "cache_only": true,
        "offset": request.offset,
        "length": request.length,
        "bytes_read": bytes.len(),
        "file_size": manifest.file_size,
        "manifest_message_id": request.message_id.to_string(),
        "manifest_downloaded": false,
        "parts_touched": parts_touched,
        "parts_downloaded": 0,
        "parts_reused": parts_reused,
        "whole_file_downloaded": whole_file,
        "whole_file_verified": whole_file_verified,
        "part_hashes_verified": true
    });
    Ok(Some(RemoteRange { bytes, report }))
}

/// Read a byte range from a remote version without downloading the whole
/// logical file. Multipart files fetch and verify only the covering parts;
/// single-file messages use a bounded TDLib range download.
pub fn remote_range(
    library: &Path,
    root: &Path,
    request: RemoteRangeRequest<'_>,
    locale: Locale,
) -> Result<RemoteRange, Box<dyn Error>> {
    if request.chat == 0
        || request.message_id <= 0
        || request.sha256.len() != 64
        || !request.sha256.bytes().all(|byte| byte.is_ascii_hexdigit())
        || request.content_sha256.len() != 64
        || !request
            .content_sha256
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit())
        || request.length == 0
        || request.length > 64 * 1024 * 1024
    {
        return Err(message("error.transfer_input").into());
    }
    if let Some(cached) = remote_range_cached(root, &request)? {
        return Ok(cached);
    }
    with_session(library, root, false, locale, |client, _| {
        remote_range_with(client, root, request, locale)
    })
}

pub fn remote_range_with(
    client: &mut impl Transport,
    root: &Path,
    request: RemoteRangeRequest<'_>,
    locale: Locale,
) -> Result<RemoteRange, Box<dyn Error>> {
    let end = request
        .offset
        .checked_add(u64::from(request.length))
        .ok_or_else(|| message("error.transfer_input"))?;
    if request.multipart {
        let workspace_key = format!(
            "{}:{}:{}",
            request.chat,
            request.message_id,
            request.sha256.to_ascii_lowercase()
        );
        let workspace_id = Sha256::digest(workspace_key.as_bytes())
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        let downloads = root.join("telegram/downloads");
        ensure_directory(&root.join("telegram"))?;
        ensure_directory(&downloads)?;
        let workspace = downloads.join(workspace_id);
        ensure_directory(&workspace)?;
        let _lock = recovery::lock_receipt(&workspace.join("state"))?;
        ensure_directory(&workspace)?;
        let manifest_path = workspace.join("manifest.json");
        let mut manifest_downloaded = false;
        if !verified_cached_file(&manifest_path, None, request.sha256)? {
            download_with_limit(
                client,
                request.chat,
                request.message_id,
                request.sha256,
                &manifest_path,
                locale,
                Some(32 * 1024 * 1024),
            )?;
            manifest_downloaded = true;
        }
        let envelope: Value =
            serde_json::from_reader(File::open(&manifest_path)?.take(32 * 1024 * 1024))?;
        if envelope["format"] != "tele-drive-multipart"
            || envelope["version"] != 1
            || envelope["chat_id"]
                .as_str()
                .and_then(|id| id.parse::<i64>().ok())
                != Some(request.chat)
        {
            return Err(message("error.multipart_receipt").into());
        }
        let manifest: RemoteFileManifest = serde_json::from_value(envelope["manifest"].clone())?;
        manifest.validate()?;
        if !manifest.is_fully_confirmed() {
            return Err(message("error.multipart_receipt").into());
        }
        if request.encrypted {
            let key = request.key.ok_or_else(|| message("error.vault_material"))?;
            let mut reader = MultipartRangeReader {
                client,
                chat: request.chat,
                manifest: &manifest,
                workspace: &workspace,
                locale,
                parts_downloaded: 0,
                parts_reused: 0,
                parts_touched: Vec::new(),
            };
            let header = reader.read_at(0, 43)?;
            let plaintext_size = tele_drive_core::crypto::encrypted_file_size(&header)?;
            if end > plaintext_size {
                return Err(message("error.transfer_input").into());
            }
            let bytes = tele_drive_core::crypto::decrypt_range_with(
                key,
                request.offset,
                u64::from(request.length),
                |offset, length| {
                    reader.read_at(offset, length).map_err(|_| {
                        tele_drive_core::Error::Integrity(
                            "encrypted remote range read failed".into(),
                        )
                    })
                },
            )?;
            let whole_file = request.offset == 0 && bytes.len() as u64 == plaintext_size;
            let whole_file_verified = if whole_file {
                let actual = Sha256::digest(&bytes)
                    .iter()
                    .map(|byte| format!("{byte:02x}"))
                    .collect::<String>();
                if !actual.eq_ignore_ascii_case(request.content_sha256) {
                    return Err(message("error.integrity").into());
                }
                true
            } else {
                false
            };
            let report = json!({
                "status": "range",
                "multipart": true,
                "encrypted": true,
                "offset": request.offset,
                "length": request.length,
                "bytes_read": bytes.len(),
                "file_size": plaintext_size,
                "ciphertext_size": manifest.file_size,
                "manifest_message_id": request.message_id.to_string(),
                "manifest_downloaded": manifest_downloaded,
                "parts_touched": reader.parts_touched,
                "parts_downloaded": reader.parts_downloaded,
                "parts_reused": reader.parts_reused,
                "whole_file_downloaded": whole_file,
                "whole_file_verified": whole_file_verified,
                "part_hashes_verified": true
            });
            return Ok(RemoteRange { bytes, report });
        }
        if !request
            .content_sha256
            .eq_ignore_ascii_case(&manifest.file_sha256)
        {
            return Err(message("error.integrity").into());
        }
        if end > manifest.file_size {
            return Err(message("error.transfer_input").into());
        }
        let mut bytes = Vec::with_capacity(request.length as usize);
        let mut parts_downloaded = 0_u64;
        let mut parts_reused = 0_u64;
        let mut parts_touched = Vec::new();
        let mut position = request.offset;
        while position < end {
            let part = manifest
                .parts
                .iter()
                .find(|part| position >= part.offset && position < part.offset + part.size)
                .ok_or_else(|| message("error.multipart_receipt"))?;
            let part_id = part
                .message_id
                .as_deref()
                .and_then(|id| id.parse::<i64>().ok())
                .filter(|id| *id > 0)
                .ok_or_else(|| message("error.multipart_receipt"))?;
            let part_sha = part
                .sha256
                .as_deref()
                .ok_or_else(|| message("error.multipart_receipt"))?;
            let path = workspace.join(format!("part-{:06}.bin", part.ordinal));
            if verified_cached_part(&path, part.size, part_sha)? {
                parts_reused += 1;
            } else {
                download_with(client, request.chat, part_id, part_sha, &path, locale)?;
                if !verified_cached_part(&path, part.size, part_sha)? {
                    return Err(message("error.integrity").into());
                }
                parts_downloaded += 1;
            }
            if !parts_touched.contains(&part.ordinal) {
                parts_touched.push(part.ordinal);
            }
            use std::io::{Read, Seek, SeekFrom};
            let within = position - part.offset;
            let take = ((part.offset + part.size) - position).min(end - position);
            let mut input = File::open(&path)?;
            input.seek(SeekFrom::Start(within))?;
            let mut buffer = vec![0_u8; take as usize];
            input.read_exact(&mut buffer)?;
            bytes.extend_from_slice(&buffer);
            position += take;
        }
        let whole_file = request.offset == 0 && u64::from(request.length) == manifest.file_size;
        let whole_file_verified = if whole_file {
            let actual = Sha256::digest(&bytes)
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<String>();
            if actual != manifest.file_sha256 {
                return Err(message("error.integrity").into());
            }
            true
        } else {
            false
        };
        let report = json!({
            "status": "range",
            "multipart": true,
            "encrypted": false,
            "offset": request.offset,
            "length": request.length,
            "bytes_read": bytes.len(),
            "file_size": manifest.file_size,
            "manifest_message_id": request.message_id.to_string(),
            "manifest_downloaded": manifest_downloaded,
            "parts_touched": parts_touched,
            "parts_downloaded": parts_downloaded,
            "parts_reused": parts_reused,
            "whole_file_downloaded": whole_file,
            "whole_file_verified": whole_file_verified,
            "part_hashes_verified": true
        });
        return Ok(RemoteRange { bytes, report });
    }
    if request.encrypted {
        let key = request.key.ok_or_else(|| message("error.vault_material"))?;
        let mut reader = SingleRangeReader::open(
            client,
            request.chat,
            request.message_id,
            request.sha256,
            locale,
        )?;
        let header = reader.read_at(0, 43)?;
        let plaintext_size = tele_drive_core::crypto::encrypted_file_size(&header)?;
        if end > plaintext_size {
            return Err(message("error.transfer_input").into());
        }
        let bytes = tele_drive_core::crypto::decrypt_range_with(
            key,
            request.offset,
            u64::from(request.length),
            |offset, length| {
                reader.read_at(offset, length).map_err(|_| {
                    tele_drive_core::Error::Integrity("encrypted remote range read failed".into())
                })
            },
        )?;
        let whole_file = request.offset == 0 && bytes.len() as u64 == plaintext_size;
        let whole_file_verified = if whole_file {
            let actual = Sha256::digest(&bytes)
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<String>();
            if !actual.eq_ignore_ascii_case(request.content_sha256) {
                return Err(message("error.integrity").into());
            }
            true
        } else {
            false
        };
        let report = json!({
            "status": "range",
            "multipart": false,
            "encrypted": true,
            "offset": request.offset,
            "length": request.length,
            "bytes_read": bytes.len(),
            "file_size": plaintext_size,
            "ciphertext_size": reader.remote_size,
            "message_id": request.message_id.to_string(),
            "whole_file_downloaded": reader.completed_observed,
            "whole_file_verified": whole_file_verified,
            "part_hashes_verified": false,
            "tdlib_verified_transport": true
        });
        return Ok(RemoteRange { bytes, report });
    }
    let (bytes, report) = download_single_range(
        client,
        request.chat,
        request.message_id,
        request.sha256,
        request.offset,
        request.length,
        locale,
    )?;
    Ok(RemoteRange { bytes, report })
}

fn download_single_range(
    client: &mut impl Transport,
    chat: i64,
    message_id: i64,
    expected: &str,
    offset: u64,
    length: u32,
    locale: Locale,
) -> Result<(Vec<u8>, Value), Box<dyn Error>> {
    client.send(&json!({"@type":"getMessage","chat_id":chat,"message_id":message_id,"@extra":"transfer_range_message"}))?;
    let found = wait_for(client, "transfer_range_message", locale)?;
    if found["@type"] != "message"
        || found["chat_id"].as_i64() != Some(chat)
        || found["id"].as_i64() != Some(message_id)
        || found["content"]["@type"] != "messageDocument"
    {
        return Err(message("error.transfer_response").into());
    }
    let document = &found["content"]["document"]["document"];
    let file_id = document["id"]
        .as_i64()
        .filter(|id| *id > 0)
        .ok_or_else(|| message("error.transfer_response"))?;
    let remote_size = document["size"]
        .as_u64()
        .ok_or_else(|| message("error.transfer_response"))?;
    if offset
        .checked_add(u64::from(length))
        .is_none_or(|end| end > remote_size)
    {
        return Err(message("error.transfer_input").into());
    }
    client.send(
        &json!({"@type":"downloadFile","file_id":file_id,"priority":32,
        "offset":offset,"limit":length,"synchronous":true,"@extra":"transfer_range_download"}),
    )?;
    let downloaded = wait_for(client, "transfer_range_download", locale)?;
    if downloaded["@type"] != "file"
        || downloaded["id"].as_i64() != Some(file_id)
        || downloaded["size"].as_u64() != Some(remote_size)
    {
        return Err(message("error.transfer_response").into());
    }
    let local = &downloaded["local"];
    let completed = local["is_downloading_completed"] == true;
    let covered = completed
        || (local["download_offset"]
            .as_u64()
            .is_some_and(|start| start <= offset)
            && local["downloaded_prefix_size"]
                .as_u64()
                .is_some_and(|prefix| {
                    local["download_offset"]
                        .as_u64()
                        .and_then(|start| start.checked_add(prefix))
                        .is_some_and(|end| end >= offset + u64::from(length))
                }));
    if !covered {
        return Err(message("error.transfer_response").into());
    }
    let path = local["path"]
        .as_str()
        .ok_or_else(|| message("error.transfer_response"))?;
    use std::io::{Read, Seek, SeekFrom};
    let mut input = File::open(path)?;
    if completed {
        let (size, actual) = digest(&mut File::open(path)?)?;
        if size != remote_size || !actual.eq_ignore_ascii_case(expected) {
            return Err(message("error.integrity").into());
        }
    }
    input.seek(SeekFrom::Start(offset))?;
    let mut bytes = vec![0_u8; length as usize];
    input.read_exact(&mut bytes)?;
    let report = json!({
        "status": "range",
        "multipart": false,
        "encrypted": false,
        "offset": offset,
        "length": length,
        "bytes_read": bytes.len(),
        "file_size": remote_size,
        "message_id": message_id.to_string(),
        "whole_file_downloaded": completed,
        "whole_file_verified": completed,
        "part_hashes_verified": false,
        "tdlib_verified_transport": true
    });
    Ok((bytes, report))
}

fn publish_verified(
    mut output: tempfile::NamedTempFile,
    source: &Path,
    destination: &Path,
    expected: &str,
    expected_size: Option<u64>,
) -> Result<(u64, String), Box<dyn Error>> {
    let size = std::io::copy(&mut File::open(source)?, output.as_file_mut())?;
    let (_, actual) = digest(&mut output.reopen()?)?;
    if !actual.eq_ignore_ascii_case(expected) || expected_size != Some(size) {
        return Err(message("error.integrity").into());
    }
    output.as_file().sync_all()?;
    output.persist_noclobber(destination)?;
    Ok((size, actual))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn metadata_replace_exit_worker() -> Result<(), Box<dyn Error>> {
        let Some(path) = std::env::var_os("TELE_DRIVE_METADATA_CRASH_PATH") else {
            return Ok(());
        };
        replace_receipt(Path::new(&path), &json!({"generation":2,"entries":["new"]}))?;
        Err("metadata checkpoint was not reached".into())
    }

    #[test]
    fn abrupt_exit_before_metadata_replace_preserves_previous_index() -> Result<(), Box<dyn Error>>
    {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("index.json");
        let original = json!({"generation":1,"entries":["original"]});
        replace_receipt(&path, &original)?;
        let status = std::process::Command::new(std::env::current_exe()?)
            .args([
                "--exact",
                "telegram::transfer::tests::metadata_replace_exit_worker",
            ])
            .env("TELE_DRIVE_METADATA_CRASH_PATH", &path)
            .env("TELE_DRIVE_METADATA_CRASH", "before_replace")
            .stdout(std::process::Stdio::null())
            .status()?;
        assert_eq!(status.code(), Some(93));
        assert_eq!(
            serde_json::from_slice::<Value>(&fs::read(&path)?)?,
            original
        );
        replace_receipt(&path, &json!({"generation":2}))?;
        assert_eq!(
            serde_json::from_slice::<Value>(&fs::read(&path)?)?["generation"],
            2
        );
        Ok(())
    }

    struct Script {
        events: std::collections::VecDeque<Value>,
        requests: Vec<Value>,
    }

    fn bytes_sha256(bytes: &[u8]) -> String {
        Sha256::digest(bytes)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }

    #[test]
    fn large_content_parts_are_reusable_while_oversized_manifests_are_rejected()
    -> Result<(), Box<dyn Error>> {
        let directory = tempfile::tempdir()?;
        let part = directory.path().join("large-part.bin");
        let mut file = File::create(&part)?;
        let block = vec![0x5a; 1024 * 1024];
        for _ in 0..33 {
            file.write_all(&block)?;
        }
        file.sync_all()?;
        drop(file);
        let (size, sha) = digest(&mut File::open(&part)?)?;
        assert!(verified_cached_part(&part, size, &sha)?);
        assert!(part.exists());
        assert!(!verified_cached_file(&part, None, &sha)?);
        assert!(!part.exists());
        Ok(())
    }

    fn downloaded_document(id: i64, path: &Path) -> Result<[Value; 2], Box<dyn Error>> {
        let size = fs::metadata(path)?.len();
        Ok([
            json!({"@type":"message","@extra":"transfer_message","chat_id":-100,"id":id,
                "content":{"@type":"messageDocument","document":{"document":{"id":id,"size":size,
                    "local":{"is_downloading_completed":true}}}}}),
            json!({"@type":"file","@extra":"transfer_download","id":id,"size":size,
                "local":{"is_downloading_completed":true,"path":path}}),
        ])
    }

    #[test]
    fn discovers_snapshot_through_short_overlapping_pages_and_rejects_corruption()
    -> Result<(), Box<dyn Error>> {
        let directory = tempfile::tempdir()?;
        let source = directory.path().join("snapshot.json");
        let bytes = serde_json::to_vec(
            &json!({"format":"tele-drive-catalogue","version":1,"entries":[],"directories":["/Empty"]}),
        )?;
        fs::write(&source, &bytes)?;
        let sha = bytes_sha256(&bytes);
        let receipt = json!({"operation_id":"a".repeat(64),"sha256":sha,"size":bytes.len(),"content_kind":"tele-drive-catalogue-v1"});
        let candidate = json!({"id":10,"chat_id":-100,"sender_id":{"@type":"messageSenderUser","user_id":42},
            "content":{"@type":"messageDocument","caption":{"text":recovery::caption(&receipt)?},"document":{"document":{"size":bytes.len()}}}});
        let unrelated = json!({"id":11,"chat_id":-100});
        for corrupt in [false, true] {
            let output = directory
                .path()
                .join(if corrupt { "bad.json" } else { "restored.json" });
            let mut events = vec![
                json!({"@type":"foundChatMessages","@extra":"snapshot_search","messages":[]}),
                json!({"@type":"messages","@extra":"snapshot_history","messages":[unrelated]}),
                json!({"@type":"messages","@extra":"snapshot_history","messages":[unrelated,candidate]}),
            ];
            events.extend(downloaded_document(10, &source)?);
            if corrupt {
                fs::write(&source, b"corrupt")?;
            }
            let mut client = Script {
                events: events.into(),
                requests: vec![],
            };
            let result = discover_catalogue_with(&mut client, -100, 42, &output, 3, Locale::En);
            if corrupt {
                assert!(result.is_err());
                assert!(!output.exists());
            } else {
                assert_eq!(result?["message_id"], "10");
                assert_eq!(fs::read(output)?, bytes);
                assert_eq!(client.requests[0]["@type"], "searchChatMessages");
                assert_eq!(client.requests[2]["from_message_id"], 11);
            }
            assert!(
                client
                    .requests
                    .iter()
                    .all(|request| request["@type"] != "sendMessage")
            );
        }
        let mut client = Script {events:vec![
            json!({"@type":"foundChatMessages","@extra":"snapshot_search","messages":[]}),
            json!({"@type":"messages","@extra":"snapshot_history","messages":[{"id":11,"chat_id":-100}]})
        ].into(),requests:vec![]};
        assert!(
            discover_catalogue_with(
                &mut client,
                -100,
                42,
                &directory.path().join("budget.json"),
                1,
                Locale::En
            )
            .is_err()
        );
        assert!(!directory.path().join("budget.json").exists());
        Ok(())
    }

    #[test]
    fn discovers_sync_snapshot_by_kind_marker_and_rejects_invalid_payload()
    -> Result<(), Box<dyn Error>> {
        let directory = tempfile::tempdir()?;
        let source = directory.path().join("sync-snapshot.json");
        let bytes = serde_json::to_vec(&json!({
            "format": "tele-drive-sync-snapshot",
            "version": 1,
            "created_at": 1,
            "profiles": [],
            "states": [],
            "tombstones": [],
            "cursors": [],
            "remote_versions": [],
            "directory_bindings": [],
            "operations": [],
            "events": []
        }))?;
        fs::write(&source, &bytes)?;
        let sha = bytes_sha256(&bytes);
        let receipt = json!({
            "operation_id": "a".repeat(64),
            "sha256": sha,
            "size": bytes.len(),
            "content_kind": "tele-drive-sync-snapshot-v1"
        });
        let caption = recovery::caption(&receipt)?;
        assert!(caption.contains("kind tele-drive-sync-snapshot-v1"));
        let candidate = json!({
            "id": 10,
            "chat_id": -100,
            "sender_id": {"@type": "messageSenderUser", "user_id": 42},
            "sending_state": null,
            "content": {
                "@type": "messageDocument",
                "caption": {"text": caption},
                "document": {"document": {"size": bytes.len()}}
            }
        });
        let unrelated = json!({"id": 11, "chat_id": -100});
        let output = directory.path().join("restored-sync.json");
        let mut events = vec![
            json!({"@type": "foundChatMessages", "@extra": "snapshot_search", "messages": [unrelated, candidate]}),
        ];
        events.extend(downloaded_document(10, &source)?);
        let mut client = Script {
            events: events.into(),
            requests: vec![],
        };
        let report = discover_sync_snapshot_with(&mut client, -100, 42, &output, 3, Locale::En)?;
        assert_eq!(report["status"], "snapshot_restored");
        assert_eq!(report["message_id"], "10");
        assert_eq!(fs::read(&output)?, bytes);
        assert!(
            client
                .requests
                .iter()
                .all(|request| request["@type"] != "sendMessage")
        );

        // A marked snapshot with an invalid payload is rejected and not published.
        let corrupt_source = directory.path().join("corrupt-sync.json");
        fs::write(&corrupt_source, b"not a sync snapshot")?;
        let corrupt_bytes = fs::read(&corrupt_source)?;
        let corrupt_receipt = json!({
            "operation_id": "b".repeat(64),
            "sha256": bytes_sha256(&corrupt_bytes),
            "size": corrupt_bytes.len(),
            "content_kind": "tele-drive-sync-snapshot-v1"
        });
        let corrupt_caption = recovery::caption(&corrupt_receipt)?;
        let corrupt_candidate = json!({
            "id": 12,
            "chat_id": -100,
            "sender_id": {"@type": "messageSenderUser", "user_id": 42},
            "sending_state": null,
            "content": {
                "@type": "messageDocument",
                "caption": {"text": corrupt_caption},
                "document": {"document": {"size": corrupt_bytes.len()}}
            }
        });
        let corrupt_output = directory.path().join("corrupt-output.json");
        let mut events = vec![
            json!({"@type": "foundChatMessages", "@extra": "snapshot_search", "messages": []}),
            json!({"@type": "messages", "@extra": "sync_snapshot_history", "messages": [corrupt_candidate]}),
        ];
        events.extend(downloaded_document(12, &corrupt_source)?);
        let mut client = Script {
            events: events.into(),
            requests: vec![],
        };
        assert!(
            discover_sync_snapshot_with(&mut client, -100, 42, &corrupt_output, 2, Locale::En)
                .is_err()
        );
        assert!(!corrupt_output.exists());
        Ok(())
    }

    #[test]
    fn multipart_download_checks_parts_and_whole_file_before_publishing()
    -> Result<(), Box<dyn Error>> {
        use tele_drive_core::remote::{LocalChunkRef, build_manifest};
        let directory = tempfile::tempdir()?;
        let first = directory.path().join("first.bin");
        let second = directory.path().join("second.bin");
        fs::write(&first, b"abc")?;
        fs::write(&second, b"def")?;
        let chunks = vec![
            LocalChunkRef {
                ordinal: 0,
                offset: 0,
                size: 3,
                sha256: bytes_sha256(b"abc"),
            },
            LocalChunkRef {
                ordinal: 1,
                offset: 3,
                size: 3,
                sha256: bytes_sha256(b"def"),
            },
        ];
        let mut manifest =
            build_manifest("a".repeat(64), 6, bytes_sha256(b"abcdef"), 3, 3, &chunks)?;
        for ordinal in 0..2 {
            manifest.transition_part(ordinal, RemotePartState::Sending)?;
            manifest.confirm_part(
                ordinal,
                (ordinal + 1).to_string(),
                &chunks[ordinal as usize].sha256,
            )?;
        }
        for case in [
            "valid",
            "resume_cached_part",
            "repair_cached_part",
            "resume_after_failure",
            "oversized_manifest",
            "wrong_whole_hash",
            "package_hash_mismatch",
            "corrupt_part",
            "missing_part",
            "existing_target",
        ] {
            let mut candidate = manifest.clone();
            if case == "wrong_whole_hash" {
                candidate.file_sha256 = "0".repeat(64);
            }
            let envelope = json!({"format":"tele-drive-multipart","version":1,"chat_id":"-100","manifest":candidate});
            let manifest_path = directory.path().join("native-manifest.json");
            let bytes = serde_json::to_vec(&envelope)?;
            fs::write(&manifest_path, &bytes)?;
            fs::write(
                &second,
                if case == "corrupt_part" {
                    b"xyz"
                } else {
                    b"def"
                },
            )?;
            let target = directory.path().join(case);
            if case == "existing_target" {
                fs::write(&target, b"keep")?;
            }
            let mut events = Vec::from(downloaded_document(100, &manifest_path)?);
            if case == "oversized_manifest" {
                events[0]["content"]["document"]["document"]["size"] =
                    (32_u64 * 1024 * 1024 + 1).into();
                events.truncate(1);
            }
            let workspace = directory.path().join(format!("cache-{case}"));
            fs::create_dir_all(&workspace)?;
            let resume_first = case == "resume_cached_part";
            let corrupt_cached_first = case == "repair_cached_part";
            let interrupted_resume = case == "resume_after_failure";
            if resume_first || corrupt_cached_first {
                fs::write(
                    workspace.join("part-000000.bin"),
                    if corrupt_cached_first { b"bad" } else { b"abc" },
                )?;
            }
            if !resume_first {
                events.extend(downloaded_document(1, &first)?);
            }
            if matches!(case, "missing_part" | "resume_after_failure") {
                events.push(json!({"@type":"error","@extra":"transfer_message","code":404,"message":"private"}));
            } else {
                events.extend(downloaded_document(2, &second)?);
            }
            let mut client = Script {
                events: events.into(),
                requests: Vec::new(),
            };
            let package_hash = "f".repeat(64);
            let result = multipart_download_checked(
                &mut client,
                -100,
                100,
                (
                    &bytes_sha256(&bytes),
                    (case == "package_hash_mismatch").then_some(package_hash.as_str()),
                ),
                &target,
                &workspace,
                Locale::En,
            );
            if case == "package_hash_mismatch" {
                assert!(result.is_err());
                assert_eq!(client.requests.len(), 2);
                assert!(!target.exists());
                assert!(!workspace.join("part-000000.bin").exists());
            } else if case == "oversized_manifest" {
                assert!(result.is_err());
                assert_eq!(client.requests.len(), 1);
                assert_eq!(client.requests[0]["@type"], "getMessage");
                assert!(!target.exists());
            } else if case == "valid" {
                let report = result?;
                assert_eq!(report["status"], "verified");
                assert_eq!(report["resumed_parts"], 0);
                assert_eq!(fs::read(target)?, b"abcdef");
            } else if case == "resume_cached_part" {
                let report = result?;
                assert_eq!(report["status"], "verified");
                assert_eq!(report["resumed_parts"], 1);
                assert_eq!(fs::read(target)?, b"abcdef");
            } else if case == "repair_cached_part" {
                let report = result?;
                assert_eq!(report["status"], "verified");
                assert_eq!(report["resumed_parts"], 0);
                assert_eq!(fs::read(target)?, b"abcdef");
            } else if interrupted_resume {
                assert!(result.is_err());
                assert!(!target.exists());
                assert!(workspace.join("manifest.json").exists());
                assert_eq!(fs::read(workspace.join("part-000000.bin"))?, b"abc");
                assert!(!workspace.join("part-000001.bin").exists());
                let mut retry = Script {
                    events: downloaded_document(2, &second)?.into(),
                    requests: Vec::new(),
                };
                let report = multipart_download_with(
                    &mut retry,
                    -100,
                    100,
                    &bytes_sha256(&bytes),
                    &target,
                    &workspace,
                    Locale::En,
                )?;
                assert_eq!(report["status"], "verified");
                assert_eq!(report["resumed_parts"], 1);
                assert_eq!(fs::read(target)?, b"abcdef");
                assert!(!workspace.join("manifest.json").exists());
            } else {
                assert!(result.is_err(), "{case}");
                if case == "existing_target" {
                    assert_eq!(fs::read(target)?, b"keep");
                } else {
                    assert!(!target.exists(), "{case}");
                }
            }
        }
        Ok(())
    }

    #[derive(Default)]
    struct RemoteMessages {
        events: std::collections::VecDeque<Value>,
        messages: Vec<Value>,
        fail_send_number: Option<usize>,
        fail_receive: bool,
    }

    impl Transport for RemoteMessages {
        fn send(&mut self, request: &Value) -> Result<(), Box<dyn Error>> {
            let response = match request["@type"].as_str() {
                Some("sendMessage") => {
                    let path = request["input_message_content"]["document"]["path"]
                        .as_str()
                        .ok_or("missing path")?;
                    let message = json!({"@type":"message","id":((self.messages.len()+1) as i64)*1048576,
                        "topic_id":request["topic_id"],
                        "chat_id":-100,"is_outgoing":true,"sender_id":{"@type":"messageSenderUser","user_id":42},
                        "content":{"@type":"messageDocument","caption":request["input_message_content"]["caption"],
                            "document":{"document":{"size":fs::metadata(path)?.len()}}}});
                    self.messages.push(message.clone());
                    self.fail_receive = self.fail_send_number == Some(self.messages.len());
                    message
                }
                Some("getChat") => {
                    json!({"@type":"chat","id":-100,"message_auto_delete_time":0,"type":{"@type":"chatTypeSupergroup","is_channel":false}})
                }
                Some("getForumTopic") => {
                    json!({"@type":"forumTopic","info":{"chat_id":-100,"forum_topic_id":7,"name":"Documents","is_closed":false,"is_hidden":false}})
                }
                Some("getChatHistory" | "getForumTopicHistory") => {
                    let from = request["from_message_id"]
                        .as_i64()
                        .ok_or("missing cursor")?;
                    let messages: Vec<_> = self
                        .messages
                        .iter()
                        .rev()
                        .filter(|message| {
                            from == 0 || message["id"].as_i64().is_some_and(|id| id < from)
                        })
                        .cloned()
                        .collect();
                    json!({"@type":"messages","messages":messages})
                }
                Some("getMessage") => self
                    .messages
                    .iter()
                    .find(|message| message["id"] == request["message_id"])
                    .cloned()
                    .unwrap_or_else(|| json!({"@type":"error","code":404})),
                _ => return Err("unexpected request".into()),
            };
            let mut response = response;
            response["@extra"] = request["@extra"].clone();
            self.events.push_back(response);
            Ok(())
        }

        fn receive(&mut self, _: f64) -> Result<Option<Value>, Box<dyn Error>> {
            if self.fail_receive {
                self.fail_receive = false;
                return Err("simulated process loss after remote send".into());
            }
            self.events
                .pop_front()
                .map(Some)
                .ok_or_else(|| "script exhausted".into())
        }
    }

    #[test]
    fn multipart_recovers_lost_part_confirmation_and_publishes_manifest_once()
    -> Result<(), Box<dyn Error>> {
        verify_multipart_recovery(None)?;
        verify_multipart_recovery(Some(
            json!({"account_id":"42","forum_topic_id":"7","topic_name":"Documents","directory_id":"c".repeat(64),"space_id":"d".repeat(64)}),
        ))
    }

    fn verify_multipart_recovery(target: Option<Value>) -> Result<(), Box<dyn Error>> {
        let directory = tempfile::tempdir()?;
        let root = directory.path().join("repository");
        let source = directory.path().join("source");
        fs::write(&source, b"abcdefghijklmnopq")?;
        let mut engine = Engine::open(&root)?;
        let operation = "a".repeat(64);
        let local_path = format!("/.multipart/{operation}");
        let task = engine.enqueue(&source, &local_path, 4)?;
        engine.run(task.id, None)?;
        let mut receipt = MultipartReceipt {
            version: 1,
            status: "parts_pending".into(),
            chat_id: "-100".into(),
            source_path: local_path.clone(),
            operation_id: operation.clone(),
            account_id: None,
            manifest_message_id: None,
            manifest_sha256: None,
            manifest: engine.remote_manifest(&local_path, operation, 8)?,
            directory_target: target.clone(),
        };
        let receipt_path = directory.path().join("multipart.json");
        replace_multipart_receipt(&receipt_path, &receipt)?;
        let staging = root.join("telegram/staging/multipart/test");
        fs::create_dir_all(&staging)?;
        let mut client = RemoteMessages {
            fail_send_number: Some(2),
            ..RemoteMessages::default()
        };
        assert!(
            multipart_with(
                &mut client,
                &json!({"user_id":42}),
                &engine,
                &receipt_path,
                &staging,
                &mut receipt,
                Locale::En
            )
            .is_err()
        );
        assert_eq!(client.messages.len(), 2);
        assert_eq!(receipt.manifest.parts[0].state, RemotePartState::Confirmed);
        assert_eq!(receipt.manifest.parts[1].state, RemotePartState::Sending);
        let child_path = multipart_part_receipt_path(&receipt_path, 1);
        let original_child = recovery::load(&child_path)?;
        let mut wrong_child = original_child.clone();
        wrong_child["operation_id"] = "f".repeat(64).into();
        replace_receipt(&child_path, &wrong_child)?;
        assert!(
            multipart_with(
                &mut client,
                &json!({"user_id":42}),
                &engine,
                &receipt_path,
                &staging,
                &mut receipt,
                Locale::En,
            )
            .is_err()
        );
        assert_eq!(client.messages.len(), 2);
        replace_receipt(&child_path, &original_child)?;
        // Restart from disk with an empty event queue. The remotely accepted
        // second part can only be recovered by its operation marker.
        client.events.clear();
        client.fail_send_number = Some(4);
        receipt = load_multipart_receipt(&receipt_path)?;
        assert!(
            multipart_with(
                &mut client,
                &json!({"user_id":42}),
                &engine,
                &receipt_path,
                &staging,
                &mut receipt,
                Locale::En,
            )
            .is_err()
        );
        assert_eq!(client.messages.len(), 4);
        assert!(receipt.manifest.is_fully_confirmed());
        assert_eq!(receipt.status, "publishing_manifest");
        client.events.clear();
        client.fail_send_number = None;
        receipt = load_multipart_receipt(&receipt_path)?;
        let report = multipart_with(
            &mut client,
            &json!({"user_id":42}),
            &engine,
            &receipt_path,
            &staging,
            &mut receipt,
            Locale::En,
        )?;
        assert_eq!(report["status"], "uploaded");
        assert_eq!(client.messages.len(), 4);
        assert!(receipt.manifest.is_fully_confirmed());
        assert!(receipt.manifest_message_id.is_some());
        assert!(receipt.manifest_sha256.is_some());
        assert!(!staging.join("manifest.json").exists());
        for part in &receipt.manifest.parts {
            assert!(
                !staging
                    .join(format!("part-{:06}.bin", part.ordinal))
                    .exists()
            );
        }
        multipart_with(
            &mut client,
            &json!({"user_id":42}),
            &engine,
            &receipt_path,
            &staging,
            &mut receipt,
            Locale::En,
        )?;
        assert_eq!(client.messages.len(), 4);
        // A different account cannot reuse even already-confirmed children.
        assert!(
            multipart_with(
                &mut client,
                &json!({"user_id":43}),
                &engine,
                &receipt_path,
                &staging,
                &mut receipt,
                Locale::En
            )
            .is_err()
        );
        Ok(())
    }

    #[test]
    fn encrypted_multipart_and_single_downloads_verify_ciphertext_then_plaintext()
    -> Result<(), Box<dyn Error>> {
        use tele_drive_core::crypto::encrypt_file;
        use tele_drive_core::remote::{LocalChunkRef, build_manifest};
        let directory = tempfile::tempdir()?;
        let root = directory.path().join("repository");
        fs::create_dir_all(root.join("telegram"))?;
        let plaintext = b"encrypted download content verified after authentication";
        let plaintext_path = directory.path().join("plaintext.bin");
        let ciphertext_path = directory.path().join("ciphertext.bin");
        fs::write(&plaintext_path, plaintext)?;
        let key = [7_u8; 32];
        encrypt_file(&key, &plaintext_path, &ciphertext_path, 16)?;
        let ciphertext = fs::read(&ciphertext_path)?;
        let cipher_sha = bytes_sha256(&ciphertext);
        let plain_sha = bytes_sha256(plaintext);

        // Single-file encrypted download verifies ciphertext and plaintext.
        let target = directory.path().join("single-output.bin");
        let mut client = Script {
            events: downloaded_document(10, &ciphertext_path)?.into(),
            requests: Vec::new(),
        };
        let report = download_encrypted_with(
            &mut client,
            &root,
            -100,
            10,
            &cipher_sha,
            &plain_sha,
            &key,
            &target,
            Locale::En,
        )?;
        assert_eq!(report["encrypted"], true);
        assert_eq!(report["size"], plaintext.len());
        assert_eq!(fs::read(&target)?, plaintext);

        // Multipart encrypted download verifies manifest, parts, ciphertext and
        // plaintext before publishing the destination.
        let chunk = LocalChunkRef {
            ordinal: 0,
            offset: 0,
            size: ciphertext.len() as u64,
            sha256: cipher_sha.clone(),
        };
        let mut manifest = build_manifest(
            "a".repeat(64),
            ciphertext.len() as u64,
            cipher_sha.clone(),
            u32::try_from(ciphertext.len())?,
            ciphertext.len() as u64,
            &[chunk],
        )?;
        manifest.transition_part(0, RemotePartState::Sending)?;
        manifest.confirm_part(0, "1", &cipher_sha)?;
        let manifest_path = directory.path().join("encrypted-manifest.json");
        let manifest_bytes = serde_json::to_vec(&json!({
            "format": "tele-drive-multipart",
            "version": 1,
            "chat_id": "-100",
            "manifest": manifest
        }))?;
        fs::write(&manifest_path, &manifest_bytes)?;
        let manifest_sha = bytes_sha256(&manifest_bytes);
        let multipart_target = directory.path().join("multipart-output.bin");
        let mut events = Vec::from(downloaded_document(100, &manifest_path)?);
        events.extend(downloaded_document(1, &ciphertext_path)?);
        let mut client = Script {
            events: events.into(),
            requests: Vec::new(),
        };
        let report = multipart_download_encrypted_with(
            &mut client,
            &root,
            -100,
            100,
            &manifest_sha,
            &plain_sha,
            &key,
            &multipart_target,
            Locale::En,
        )?;
        assert_eq!(report["encrypted"], true);
        assert_eq!(report["size"], plaintext.len());
        assert_eq!(fs::read(&multipart_target)?, plaintext);

        // Wrong plaintext digest or wrong key never publishes the target.
        let bad_target = directory.path().join("bad-output.bin");
        let mut client = Script {
            events: downloaded_document(10, &ciphertext_path)?.into(),
            requests: Vec::new(),
        };
        assert!(
            download_encrypted_with(
                &mut client,
                &root,
                -100,
                10,
                &cipher_sha,
                &"0".repeat(64),
                &key,
                &bad_target,
                Locale::En,
            )
            .is_err()
        );
        assert!(!bad_target.exists());
        let wrong_key_target = directory.path().join("wrong-key-output.bin");
        let mut client = Script {
            events: downloaded_document(10, &ciphertext_path)?.into(),
            requests: Vec::new(),
        };
        assert!(
            download_encrypted_with(
                &mut client,
                &root,
                -100,
                10,
                &cipher_sha,
                &plain_sha,
                &[8_u8; 32],
                &wrong_key_target,
                Locale::En,
            )
            .is_err()
        );
        assert!(!wrong_key_target.exists());
        Ok(())
    }

    #[test]
    fn document_lookup_and_download_validate_identity_and_publish_verified_bytes()
    -> Result<(), Box<dyn Error>> {
        let directory = tempfile::tempdir()?;
        let native = directory.path().join("native");
        let target = directory.path().join("output");
        fs::write(&native, b"abc")?;
        let original = json!({"@type":"message","@extra":"transfer_message","chat_id":-100,"id":10,"content":{"@type":"messageDocument","document":{"document":{"id":5,"size":3,"local":{"is_downloading_completed":true}}}}});
        let downloaded = json!({"@type":"file","@extra":"transfer_download","id":5,"size":3,"local":{"is_downloading_completed":true,"path":native}});
        let expected = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        let mut client = Script {
            events: [original.clone(), downloaded].into(),
            requests: Vec::new(),
        };
        let report = download_with(&mut client, -100, 10, expected, &target, Locale::En)?;
        assert_eq!(report["status"], "verified");
        assert_eq!(report["cache_present_before_request"], true);
        assert_eq!(report["cold_download_verified"], false);
        assert_eq!(fs::read(&target)?, b"abc");
        let mut wrong = original;
        wrong["chat_id"] = (-200).into();
        let wrong_target = directory.path().join("wrong");
        let mut client = Script {
            events: [wrong].into(),
            requests: Vec::new(),
        };
        assert!(
            download_with(&mut client, -100, 10, expected, &wrong_target, Locale::En,).is_err()
        );
        assert!(!wrong_target.exists());
        Ok(())
    }
    impl Transport for Script {
        fn send(&mut self, request: &Value) -> Result<(), Box<dyn Error>> {
            self.requests.push(request.clone());
            Ok(())
        }
        fn receive(&mut self, _: f64) -> Result<Option<Value>, Box<dyn Error>> {
            self.events
                .pop_front()
                .map(Some)
                .ok_or_else(|| "script exhausted".into())
        }
    }

    #[test]
    fn pending_send_requires_matching_success_and_redacts_failure() -> Result<(), Box<dyn Error>> {
        let initial = json!({"@type":"message","@extra":"transfer_send","chat_id":-100,"id":-1,"sending_state":{"@type":"messageSendingStatePending"}});
        let mut client = Script { events: [initial.clone(), json!({"@type":"updateMessageSendSucceeded","old_message_id":-1,"message":{"chat_id":-200,"id":9}}), json!({"@type":"updateMessageSendSucceeded","old_message_id":-1,"message":{"chat_id":-100,"id":10}})].into(), requests: Vec::new() };
        let mut pending = None;
        assert_eq!(
            wait_sent(&mut client, -100, Locale::En, |id| {
                pending = Some(id);
                Ok(())
            })?["id"],
            10
        );
        assert_eq!(pending, Some(-1));
        let mut client = Script { events: [initial,json!({"@type":"updateMessageSendFailed","old_message_id":-1,"message":{"chat_id":-100},"error":{"code":429,"message":"private"}})].into(), requests: Vec::new() };
        let error = wait_sent(&mut client, -100, Locale::En, |_| Ok(()))
            .err()
            .ok_or("expected failure")?;
        assert!(error.to_string().contains("429"));
        assert!(!error.to_string().contains("private"));
        let mut client = Script { events: [json!({"@type":"message","@extra":"transfer_send","chat_id":-100,"id":-1,
            "sending_state":{"@type":"messageSendingStateFailed","error":{"code":429,"message":"private"}}})].into(), requests: Vec::new() };
        let error = wait_sent(&mut client, -100, Locale::En, |_| Ok(()))
            .err()
            .ok_or("expected immediate failure")?;
        assert_eq!(
            Locale::En.error_json(error.as_ref())["code"],
            "error.telegram_request"
        );
        assert!(!error.to_string().contains("private"));
        Ok(())
    }

    #[test]
    fn streams_known_digest_and_updates_receipt_without_trailing_bytes()
    -> Result<(), Box<dyn Error>> {
        let mut file = tempfile::tempfile()?;
        file.write_all(b"abc")?;
        use std::io::{Seek, SeekFrom};
        file.seek(SeekFrom::Start(0))?;
        assert_eq!(
            digest(&mut file)?,
            (
                3,
                "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad".into()
            )
        );
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("receipt.json");
        replace_receipt(&path, &json!({"long":"previous data"}))?;
        replace_receipt(&path, &json!({"ok":true}))?;
        assert_eq!(
            serde_json::from_reader::<_, Value>(File::open(path)?)?,
            json!({"ok":true})
        );
        Ok(())
    }

    #[test]
    fn remote_range_reads_only_covering_multipart_parts_and_verifies_them()
    -> Result<(), Box<dyn Error>> {
        use tele_drive_core::remote::{LocalChunkRef, build_manifest};
        let directory = tempfile::tempdir()?;
        let root = directory.path().join("repository");
        let chunks = vec![
            LocalChunkRef {
                ordinal: 0,
                offset: 0,
                size: 3,
                sha256: bytes_sha256(b"abc"),
            },
            LocalChunkRef {
                ordinal: 1,
                offset: 3,
                size: 3,
                sha256: bytes_sha256(b"def"),
            },
        ];
        let mut manifest =
            build_manifest("a".repeat(64), 6, bytes_sha256(b"abcdef"), 3, 3, &chunks)?;
        for ordinal in 0..2 {
            manifest.transition_part(ordinal, RemotePartState::Sending)?;
            manifest.confirm_part(
                ordinal,
                (101 + ordinal).to_string(),
                &chunks[ordinal as usize].sha256,
            )?;
        }
        let envelope = json!({"format":"tele-drive-multipart","version":1,"chat_id":"-100","manifest":manifest});
        let bytes = serde_json::to_vec(&envelope)?;
        let manifest_sha = bytes_sha256(&bytes);
        let workspace_key = format!("-100:100:{}", manifest_sha.to_ascii_lowercase());
        let workspace_id = bytes_sha256(workspace_key.as_bytes());
        let workspace = root.join("telegram/downloads").join(workspace_id);
        fs::create_dir_all(&workspace)?;
        fs::write(workspace.join("manifest.json"), &bytes)?;
        let part_one = directory.path().join("part-one.bin");
        fs::write(&part_one, b"def")?;
        let mut client = Script {
            events: [
                json!({"@type":"message","@extra":"transfer_message","chat_id":-100,"id":102,
                    "content":{"@type":"messageDocument","document":{"document":{"id":102,"size":3,"local":{"is_downloading_completed":false}}}}}),
                json!({"@type":"file","@extra":"transfer_download","id":102,"size":3,
                    "local":{"is_downloading_completed":true,"path":part_one}}),
            ]
            .into(),
            requests: Vec::new(),
        };
        let whole_sha = bytes_sha256(b"abcdef");
        let first = remote_range_with(
            &mut client,
            &root,
            RemoteRangeRequest {
                chat: -100,
                message_id: 100,
                sha256: &manifest_sha,
                content_sha256: &whole_sha,
                multipart: true,
                encrypted: false,
                key: None,
                offset: 3,
                length: 3,
            },
            Locale::En,
        )?;
        assert_eq!(first.bytes, b"def");
        assert_eq!(first.report["parts_touched"], json!([1]));
        assert_eq!(first.report["parts_downloaded"], 1);
        assert_eq!(first.report["parts_reused"], 0);
        assert_eq!(first.report["whole_file_downloaded"], false);
        assert_eq!(first.report["whole_file_verified"], false);
        let message_ids: Vec<_> = client
            .requests
            .iter()
            .filter(|request| request["@type"] == "getMessage")
            .filter_map(|request| request["message_id"].as_i64())
            .collect();
        assert_eq!(message_ids, [102]);
        let part_zero = directory.path().join("part-zero.bin");
        fs::write(&part_zero, b"abc")?;
        let mut second_client = Script {
            events: [
                json!({"@type":"message","@extra":"transfer_message","chat_id":-100,"id":101,
                    "content":{"@type":"messageDocument","document":{"document":{"id":101,"size":3,"local":{"is_downloading_completed":false}}}}}),
                json!({"@type":"file","@extra":"transfer_download","id":101,"size":3,
                    "local":{"is_downloading_completed":true,"path":part_zero}}),
            ]
            .into(),
            requests: Vec::new(),
        };
        let second = remote_range_with(
            &mut second_client,
            &root,
            RemoteRangeRequest {
                chat: -100,
                message_id: 100,
                sha256: &manifest_sha,
                content_sha256: &whole_sha,
                multipart: true,
                encrypted: false,
                key: None,
                offset: 0,
                length: 6,
            },
            Locale::En,
        )?;
        assert_eq!(second.bytes, b"abcdef");
        assert_eq!(second.report["parts_touched"], json!([0, 1]));
        assert_eq!(second.report["parts_downloaded"], 1);
        assert_eq!(second.report["parts_reused"], 1);
        assert_eq!(second.report["whole_file_verified"], true);
        Ok(())
    }

    #[test]
    fn registered_desktop_vault_key_unlocks_encrypted_multipart_preparation_and_lock_rejects()
    -> Result<(), Box<dyn Error>> {
        let directory = tempfile::tempdir()?;
        let root = directory.path().join("repository");
        fs::create_dir_all(&root)?;
        let (key, _) = crate::encryption::create_and_enable(&root, "desktop vault passphrase")?;
        tele_drive_core::register_local_key(&root, key);
        let source = directory.path().join("encrypted-source.bin");
        let payload: Vec<u8> = (0..8_500_000_u32)
            .map(|value| (value % 251) as u8)
            .collect();
        fs::write(&source, &payload)?;
        let expected_sha = bytes_sha256(&payload);
        let library = directory.path().join("absent-tdjson.dll");
        let runtime = || crate::telegram::DesktopRuntime {
            credentials: crate::telegram::SessionCredentials {
                api_id: 1,
                api_hash: "0".repeat(32),
                passphrase: "session passphrase".into(),
            },
            prompt: Box::new(|_| Err("unexpected prompt".into())),
            show_qr: Box::new(|_| Err("unexpected qr".into())),
            observer: None,
            cancel: None,
        };
        let receipt = directory.path().join("upload-receipt.json");
        let result = crate::telegram::with_desktop_runtime(runtime(), || {
            multipart_upload_to(
                &library,
                &root,
                -100,
                &source,
                &receipt,
                1_048_576,
                None,
                Locale::En,
            )
        });
        let error = result.err().ok_or("expected tdlib library failure")?;
        assert!(
            !error.to_string().contains("unlocked vault"),
            "unexpected vault failure: {error}"
        );
        assert!(
            receipt.exists(),
            "encrypted local manifest preparation should finish before session open"
        );
        let receipt_value: Value = serde_json::from_slice(&fs::read(&receipt)?)?;
        assert_eq!(receipt_value["manifest"]["file_sha256"], expected_sha);
        assert_eq!(
            receipt_value["manifest"]["parts"].as_array().map(Vec::len),
            Some(3)
        );
        let blob_dir = root.join("blobs");
        let has_encrypted_blob = fs::read_dir(&blob_dir)?
            .filter_map(Result::ok)
            .any(|entry| {
                fs::read(entry.path())
                    .map(|bytes| bytes.starts_with(b"TDENC1"))
                    .unwrap_or(false)
            });
        assert!(has_encrypted_blob, "local chunks must be encrypted at rest");

        tele_drive_core::unregister_local_key(&root);
        let locked_receipt = directory.path().join("locked-receipt.json");
        let locked = crate::telegram::with_desktop_runtime(runtime(), || {
            multipart_upload_to(
                &library,
                &root,
                -100,
                &source,
                &locked_receipt,
                1_048_576,
                None,
                Locale::En,
            )
        });
        let locked_error = locked.err().ok_or("expected locked vault failure")?;
        assert!(
            locked_error.to_string().contains("unlocked vault"),
            "unexpected locked error: {locked_error}"
        );
        assert!(!locked_receipt.exists());
        Ok(())
    }

    #[test]
    fn cached_multipart_range_reuses_parts_and_requires_verified_tail() -> Result<(), Box<dyn Error>>
    {
        use tele_drive_core::remote::{LocalChunkRef, build_manifest};
        let directory = tempfile::tempdir()?;
        let root = directory.path().join("repository");
        let payload: Vec<u8> = (0..16_u32).map(|value| (value * 7 + 1) as u8).collect();
        let chunks: Vec<LocalChunkRef> = payload
            .chunks(8)
            .enumerate()
            .map(|(ordinal, bytes)| LocalChunkRef {
                ordinal: ordinal as u64,
                offset: (ordinal * 8) as u64,
                size: bytes.len() as u64,
                sha256: bytes_sha256(bytes),
            })
            .collect();
        let whole_sha = bytes_sha256(&payload);
        let mut manifest = build_manifest(
            "a".repeat(64),
            payload.len() as u64,
            whole_sha.clone(),
            8,
            8,
            &chunks,
        )?;
        for ordinal in 0..manifest.parts.len() {
            let ordinal = ordinal as u64;
            manifest.transition_part(ordinal, RemotePartState::Sending)?;
            let chunk = &chunks[ordinal as usize];
            manifest.confirm_part(ordinal, (200 + ordinal).to_string(), &chunk.sha256)?;
        }
        let envelope = json!({"format":"tele-drive-multipart","version":1,"chat_id":"-100","manifest":manifest});
        let bytes = serde_json::to_vec(&envelope)?;
        let manifest_sha = bytes_sha256(&bytes);
        let workspace_key = format!("-100:100:{}", manifest_sha.to_ascii_lowercase());
        let workspace_id = bytes_sha256(workspace_key.as_bytes());
        let workspace = root.join("telegram/downloads").join(workspace_id);
        fs::create_dir_all(&workspace)?;
        fs::write(workspace.join("manifest.json"), &bytes)?;
        let request = |offset: u64, length: u32| RemoteRangeRequest {
            chat: -100,
            message_id: 100,
            sha256: &manifest_sha,
            content_sha256: &whole_sha,
            multipart: true,
            encrypted: false,
            key: None,
            offset,
            length,
        };
        // Only part 0 is cached initially.
        fs::write(workspace.join("part-000000.bin"), &payload[0..8])?;
        let first =
            remote_range_cached(&root, &request(2, 4))?.ok_or("expected cached part 0 range")?;
        assert_eq!(first.bytes, payload[2..6]);
        assert_eq!(first.report["cache_only"], true);
        assert_eq!(first.report["parts_reused"], 1);
        assert_eq!(first.report["parts_downloaded"], 0);
        // The cold tail requires a network fallback.
        assert!(remote_range_cached(&root, &request(12, 4))?.is_none());
        fs::write(workspace.join("part-000001.bin"), &payload[8..16])?;
        let tail =
            remote_range_cached(&root, &request(12, 4))?.ok_or("expected cached tail range")?;
        assert_eq!(tail.bytes, payload[12..16]);
        assert_eq!(tail.report["parts_touched"], json!([1]));
        assert_eq!(tail.report["parts_reused"], 1);
        // A corrupt cached tail is rejected and removed so it can be re-fetched.
        let mut corrupt = payload[8..16].to_vec();
        corrupt[1] ^= 0xff;
        fs::write(workspace.join("part-000001.bin"), &corrupt)?;
        assert!(remote_range_cached(&root, &request(12, 4))?.is_none());
        assert!(!workspace.join("part-000001.bin").exists());
        // Whole-file cached read verifies the complete digest and reports it.
        fs::write(workspace.join("part-000001.bin"), &payload[8..16])?;
        let whole =
            remote_range_cached(&root, &request(0, 16))?.ok_or("expected whole cached file")?;
        assert_eq!(whole.bytes, payload);
        assert_eq!(whole.report["whole_file_downloaded"], true);
        assert_eq!(whole.report["whole_file_verified"], true);
        Ok(())
    }

    #[test]
    fn single_file_range_uses_bounded_tdlib_download_offsets() -> Result<(), Box<dyn Error>> {
        let directory = tempfile::tempdir()?;
        let native = directory.path().join("native-range");
        fs::write(&native, b"0123456789")?;
        let expected = bytes_sha256(b"0123456789");
        let mut client = Script {
            events: [
                json!({"@type":"message","@extra":"transfer_range_message","chat_id":-100,"id":10,
                    "content":{"@type":"messageDocument","document":{"document":{"id":5,"size":10,"local":{"is_downloading_completed":false}}}}}),
                json!({"@type":"file","@extra":"transfer_range_download","id":5,"size":10,
                    "local":{"is_downloading_completed":false,"download_offset":3,"downloaded_prefix_size":4,"path":native}}),
            ]
            .into(),
            requests: Vec::new(),
        };
        let result = remote_range_with(
            &mut client,
            directory.path(),
            RemoteRangeRequest {
                chat: -100,
                message_id: 10,
                sha256: &expected,
                content_sha256: &expected,
                multipart: false,
                encrypted: false,
                key: None,
                offset: 3,
                length: 4,
            },
            Locale::En,
        )?;
        assert_eq!(result.bytes, b"3456");
        assert_eq!(result.report["whole_file_downloaded"], false);
        assert_eq!(client.requests[1]["@type"], "downloadFile");
        assert_eq!(client.requests[1]["offset"], 3);
        assert_eq!(client.requests[1]["limit"], 4);
        Ok(())
    }

    #[test]
    fn remote_range_decrypts_encrypted_multipart_and_single_files() -> Result<(), Box<dyn Error>> {
        use tele_drive_core::crypto::encrypt_file;
        use tele_drive_core::remote::{LocalChunkRef, build_manifest};
        let directory = tempfile::tempdir()?;
        let root = directory.path().join("repository");
        fs::create_dir_all(root.join("telegram"))?;
        let plaintext: Vec<u8> = (0..60_u8).collect();
        let plain_sha = bytes_sha256(&plaintext);
        let source = directory.path().join("plaintext.bin");
        let encrypted = directory.path().join("encrypted.bin");
        fs::write(&source, &plaintext)?;
        let key = [9_u8; 32];
        encrypt_file(&key, &source, &encrypted, 16)?;
        let ciphertext = fs::read(&encrypted)?;
        let cipher_sha = bytes_sha256(&ciphertext);
        assert_eq!(ciphertext.len(), 43 + 60 + 4 * 16);

        let part_files = [(0_usize..60, 201_i64), (60..120, 202), (120..167, 203)];
        let chunks = part_files
            .iter()
            .enumerate()
            .map(|(ordinal, (range, _))| LocalChunkRef {
                ordinal: ordinal as u64,
                offset: range.start as u64,
                size: (range.end - range.start) as u64,
                sha256: bytes_sha256(&ciphertext[range.clone()]),
            })
            .collect::<Vec<_>>();
        let mut manifest = build_manifest(
            "a".repeat(64),
            ciphertext.len() as u64,
            cipher_sha.clone(),
            60,
            60,
            &chunks,
        )?;
        let mut part_paths = Vec::new();
        for (ordinal, (range, message_id)) in part_files.iter().enumerate() {
            manifest.transition_part(ordinal as u64, RemotePartState::Sending)?;
            manifest.confirm_part(
                ordinal as u64,
                message_id.to_string(),
                &chunks[ordinal].sha256,
            )?;
            let path = directory.path().join(format!("part-{ordinal}.bin"));
            fs::write(&path, &ciphertext[range.clone()])?;
            part_paths.push(path);
        }
        let envelope = json!({
            "format": "tele-drive-multipart",
            "version": 1,
            "chat_id": "-100",
            "manifest": manifest
        });
        let manifest_bytes = serde_json::to_vec(&envelope)?;
        let manifest_path = directory.path().join("encrypted-manifest.json");
        fs::write(&manifest_path, &manifest_bytes)?;
        let manifest_sha = bytes_sha256(&manifest_bytes);
        let mut events = Vec::from(downloaded_document(100, &manifest_path)?);
        events.extend(downloaded_document(201, &part_paths[0])?);
        events.extend(downloaded_document(203, &part_paths[2])?);
        let mut client = Script {
            events: events.into(),
            requests: Vec::new(),
        };
        let result = remote_range_with(
            &mut client,
            &root,
            RemoteRangeRequest {
                chat: -100,
                message_id: 100,
                sha256: &manifest_sha,
                content_sha256: &plain_sha,
                multipart: true,
                encrypted: true,
                key: Some(&key),
                offset: 48,
                length: 12,
            },
            Locale::En,
        )?;
        assert_eq!(result.bytes, plaintext[48..60]);
        assert_eq!(result.report["encrypted"], true);
        assert_eq!(result.report["file_size"], 60);
        assert_eq!(result.report["ciphertext_size"], 167);
        assert_eq!(result.report["parts_touched"], json!([0, 2]));
        assert_eq!(result.report["parts_downloaded"], 2);
        let requested: Vec<_> = client
            .requests
            .iter()
            .filter(|request| request["@type"] == "getMessage")
            .filter_map(|request| request["message_id"].as_i64())
            .collect();
        assert_eq!(requested, [100, 201, 203]);

        // Wrong key fails authentication and does not return plaintext.
        let mut events = Vec::from(downloaded_document(100, &manifest_path)?);
        events.extend(downloaded_document(201, &part_paths[0])?);
        events.extend(downloaded_document(203, &part_paths[2])?);
        let mut wrong_key_client = Script {
            events: events.into(),
            requests: Vec::new(),
        };
        assert!(
            remote_range_with(
                &mut wrong_key_client,
                &root,
                RemoteRangeRequest {
                    chat: -100,
                    message_id: 100,
                    sha256: &manifest_sha,
                    content_sha256: &plain_sha,
                    multipart: true,
                    encrypted: true,
                    key: Some(&[8_u8; 32]),
                    offset: 48,
                    length: 12,
                },
                Locale::En,
            )
            .is_err()
        );

        // Single-file encrypted range uses bounded ciphertext reads for the
        // header and covering chunk.
        let range_response = |offset: u64, length: u64| {
            json!({
                "@type": "file",
                "@extra": "transfer_range_download",
                "id": 500,
                "size": ciphertext.len(),
                "local": {
                    "is_downloading_completed": false,
                    "download_offset": offset,
                    "downloaded_prefix_size": length,
                    "path": encrypted
                }
            })
        };
        let single_events = vec![
            json!({
                "@type": "message",
                "@extra": "transfer_range_message",
                "chat_id": -100,
                "id": 10,
                "content": {
                    "@type": "messageDocument",
                    "document": {"document": {"id": 500, "size": ciphertext.len()}}
                }
            }),
            range_response(0, 43),
            range_response(0, 43),
            range_response(139, 28),
        ];
        let mut single_client = Script {
            events: single_events.into(),
            requests: Vec::new(),
        };
        let single = remote_range_with(
            &mut single_client,
            &root,
            RemoteRangeRequest {
                chat: -100,
                message_id: 10,
                sha256: &cipher_sha,
                content_sha256: &plain_sha,
                multipart: false,
                encrypted: true,
                key: Some(&key),
                offset: 48,
                length: 12,
            },
            Locale::En,
        )?;
        assert_eq!(single.bytes, plaintext[48..60]);
        assert_eq!(single.report["encrypted"], true);
        assert_eq!(single.report["file_size"], 60);
        assert_eq!(single.report["ciphertext_size"], 167);
        assert_eq!(single_client.requests[0]["@type"], "getMessage");
        assert_eq!(single_client.requests[1]["offset"], 0);
        assert_eq!(single_client.requests[1]["limit"], 43);
        assert_eq!(single_client.requests[3]["offset"], 139);
        assert_eq!(single_client.requests[3]["limit"], 28);
        Ok(())
    }

    #[test]
    fn verified_download_never_publishes_corrupt_data_or_overwrites_a_target()
    -> Result<(), Box<dyn Error>> {
        let directory = tempfile::tempdir()?;
        let source = directory.path().join("native-download");
        let target = directory.path().join("export");
        fs::write(&source, b"abc")?;
        let expected = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        let temporary = || tempfile::NamedTempFile::new_in(directory.path());
        assert!(
            publish_verified(temporary()?, &source, &target, &"0".repeat(64), Some(3)).is_err()
        );
        assert!(!target.exists());
        assert!(publish_verified(temporary()?, &source, &target, expected, Some(4)).is_err());
        assert!(!target.exists());
        publish_verified(temporary()?, &source, &target, expected, Some(3))?;
        assert_eq!(fs::read(&target)?, b"abc");
        fs::write(&target, b"keep")?;
        assert!(publish_verified(temporary()?, &source, &target, expected, Some(3)).is_err());
        assert_eq!(fs::read(&target)?, b"keep");
        let initial = json!({"@type":"message","@extra":"transfer_send","chat_id":-100,"id":-1,"sending_state":{"@type":"messageSendingStatePending"}});
        let completion = json!({"@type":"updateMessageSendSucceeded","old_message_id":-1,"message":{"chat_id":-100,"id":10}});
        let mut client = Script {
            events: [completion, initial].into(),
            requests: Vec::new(),
        };
        assert_eq!(
            wait_sent(&mut client, -100, Locale::En, |_| Ok(()))?["id"],
            10
        );
        Ok(())
    }

    #[test]
    fn delete_remote_message_collects_manifest_parts_and_rejects_invalid_manifests()
    -> Result<(), Box<dyn Error>> {
        let directory = tempfile::tempdir()?;
        let manifest_path = directory.path().join("manifest.json");
        let envelope = json!({"format":"tele-drive-multipart","version":1,"chat_id":"-100",
            "manifest":{"parts":[{"message_id":"11"},{"message_id":"12"}]}});
        let bytes = serde_json::to_vec(&envelope)?;
        fs::write(&manifest_path, &bytes)?;
        let mut client = Script {
            events: [
                json!({"@type":"message","@extra":"sync_manifest_message","chat_id":-100,"id":10,
                    "content":{"@type":"messageDocument","document":{"document":{"id":55,"size":bytes.len()}}}}),
                json!({"@type":"file","@extra":"sync_manifest_download","id":55,"size":bytes.len(),
                    "local":{"is_downloading_completed":true,"path":manifest_path}}),
                json!({"@type":"ok","@extra":"sync_delete"}),
            ]
            .into(),
            requests: Vec::new(),
        };
        let report = delete_remote_message_with(&mut client, -100, 10, true, Locale::En)?;
        assert_eq!(report["status"], "deleted");
        assert_eq!(report["message_ids"], json!(["10", "11", "12"]));
        let delete = client
            .requests
            .iter()
            .find(|request| request["@type"] == "deleteMessages")
            .ok_or("missing deleteMessages")?;
        assert_eq!(delete["message_ids"], json!([10, 11, 12]));
        assert_eq!(delete["revoke"], true);

        let mut client = Script {
            events: [json!({"@type":"ok","@extra":"sync_delete"})].into(),
            requests: Vec::new(),
        };
        let report = delete_remote_message_with(&mut client, -100, 10, false, Locale::En)?;
        assert_eq!(report["message_ids"], json!(["10"]));

        // A manifest with a missing part message id must not trigger deletion.
        let bad_path = directory.path().join("bad-manifest.json");
        let bad = serde_json::to_vec(
            &json!({"format":"tele-drive-multipart","version":1,"chat_id":"-100",
                "manifest":{"parts":[{"message_id":"11"},{}]}}),
        )?;
        fs::write(&bad_path, &bad)?;
        let mut client = Script {
            events: [
                json!({"@type":"message","@extra":"sync_manifest_message","chat_id":-100,"id":10,
                    "content":{"@type":"messageDocument","document":{"document":{"id":56,"size":bad.len()}}}}),
                json!({"@type":"file","@extra":"sync_manifest_download","id":56,"size":bad.len(),
                    "local":{"is_downloading_completed":true,"path":bad_path}}),
            ]
            .into(),
            requests: Vec::new(),
        };
        assert!(delete_remote_message_with(&mut client, -100, 10, true, Locale::En).is_err());
        assert!(
            client
                .requests
                .iter()
                .all(|request| request["@type"] != "deleteMessages")
        );
        Ok(())
    }
}
