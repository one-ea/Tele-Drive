//! Read/verify-first server-side message copy for account migration.
//!
//! The copy uses TDLib `forwardMessages` with `send_copy=true` so the target
//! account owns the copied content without a forward header. Source data is
//! never deleted or modified. Multipart files copy every part message, rewrite
//! the manifest to target chat/message identifiers, republish it, and verify
//! the published manifest digest. Per-part checkpoints make interrupted copies
//! resumable without duplicating already copied parts.

use std::{
    collections::BTreeMap,
    error::Error,
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tele_drive_core::remote::RemoteFileManifest;

use super::{Transport, forum::query, transfer::wait_for, with_session};
use crate::i18n::{Locale, message};

const MULTIPART_COPY_FORMAT: &str = "tele-drive-multipart-copy";
const MULTIPART_COPY_VERSION: u32 = 1;
const MANIFEST_LIMIT: u64 = 32 * 1024 * 1024;

/// Copy one source document message into a target chat or forum topic after
/// checking copy permissions. Only `getChat`, `getForumTopic`, `getMessage`,
/// `getMessageProperties` and `forwardMessages` are sent.
pub fn copy_message(
    library: &Path,
    root: &Path,
    source_chat: i64,
    source_message: i64,
    target_chat: i64,
    target_topic: Option<i32>,
    locale: Locale,
) -> Result<Value, Box<dyn Error>> {
    if source_chat == 0
        || source_message <= 0
        || target_chat == 0
        || target_topic.is_some_and(|topic| topic <= 0)
    {
        return Err(message("error.transfer_input").into());
    }
    with_session(library, root, false, locale, |client, account| {
        let account_id = account["user_id"]
            .as_i64()
            .filter(|id| *id > 0)
            .ok_or_else(|| message("error.account_response"))?;
        copy_message_with(
            client,
            account_id,
            source_chat,
            source_message,
            target_chat,
            target_topic,
            locale,
        )
    })
}

fn copy_message_with(
    client: &mut impl Transport,
    account_id: i64,
    source_chat: i64,
    source_message: i64,
    target_chat: i64,
    target_topic: Option<i32>,
    locale: Locale,
) -> Result<Value, Box<dyn Error>> {
    let source = query(
        client,
        json!({"@type":"getMessage","chat_id":source_chat,"message_id":source_message}),
        "migration_source_message",
        locale,
    )?;
    if source["@type"] != "message"
        || source["chat_id"] != source_chat
        || source["id"] != source_message
        || source["content"]["@type"] != "messageDocument"
        || !source["sending_state"].is_null()
    {
        return Err(message("error.transfer_response").into());
    }
    let source_document = &source["content"]["document"]["document"];
    let source_size = source_document["size"]
        .as_u64()
        .ok_or_else(|| message("error.transfer_response"))?;
    let source_file_id = source_document["id"]
        .as_i64()
        .filter(|id| *id > 0)
        .ok_or_else(|| message("error.transfer_response"))?;
    let properties = query(
        client,
        json!({"@type":"getMessageProperties","chat_id":source_chat,"message_id":source_message}),
        "migration_source_properties",
        locale,
    )?;
    if properties["@type"] != "messageProperties" || properties["can_be_copied"] != true {
        return Err(message("error.takeover_denied").into());
    }
    let target = query(
        client,
        json!({"@type":"getChat","chat_id":target_chat}),
        "migration_target_chat",
        locale,
    )?;
    if target["@type"] != "chat"
        || target["id"] != target_chat
        || target["type"]["@type"] != "chatTypeSupergroup"
        || target["type"]["is_channel"] != false
        || target["message_auto_delete_time"] != 0
    {
        return Err(message("error.topic_settings").into());
    }
    if let Some(topic) = target_topic {
        let found = query(
            client,
            json!({"@type":"getForumTopic","chat_id":target_chat,"forum_topic_id":topic}),
            "migration_target_topic",
            locale,
        )?;
        if found["@type"] != "forumTopic"
            || found["info"]["chat_id"] != target_chat
            || found["info"]["forum_topic_id"] != topic
            || found["info"]["is_closed"] != false
            || found["info"]["is_hidden"] != false
        {
            return Err(message("error.topic_settings").into());
        }
    }
    let topic = target_topic.map(|id| json!({"@type":"messageTopicForum","forum_topic_id":id}));
    client.send(&json!({
        "@type":"forwardMessages",
        "@extra":"migration_forward",
        "chat_id":target_chat,
        "topic_id":topic,
        "from_chat_id":source_chat,
        "message_ids":[source_message],
        "options":null,
        "send_copy":true,
        "remove_caption":false
    }))?;
    let response = wait_for(client, "migration_forward", locale)?;
    let copied = response["messages"]
        .as_array()
        .and_then(|messages| messages.first())
        .filter(|message| !message.is_null())
        .ok_or_else(|| message("error.transfer_response"))?;
    if copied["@type"] != "message"
        || copied["chat_id"] != target_chat
        || copied["content"]["@type"] != "messageDocument"
    {
        return Err(message("error.transfer_response").into());
    }
    let copied_id = copied["id"]
        .as_i64()
        .filter(|id| *id > 0)
        .ok_or_else(|| message("error.transfer_response"))?;
    let copied_size = copied["content"]["document"]["document"]["size"]
        .as_u64()
        .ok_or_else(|| message("error.transfer_response"))?;
    if copied_size != source_size {
        return Err(message("error.integrity").into());
    }
    Ok(json!({
        "status":"copied",
        "account_id":account_id.to_string(),
        "source_chat_id":source_chat.to_string(),
        "source_message_id":source_message.to_string(),
        "source_file_id":source_file_id.to_string(),
        "target_chat_id":target_chat.to_string(),
        "target_message_id":copied_id.to_string(),
        "target_topic_id":target_topic.map(|topic| topic.to_string()),
        "size":source_size,
        "send_copy":true,
        "source_mutated":false
    }))
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn copy_operation_id(manifest_sha256: &str, target_chat: i64, target_topic: Option<i32>) -> String {
    let topic = target_topic.map(|id| id.to_string()).unwrap_or_default();
    sha256_hex(
        format!("tele-drive-multipart-copy-v1:{manifest_sha256}:{target_chat}:{topic}").as_bytes(),
    )
}

fn document_identity(
    message_value: &Value,
    chat: i64,
    message_id: i64,
) -> Result<(u64, Option<String>), Box<dyn Error>> {
    if message_value["@type"] != "message"
        || message_value["chat_id"].as_i64() != Some(chat)
        || message_value["id"].as_i64() != Some(message_id)
        || !message_value["sending_state"].is_null()
        || message_value["content"]["@type"] != "messageDocument"
    {
        return Err(message("error.transfer_response").into());
    }
    document_size_and_identity(message_value)
}

fn copied_document_identity(
    message_value: &Value,
    chat: i64,
    message_id: i64,
) -> Result<(u64, Option<String>), Box<dyn Error>> {
    if message_value["@type"] != "message"
        || message_value["chat_id"].as_i64() != Some(chat)
        || message_value["id"].as_i64() != Some(message_id)
        || message_value["content"]["@type"] != "messageDocument"
    {
        return Err(message("error.transfer_response").into());
    }
    let sending_state = &message_value["sending_state"];
    if !sending_state.is_null()
        && sending_state["@type"].as_str() != Some("messageSendingStatePending")
    {
        return Err(message("error.transfer_response").into());
    }
    document_size_and_identity(message_value)
}

fn document_size_and_identity(
    message_value: &Value,
) -> Result<(u64, Option<String>), Box<dyn Error>> {
    let document = &message_value["content"]["document"]["document"];
    let size = document["size"]
        .as_u64()
        .ok_or_else(|| message("error.transfer_response"))?;
    let unique_id = document["remote"]["unique_id"]
        .as_str()
        .filter(|value| !value.is_empty())
        .map(str::to_string);
    Ok((size, unique_id))
}

fn wait_for_copied_document(
    client: &mut impl Transport,
    pending_message: &Value,
    target_chat: i64,
    locale: Locale,
) -> Result<Value, Box<dyn Error>> {
    let temporary_id = pending_message["id"]
        .as_i64()
        .filter(|id| *id > 0)
        .ok_or_else(|| message("error.transfer_response"))?;
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        if Instant::now() >= deadline {
            return Err(message("error.transfer_timeout").into());
        }
        let Some(response) = client.receive(0.25)? else {
            continue;
        };
        if let Some(state) = super::connection_state(&response) {
            eprintln!("{}", locale.text(state));
        }
        match response["@type"].as_str().unwrap_or_default() {
            "updateMessageSendSucceeded"
                if response["old_message_id"].as_i64() == Some(temporary_id) =>
            {
                let completed = response["message"].clone();
                if completed["@type"] != "message"
                    || completed["chat_id"].as_i64() != Some(target_chat)
                    || !completed["sending_state"].is_null()
                {
                    return Err(message("error.transfer_response").into());
                }
                return Ok(completed);
            }
            "updateMessageSendFailed"
                if response["old_message_id"].as_i64() == Some(temporary_id) =>
            {
                let code = response["error"]["code"].as_i64().unwrap_or_default();
                return Err(message("error.telegram_request").with_code(code).into());
            }
            _ => {}
        }
    }
}

fn compatible_remote_identity(source: &Option<String>, target: &Option<String>) -> bool {
    match (source, target) {
        (Some(source), Some(target)) => source == target,
        _ => true,
    }
}

fn ensure_copyable(
    client: &mut impl Transport,
    chat: i64,
    message_id: i64,
    locale: Locale,
) -> Result<(), Box<dyn Error>> {
    let properties = query(
        client,
        json!({"@type":"getMessageProperties","chat_id":chat,"message_id":message_id}),
        "migration_copy_properties",
        locale,
    )?;
    if properties["@type"] != "messageProperties" || properties["can_be_copied"] != true {
        return Err(message("error.takeover_denied").into());
    }
    Ok(())
}

fn fetch_multipart_manifest(
    client: &mut impl Transport,
    chat: i64,
    message_id: i64,
    locale: Locale,
) -> Result<(RemoteFileManifest, String), Box<dyn Error>> {
    let manifest_message = query(
        client,
        json!({"@type":"getMessage","chat_id":chat,"message_id":message_id}),
        "migration_copy_manifest_message",
        locale,
    )?;
    if manifest_message["@type"] != "message"
        || manifest_message["chat_id"].as_i64() != Some(chat)
        || manifest_message["id"].as_i64() != Some(message_id)
        || !manifest_message["sending_state"].is_null()
        || manifest_message["content"]["@type"] != "messageDocument"
    {
        return Err(message("error.transfer_response").into());
    }
    ensure_copyable(client, chat, message_id, locale)?;
    let document = &manifest_message["content"]["document"]["document"];
    let file_id = document["id"]
        .as_i64()
        .filter(|id| *id > 0)
        .ok_or_else(|| message("error.transfer_response"))?;
    let size = document["size"]
        .as_u64()
        .filter(|size| *size > 0 && *size <= MANIFEST_LIMIT)
        .ok_or_else(|| message("error.transfer_response"))?;
    client.send(
        &json!({"@type":"downloadFile","file_id":file_id,"priority":32,
        "offset":0,"limit":0,"synchronous":true,"@extra":"migration_copy_manifest_download"}),
    )?;
    let downloaded = wait_for(client, "migration_copy_manifest_download", locale)?;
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
    if bytes.len() as u64 != size || bytes.len() as u64 > MANIFEST_LIMIT {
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
    let manifest: RemoteFileManifest = serde_json::from_value(envelope["manifest"].clone())?;
    manifest.validate()?;
    if !manifest.is_fully_confirmed() {
        return Err(message("error.multipart_receipt").into());
    }
    Ok((manifest, sha256_hex(&bytes)))
}

fn verify_published_manifest(
    client: &mut impl Transport,
    root: &Path,
    chat: i64,
    message_id: i64,
    expected_sha256: &str,
    expected: &RemoteFileManifest,
    locale: Locale,
) -> Result<(), Box<dyn Error>> {
    let verify_root = root.join("telegram/copy-verify");
    fs::create_dir_all(&verify_root)?;
    let temporary = tempfile::tempdir_in(&verify_root)?;
    let path = temporary.path().join("manifest.json");
    super::transfer::download_with_limit(
        client,
        chat,
        message_id,
        expected_sha256,
        &path,
        locale,
        Some(MANIFEST_LIMIT),
    )?;
    let bytes = fs::read(&path)?;
    let envelope: Value = serde_json::from_slice(&bytes).map_err(|_| message("error.integrity"))?;
    if envelope["format"] != "tele-drive-multipart"
        || envelope["version"] != 1
        || envelope["chat_id"]
            .as_str()
            .and_then(|id| id.parse::<i64>().ok())
            != Some(chat)
    {
        return Err(message("error.integrity").into());
    }
    let manifest: RemoteFileManifest = serde_json::from_value(envelope["manifest"].clone())?;
    manifest.validate()?;
    if manifest != *expected {
        return Err(message("error.integrity").into());
    }
    Ok(())
}

fn same_manifest_content(left: &RemoteFileManifest, right: &RemoteFileManifest) -> bool {
    left.operation_id == right.operation_id
        && left.file_size == right.file_size
        && left.file_sha256 == right.file_sha256
        && left.local_chunk_size == right.local_chunk_size
        && left.remote_part_size == right.remote_part_size
        && left.parts.len() == right.parts.len()
        && left.parts.iter().zip(&right.parts).all(|(left, right)| {
            left.ordinal == right.ordinal
                && left.offset == right.offset
                && left.size == right.size
                && left.sha256 == right.sha256
                && left.local_chunks == right.local_chunks
        })
}

fn copy_report(
    receipt: &Value,
    source_chat: i64,
    source_message: i64,
    resumed_parts: u64,
    already_uploaded: bool,
    receipt_path: &Path,
) -> Value {
    let manifest = &receipt["manifest"];
    json!({
        "status": "copied",
        "format": MULTIPART_COPY_FORMAT,
        "source_chat_id": source_chat.to_string(),
        "source_message_id": source_message.to_string(),
        "target_chat_id": receipt["chat_id"],
        "target_message_id": receipt["manifest_message_id"],
        "manifest_message_id": receipt["manifest_message_id"],
        "manifest_sha256": receipt["manifest_sha256"],
        "content_sha256": manifest["file_sha256"],
        "file_size": manifest["file_size"],
        "parts": manifest["parts"].as_array().map(Vec::len).unwrap_or(0),
        "operation_id": receipt["operation_id"],
        "target_topic_id": receipt["copy"]["target_topic_id"],
        "resumed_parts": resumed_parts,
        "already_uploaded": already_uploaded,
        "send_copy": true,
        "source_mutated": false,
        "receipt": receipt_path
    })
}

/// Copy a fully confirmed multipart file server-side into a target chat or
/// forum topic. Each part is copied with `forwardMessages(send_copy=true)`,
/// verified by size and remote file identity, and checkpointed to a receipt.
/// A new manifest referencing the target message identifiers is published and
/// then downloaded back to verify its digest before the operation reports
/// success.
#[expect(
    clippy::too_many_arguments,
    reason = "Multipart copy inputs mirror the CLI migration command"
)]
pub fn copy_multipart(
    library: &Path,
    root: &Path,
    source_chat: i64,
    source_message: i64,
    target_chat: i64,
    target_topic: Option<i32>,
    receipt: &Path,
    locale: Locale,
) -> Result<Value, Box<dyn Error>> {
    if source_chat == 0
        || source_message <= 0
        || target_chat == 0
        || target_topic.is_some_and(|topic| topic <= 0)
    {
        return Err(message("error.transfer_input").into());
    }
    let parent = receipt
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;
    let receipt_path = parent.canonicalize()?.join(
        receipt
            .file_name()
            .ok_or_else(|| message("error.receipt"))?,
    );
    let _lock = super::transfer::recovery::lock_receipt(&receipt_path)?;
    with_session(library, root, false, locale, |client, account| {
        copy_multipart_with(
            client,
            &account,
            root,
            source_chat,
            source_message,
            target_chat,
            target_topic,
            &receipt_path,
            locale,
        )
    })
}

#[expect(
    clippy::too_many_arguments,
    reason = "Multipart copy inputs mirror the CLI migration command"
)]
fn copy_multipart_with(
    client: &mut impl Transport,
    account: &Value,
    root: &Path,
    source_chat: i64,
    source_message: i64,
    target_chat: i64,
    target_topic: Option<i32>,
    receipt_path: &Path,
    locale: Locale,
) -> Result<Value, Box<dyn Error>> {
    let account_id = account["user_id"]
        .as_i64()
        .filter(|id| *id > 0)
        .ok_or_else(|| message("error.account_response"))?
        .to_string();
    let (source_manifest, source_manifest_sha256) =
        fetch_multipart_manifest(client, source_chat, source_message, locale)?;
    let target = query(
        client,
        json!({"@type":"getChat","chat_id":target_chat}),
        "migration_copy_target_chat",
        locale,
    )?;
    if target["@type"] != "chat"
        || target["id"] != target_chat
        || target["type"]["@type"] != "chatTypeSupergroup"
        || target["type"]["is_channel"] != false
        || target["message_auto_delete_time"] != 0
    {
        return Err(message("error.topic_settings").into());
    }
    let mut topic_name: Option<String> = None;
    if let Some(topic) = target_topic {
        let found = query(
            client,
            json!({"@type":"getForumTopic","chat_id":target_chat,"forum_topic_id":topic}),
            "migration_copy_target_topic",
            locale,
        )?;
        if found["@type"] != "forumTopic"
            || found["info"]["chat_id"] != target_chat
            || found["info"]["forum_topic_id"] != topic
            || found["info"]["is_closed"] != false
            || found["info"]["is_hidden"] != false
        {
            return Err(message("error.topic_settings").into());
        }
        let name = found["info"]["name"]
            .as_str()
            .filter(|name| !name.is_empty())
            .ok_or_else(|| message("error.topic_settings"))?;
        topic_name = Some(name.to_string());
    }

    let mut receipt = if receipt_path.exists() {
        let value: Value = serde_json::from_slice(&fs::read(receipt_path)?)
            .map_err(|_| message("error.receipt"))?;
        if value["format"] != MULTIPART_COPY_FORMAT
            || value["version"] != MULTIPART_COPY_VERSION
            || value["source"]["chat_id"]
                .as_str()
                .and_then(|id| id.parse::<i64>().ok())
                != Some(source_chat)
            || value["source"]["message_id"]
                .as_str()
                .and_then(|id| id.parse::<i64>().ok())
                != Some(source_message)
            || value["source"]["manifest_sha256"].as_str() != Some(source_manifest_sha256.as_str())
            || value["chat_id"]
                .as_str()
                .and_then(|id| id.parse::<i64>().ok())
                != Some(target_chat)
            || value["copy"]["target_topic_id"]
                .as_i64()
                .map(|id| id as i32)
                != target_topic
            || value["copy"]["account_id"].as_str() != Some(account_id.as_str())
        {
            return Err(message("error.receipt_mismatch").into());
        }
        value
    } else {
        let operation_id = copy_operation_id(&source_manifest_sha256, target_chat, target_topic);
        let initial = json!({
            "format": MULTIPART_COPY_FORMAT,
            "version": MULTIPART_COPY_VERSION,
            "status": "copying",
            "chat_id": target_chat.to_string(),
            "source_path": format!("/.multipart/{operation_id}"),
            "operation_id": operation_id,
            "account_id": account_id,
            "source": {
                "chat_id": source_chat.to_string(),
                "message_id": source_message.to_string(),
                "manifest_sha256": source_manifest_sha256
            },
            "copy": {
                "account_id": account_id,
                "target_topic_id": target_topic,
                "target_topic_name": topic_name,
                "copied_parts": {}
            },
            "manifest": source_manifest.clone(),
            "manifest_message_id": null,
            "manifest_sha256": null
        });
        super::save_metadata(receipt_path, &initial)?;
        initial
    };

    let mut target_manifest: RemoteFileManifest =
        serde_json::from_value(receipt["manifest"].clone())?;
    if !same_manifest_content(&target_manifest, &source_manifest) {
        return Err(message("error.receipt_mismatch").into());
    }
    if receipt["status"] == "uploaded" {
        let expected_sha = receipt["manifest_sha256"]
            .as_str()
            .ok_or_else(|| message("error.multipart_receipt"))?;
        let message_id = receipt["manifest_message_id"]
            .as_str()
            .and_then(|id| id.parse::<i64>().ok())
            .filter(|id| *id > 0)
            .ok_or_else(|| message("error.multipart_receipt"))?;
        target_manifest.validate()?;
        if !target_manifest.is_fully_confirmed() {
            return Err(message("error.multipart_receipt").into());
        }
        verify_published_manifest(
            client,
            root,
            target_chat,
            message_id,
            expected_sha,
            &target_manifest,
            locale,
        )?;
        return Ok(copy_report(
            &receipt,
            source_chat,
            source_message,
            0,
            true,
            receipt_path,
        ));
    }

    let mut copied: BTreeMap<u64, i64> = receipt["copy"]["copied_parts"]
        .as_object()
        .map(|parts| {
            parts
                .iter()
                .filter_map(|(ordinal, id)| {
                    Some((
                        ordinal.parse::<u64>().ok()?,
                        id.as_str()?.parse::<i64>().ok()?,
                    ))
                })
                .collect()
        })
        .unwrap_or_default();
    let mut resumed_parts = 0_u64;
    for (index, part) in source_manifest.parts.iter().enumerate() {
        let source_part_id = part
            .message_id
            .as_deref()
            .and_then(|id| id.parse::<i64>().ok())
            .filter(|id| *id > 0)
            .ok_or_else(|| message("error.multipart_receipt"))?;
        let source_part = query(
            client,
            json!({"@type":"getMessage","chat_id":source_chat,"message_id":source_part_id}),
            "migration_copy_source_part",
            locale,
        )?;
        let (source_size, source_unique) =
            document_identity(&source_part, source_chat, source_part_id)?;
        if source_size != part.size {
            return Err(message("error.integrity").into());
        }
        ensure_copyable(client, source_chat, source_part_id, locale)?;
        if let Some(existing_id) = copied.get(&part.ordinal).copied() {
            let existing = query(
                client,
                json!({"@type":"getMessage","chat_id":target_chat,"message_id":existing_id}),
                "migration_copy_target_part",
                locale,
            );
            if let Ok(existing) = existing
                && let Ok((target_size, target_unique)) =
                    document_identity(&existing, target_chat, existing_id)
                && target_size == part.size
                && compatible_remote_identity(&source_unique, &target_unique)
            {
                target_manifest.parts[index].message_id = Some(existing_id.to_string());
                resumed_parts += 1;
                continue;
            }
            copied.remove(&part.ordinal);
        }
        let topic = target_topic.map(|id| json!({"@type":"messageTopicForum","forum_topic_id":id}));
        let tag = format!("migration_copy_forward_{}", part.ordinal);
        client.send(&json!({
            "@type":"forwardMessages",
            "@extra":tag,
            "chat_id":target_chat,
            "topic_id":topic,
            "from_chat_id":source_chat,
            "message_ids":[source_part_id],
            "options":null,
            "send_copy":true,
            "remove_caption":false
        }))?;
        let response = wait_for(client, &tag, locale)?;
        let copied_message = response["messages"]
            .as_array()
            .and_then(|messages| messages.first())
            .filter(|message| !message.is_null())
            .ok_or_else(|| message("error.transfer_response"))?;
        if copied_message["@type"] != "message"
            || copied_message["chat_id"] != target_chat
            || copied_message["content"]["@type"] != "messageDocument"
        {
            return Err(message("error.transfer_response").into());
        }
        let temporary_id = copied_message["id"]
            .as_i64()
            .filter(|id| *id > 0)
            .ok_or_else(|| message("error.transfer_response"))?;
        let (initial_size, initial_unique) =
            copied_document_identity(copied_message, target_chat, temporary_id)?;
        if initial_size != part.size || !compatible_remote_identity(&source_unique, &initial_unique)
        {
            return Err(message("error.integrity").into());
        }
        let completed = if copied_message["sending_state"].is_null() {
            copied_message.clone()
        } else {
            wait_for_copied_document(client, copied_message, target_chat, locale)?
        };
        let copied_id = completed["id"]
            .as_i64()
            .filter(|id| *id > 0)
            .ok_or_else(|| message("error.transfer_response"))?;
        let (copied_size, copied_unique) = document_identity(&completed, target_chat, copied_id)?;
        if copied_size != part.size || !compatible_remote_identity(&source_unique, &copied_unique) {
            return Err(message("error.integrity").into());
        }
        copied.insert(part.ordinal, copied_id);
        target_manifest.parts[index].message_id = Some(copied_id.to_string());
        let copied_value = copied
            .iter()
            .map(|(ordinal, id)| (ordinal.to_string(), json!(id.to_string())))
            .collect::<serde_json::Map<_, _>>();
        receipt["copy"]["copied_parts"] = Value::Object(copied_value);
        receipt["manifest"] = serde_json::to_value(&target_manifest)?;
        receipt["status"] = "copying".into();
        super::save_metadata(receipt_path, &receipt)?;
    }
    target_manifest.validate()?;
    if !target_manifest.is_fully_confirmed() {
        return Err(message("error.multipart_receipt").into());
    }
    let envelope = json!({
        "format":"tele-drive-multipart",
        "version":1,
        "chat_id":target_chat.to_string(),
        "manifest":target_manifest.clone()
    });
    let envelope_bytes = serde_json::to_vec(&envelope)?;
    let manifest_sha256 = sha256_hex(&envelope_bytes);
    let operation_id = receipt["operation_id"]
        .as_str()
        .filter(|value| value.len() == 64)
        .ok_or_else(|| message("error.receipt"))?
        .to_string();
    let stage_path = root
        .join("telegram/staging")
        .join(format!("copy-manifest-{manifest_sha256}.json"));
    let child_receipt = {
        let mut name = receipt_path.as_os_str().to_os_string();
        name.push(".manifest.json");
        PathBuf::from(name)
    };
    receipt["manifest"] = serde_json::to_value(&target_manifest)?;
    receipt["manifest_sha256"] = manifest_sha256.clone().into();
    receipt["status"] = "publishing_manifest".into();
    super::save_metadata(receipt_path, &receipt)?;
    let manifest_message_id = super::transfer::send_manifest_document(
        client,
        account,
        super::transfer::ManifestDocumentRequest {
            chat: target_chat,
            operation_id: &operation_id,
            envelope: &envelope_bytes,
            stage_path: &stage_path,
            child_receipt: &child_receipt,
            topic: target_topic.zip(topic_name.as_deref()),
        },
        locale,
    )?;
    let manifest_message_id = manifest_message_id
        .parse::<i64>()
        .ok()
        .filter(|id| *id > 0)
        .ok_or_else(|| message("error.transfer_response"))?;
    verify_published_manifest(
        client,
        root,
        target_chat,
        manifest_message_id,
        &manifest_sha256,
        &target_manifest,
        locale,
    )?;
    receipt["manifest_message_id"] = manifest_message_id.to_string().into();
    receipt["manifest_sha256"] = manifest_sha256.into();
    receipt["status"] = "uploaded".into();
    super::save_metadata(receipt_path, &receipt)?;
    Ok(copy_report(
        &receipt,
        source_chat,
        source_message,
        resumed_parts,
        false,
        receipt_path,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    struct Script {
        events: VecDeque<Value>,
        requests: Vec<Value>,
    }

    impl Transport for Script {
        fn send(&mut self, request: &Value) -> Result<(), Box<dyn Error>> {
            self.requests.push(request.clone());
            Ok(())
        }
        fn receive(&mut self, _: f64) -> Result<Option<Value>, Box<dyn Error>> {
            let mut reply = self.events.pop_front().ok_or("script exhausted")?;
            reply["@extra"] = self.requests.last().ok_or("no request")?["@extra"].clone();
            Ok(Some(reply))
        }
    }

    fn script(copyable: bool) -> Script {
        Script {
            events: VecDeque::from([
                json!({"@type":"message","chat_id":-100,"id":10,"sending_state":null,
                    "content":{"@type":"messageDocument","document":{"document":{"id":5,"size":3}}}}),
                json!({"@type":"messageProperties","can_be_copied":copyable}),
                json!({"@type":"chat","id":-200,"type":{"@type":"chatTypeSupergroup","is_channel":false},"message_auto_delete_time":0}),
                json!({"@type":"forumTopic","info":{"chat_id":-200,"forum_topic_id":7,"is_closed":false,"is_hidden":false}}),
                json!({"@type":"messages","messages":[{"@type":"message","chat_id":-200,"id":20,
                    "content":{"@type":"messageDocument","document":{"document":{"id":6,"size":3}}}}]}),
            ]),
            requests: vec![],
        }
    }

    #[test]
    fn copy_verifies_permissions_and_never_mutates_source() -> Result<(), Box<dyn Error>> {
        let mut client = script(true);
        let report = copy_message_with(&mut client, 77, -100, 10, -200, Some(7), Locale::En)?;
        assert_eq!(report["status"], "copied");
        assert_eq!(report["target_message_id"], "20");
        assert_eq!(report["source_mutated"], false);
        let forward = client
            .requests
            .iter()
            .find(|request| request["@type"] == "forwardMessages")
            .ok_or("missing forward")?;
        assert_eq!(forward["send_copy"], true);
        assert_eq!(forward["from_chat_id"], -100);
        assert_eq!(forward["message_ids"][0], 10);
        assert_eq!(forward["topic_id"]["forum_topic_id"], 7);
        assert!(client.requests.iter().all(|request| !matches!(
            request["@type"].as_str(),
            Some("deleteMessages" | "sendMessage" | "editMessageText")
        )));
        Ok(())
    }

    #[test]
    fn copy_rejects_uncopyable_or_unavailable_source() -> Result<(), Box<dyn Error>> {
        let mut client = script(false);
        assert!(copy_message_with(&mut client, 77, -100, 10, -200, None, Locale::En).is_err());
        assert!(
            client
                .requests
                .iter()
                .all(|request| request["@type"] != "forwardMessages")
        );
        Ok(())
    }

    fn sample_manifest() -> Result<RemoteFileManifest, Box<dyn Error>> {
        use tele_drive_core::remote::{LocalChunkRef, RemotePartState, build_manifest};
        let chunks = vec![
            LocalChunkRef {
                ordinal: 0,
                offset: 0,
                size: 4,
                sha256: "a".repeat(64),
            },
            LocalChunkRef {
                ordinal: 1,
                offset: 4,
                size: 4,
                sha256: "b".repeat(64),
            },
        ];
        let mut manifest = build_manifest("c".repeat(64), 8, "d".repeat(64), 4, 4, &chunks)?;
        manifest.transition_part(0, RemotePartState::Sending)?;
        manifest.confirm_part(0, "10", "a".repeat(64))?;
        manifest.transition_part(1, RemotePartState::Sending)?;
        manifest.confirm_part(1, "11", "b".repeat(64))?;
        Ok(manifest)
    }

    struct MultipartScript {
        source_chat: i64,
        source_manifest_file: PathBuf,
        source_manifest_size: u64,
        target_chat: i64,
        account_id: i64,
        next_message_id: i64,
        messages: BTreeMap<(i64, i64), Value>,
        files: BTreeMap<i64, PathBuf>,
        copyable: BTreeMap<i64, bool>,
        delay_copy_completion: bool,
        queued_update: Option<Value>,
        requests: Vec<Value>,
        pending: VecDeque<Value>,
    }

    impl MultipartScript {
        fn new(
            source_chat: i64,
            source_manifest_message: i64,
            source_manifest_file: PathBuf,
            source_manifest_size: u64,
            target_chat: i64,
            account_id: i64,
            next_message_id: i64,
        ) -> Self {
            let mut messages = BTreeMap::new();
            messages.insert(
                (source_chat, source_manifest_message),
                json!({
                    "@type":"message",
                    "chat_id":source_chat,
                    "id":source_manifest_message,
                    "sending_state":null,
                    "content":{"@type":"messageDocument","document":{"document":{
                        "id":1000,"size":source_manifest_size,
                        "remote":{"unique_id":"manifest"}
                    }}}
                }),
            );
            for (id, size, unique) in [(10_i64, 4_u64, "u10"), (11, 4, "u11")] {
                messages.insert(
                    (source_chat, id),
                    json!({
                        "@type":"message",
                        "chat_id":source_chat,
                        "id":id,
                        "sending_state":null,
                        "content":{"@type":"messageDocument","document":{"document":{
                            "id":2000 + id,"size":size,"remote":{"unique_id":unique}
                        }}}
                    }),
                );
            }
            Self {
                source_chat,
                source_manifest_file,
                source_manifest_size,
                target_chat,
                account_id,
                next_message_id,
                messages,
                files: BTreeMap::from([(1000, PathBuf::new())]),
                copyable: BTreeMap::new(),
                delay_copy_completion: false,
                queued_update: None,
                requests: Vec::new(),
                pending: VecDeque::new(),
            }
        }

        fn delay_copy_completion(&mut self) {
            self.delay_copy_completion = true;
        }

        fn set_file(&mut self, file_id: i64, path: PathBuf) {
            self.files.insert(file_id, path);
        }

        fn add_target_message(&mut self, id: i64, size: u64, unique: &str) {
            self.messages.insert(
                (self.target_chat, id),
                json!({
                    "@type":"message",
                    "chat_id":self.target_chat,
                    "id":id,
                    "sending_state":null,
                    "content":{"@type":"messageDocument","document":{"document":{
                        "id":3000 + id,"size":size,"remote":{"unique_id":unique}
                    }}}
                }),
            );
        }
    }

    impl Transport for MultipartScript {
        fn send(&mut self, request: &Value) -> Result<(), Box<dyn Error>> {
            self.requests.push(request.clone());
            let extra = request["@extra"].clone();
            let response = match request["@type"].as_str().unwrap_or_default() {
                "getChat" => json!({
                    "@type":"chat","id":self.target_chat,
                    "type":{"@type":"chatTypeSupergroup","is_channel":false},
                    "message_auto_delete_time":0
                }),
                "getMessageProperties" => {
                    let id = request["message_id"].as_i64().unwrap_or_default();
                    let copyable = self.copyable.get(&id).copied().unwrap_or(true);
                    json!({"@type":"messageProperties","can_be_copied":copyable})
                }
                "getMessage" => {
                    let chat = request["chat_id"].as_i64().unwrap_or_default();
                    let id = request["message_id"].as_i64().unwrap_or_default();
                    self.messages
                        .get(&(chat, id))
                        .cloned()
                        .ok_or_else(|| message("error.transfer_response"))?
                }
                "downloadFile" => {
                    let file_id = request["file_id"].as_i64().unwrap_or_default();
                    let path = if file_id == 1000 {
                        self.source_manifest_file.clone()
                    } else {
                        self.files
                            .get(&file_id)
                            .cloned()
                            .ok_or_else(|| message("error.transfer_response"))?
                    };
                    let size = fs::metadata(&path)?.len();
                    if file_id == 1000 && size != self.source_manifest_size {
                        return Err(message("error.integrity").into());
                    }
                    json!({
                        "@type":"file","id":file_id,"size":size,
                        "local":{"is_downloading_completed":true,"path":path}
                    })
                }
                "forwardMessages" => {
                    let source_id = request["message_ids"][0].as_i64().unwrap_or_default();
                    let source = self
                        .messages
                        .get(&(self.source_chat, source_id))
                        .ok_or_else(|| message("error.transfer_response"))?
                        .clone();
                    let document = &source["content"]["document"]["document"];
                    let id = self.next_message_id;
                    self.next_message_id += 1;
                    let completed = json!({
                        "@type":"message","chat_id":self.target_chat,"id":id,
                        "sending_state":null,
                        "content":{"@type":"messageDocument","document":{"document":{
                            "id":4000 + id,
                            "size":document["size"],
                            "remote":{"unique_id":document["remote"]["unique_id"]}
                        }}}
                    });
                    let response_message = if self.delay_copy_completion {
                        json!({
                            "@type":"message","chat_id":self.target_chat,"id":id,
                            "sending_state":{"@type":"messageSendingStatePending","sending_id":0},
                            "content":{"@type":"messageDocument","document":{"document":{
                                "id":4000 + id,
                                "size":document["size"],
                                "remote":{"unique_id":document["remote"]["unique_id"]}
                            }}}
                        })
                    } else {
                        completed.clone()
                    };
                    self.messages
                        .insert((self.target_chat, id), completed.clone());
                    if self.delay_copy_completion {
                        self.queued_update = Some(json!({
                            "@type":"updateMessageSendSucceeded",
                            "old_message_id":id,
                            "message":completed
                        }));
                    }
                    json!({"@type":"messages","messages":[response_message]})
                }
                "sendMessage" => {
                    let id = self.next_message_id;
                    self.next_message_id += 1;
                    let path = request["input_message_content"]["document"]["path"]
                        .as_str()
                        .ok_or_else(|| message("error.transfer_response"))?;
                    let path = PathBuf::from(path);
                    let size = fs::metadata(&path)?.len();
                    let file_id = 5000 + id;
                    self.files.insert(file_id, path);
                    let message_value = json!({
                        "@type":"message","chat_id":self.target_chat,"id":id,
                        "is_outgoing":true,"sender_id":{"@type":"messageSenderUser","user_id":self.account_id},
                        "sending_state":null,
                        "content":{"@type":"messageDocument",
                            "caption":{"text":request["input_message_content"]["caption"]["text"]},
                            "document":{"document":{
                                "id":file_id,"size":size,"remote":{"unique_id":format!("manifest-{id}")}
                            }}}
                    });
                    self.messages
                        .insert((self.target_chat, id), message_value.clone());
                    message_value
                }
                other => return Err(format!("unexpected request {other}").into()),
            };
            let mut response = response;
            if !extra.is_null() {
                response["@extra"] = extra;
            }
            self.pending.push_back(response);
            if let Some(update) = self.queued_update.take() {
                self.pending.push_back(update);
            }
            Ok(())
        }

        fn receive(&mut self, _: f64) -> Result<Option<Value>, Box<dyn Error>> {
            Ok(self.pending.pop_front())
        }
    }

    fn write_source_manifest(
        root: &Path,
        manifest: &RemoteFileManifest,
    ) -> Result<(PathBuf, u64), Box<dyn Error>> {
        let path = root.join("source-manifest.json");
        let envelope = json!({"format":"tele-drive-multipart","version":1,"chat_id":"-100","manifest":manifest});
        let bytes = serde_json::to_vec(&envelope)?;
        fs::write(&path, &bytes)?;
        Ok((path, bytes.len() as u64))
    }

    #[test]
    fn copy_multipart_rewrites_manifest_and_resumes_from_checkpoint() -> Result<(), Box<dyn Error>>
    {
        let directory = tempfile::tempdir()?;
        let root = directory.path().join("repository");
        fs::create_dir_all(&root)?;
        let manifest = sample_manifest()?;
        let (manifest_path, manifest_size) = write_source_manifest(&root, &manifest)?;
        let receipt_path = directory.path().join("copy-receipt.json");
        let mut client =
            MultipartScript::new(-100, 50, manifest_path.clone(), manifest_size, -200, 77, 20);
        client.delay_copy_completion();
        let report = copy_multipart_with(
            &mut client,
            &json!({"user_id":77}),
            &root,
            -100,
            50,
            -200,
            None,
            &receipt_path,
            Locale::En,
        )?;
        assert_eq!(report["status"], "copied");
        assert_eq!(report["parts"], 2);
        assert_eq!(report["content_sha256"], "d".repeat(64));
        assert_eq!(report["source_mutated"], false);
        assert_eq!(report["already_uploaded"], false);
        let receipt: Value = serde_json::from_slice(&fs::read(&receipt_path)?)?;
        assert_eq!(receipt["status"], "uploaded");
        assert_eq!(receipt["chat_id"], "-200");
        assert_eq!(receipt["manifest"]["parts"][0]["message_id"], "20");
        assert_eq!(receipt["manifest"]["parts"][1]["message_id"], "21");
        let forwards: Vec<_> = client
            .requests
            .iter()
            .filter(|request| request["@type"] == "forwardMessages")
            .collect();
        assert_eq!(forwards.len(), 2);
        assert!(
            forwards
                .iter()
                .all(|request| { request["send_copy"] == true && request["from_chat_id"] == -100 })
        );
        assert!(client.requests.iter().all(|request| {
            !matches!(
                request["@type"].as_str(),
                Some("deleteMessages" | "editMessageText")
            )
        }));

        // A second invocation verifies and reuses the uploaded manifest without
        // copying parts or sending messages again.
        let manifest_message_id = receipt["manifest_message_id"]
            .as_str()
            .and_then(|id| id.parse::<i64>().ok())
            .ok_or("manifest message id")?;
        let staged = root.join("telegram/staging").join(format!(
            "copy-manifest-{}.json",
            sha256_hex(
                format!(
                    "{}:-200:",
                    receipt["source"]["manifest_sha256"]
                        .as_str()
                        .unwrap_or_default()
                )
                .as_bytes()
            )
        ));
        // The exact staged name is derived from the source manifest digest and
        // target coordinates; locate it directly if the helper naming differs.
        let staged = if staged.exists() {
            staged
        } else {
            fs::read_dir(root.join("telegram/staging"))?
                .filter_map(std::result::Result::ok)
                .map(|entry| entry.path())
                .find(|path| {
                    path.file_name()
                        .and_then(|name| name.to_str())
                        .is_some_and(|name| name.starts_with("copy-manifest-"))
                })
                .ok_or("missing staged manifest")?
        };
        let published_bytes = fs::read(&staged)?;
        let published_envelope: Value = serde_json::from_slice(&published_bytes)?;
        let published_manifest: RemoteFileManifest =
            serde_json::from_value(published_envelope["manifest"].clone())?;
        let mut verify_client =
            MultipartScript::new(-100, 50, manifest_path.clone(), manifest_size, -200, 77, 30);
        verify_client.add_target_message(
            manifest_message_id,
            published_bytes.len() as u64,
            "published",
        );
        verify_client.set_file(3000 + manifest_message_id, staged);
        let repeat = copy_multipart_with(
            &mut verify_client,
            &json!({"user_id":77}),
            &root,
            -100,
            50,
            -200,
            None,
            &receipt_path,
            Locale::En,
        )?;
        assert_eq!(repeat["already_uploaded"], true);
        assert!(verify_client.requests.iter().all(|request| {
            !matches!(
                request["@type"].as_str(),
                Some("forwardMessages" | "sendMessage")
            )
        }));
        assert_eq!(
            published_manifest.parts[0].message_id.as_deref(),
            Some("20")
        );

        // Resume from a checkpoint where only part 0 was copied.
        let partial_receipt = directory.path().join("partial-receipt.json");
        let mut partial_manifest = manifest.clone();
        partial_manifest.parts[0].message_id = Some("20".into());
        let operation_id = copy_operation_id(
            receipt["source"]["manifest_sha256"]
                .as_str()
                .unwrap_or_default(),
            -200,
            None,
        );
        let partial = json!({
            "format": MULTIPART_COPY_FORMAT,
            "version": MULTIPART_COPY_VERSION,
            "status": "copying",
            "chat_id": "-200",
            "source_path": format!("/.multipart/{operation_id}"),
            "operation_id": operation_id,
            "account_id": "77",
            "source": {
                "chat_id": "-100",
                "message_id": "50",
                "manifest_sha256": receipt["source"]["manifest_sha256"]
            },
            "copy": {
                "account_id": "77",
                "target_topic_id": null,
                "target_topic_name": null,
                "copied_parts": {"0":"20"}
            },
            "manifest": partial_manifest,
            "manifest_message_id": null,
            "manifest_sha256": null
        });
        fs::write(&partial_receipt, serde_json::to_vec(&partial)?)?;
        let mut resume_client =
            MultipartScript::new(-100, 50, manifest_path.clone(), manifest_size, -200, 77, 40);
        resume_client.add_target_message(20, 4, "u10");
        let resumed = copy_multipart_with(
            &mut resume_client,
            &json!({"user_id":77}),
            &root,
            -100,
            50,
            -200,
            None,
            &partial_receipt,
            Locale::En,
        )?;
        assert_eq!(resumed["status"], "copied");
        assert_eq!(resumed["resumed_parts"], 1);
        let resumed_forwards: Vec<_> = resume_client
            .requests
            .iter()
            .filter(|request| request["@type"] == "forwardMessages")
            .collect();
        assert_eq!(resumed_forwards.len(), 1);
        assert_eq!(resumed_forwards[0]["message_ids"][0], 11);
        Ok(())
    }

    #[test]
    fn copy_multipart_rejects_uncopyable_part_before_any_forward() -> Result<(), Box<dyn Error>> {
        let directory = tempfile::tempdir()?;
        let root = directory.path().join("repository");
        fs::create_dir_all(&root)?;
        let manifest = sample_manifest()?;
        let (manifest_path, manifest_size) = write_source_manifest(&root, &manifest)?;
        let receipt_path = directory.path().join("copy-receipt.json");
        let mut client =
            MultipartScript::new(-100, 50, manifest_path.clone(), manifest_size, -200, 77, 20);
        client.copyable.insert(10, false);
        let error = copy_multipart_with(
            &mut client,
            &json!({"user_id":77}),
            &root,
            -100,
            50,
            -200,
            None,
            &receipt_path,
            Locale::En,
        );
        assert!(error.is_err());
        assert!(
            client
                .requests
                .iter()
                .all(|request| request["@type"] != "forwardMessages")
        );
        Ok(())
    }
}
