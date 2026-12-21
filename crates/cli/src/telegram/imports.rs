//! Read-only scan of Saved Messages, group and channel files into the local
//! imported-reference index.
//!
//! The scan only sends read requests (`getChats`, `getChat`, `getChatHistory`,
//! `getMessage` and `createPrivateChat` for the account's own Saved Messages
//! chat). It never downloads file contents and never sends or edits messages.

use std::{
    collections::BTreeSet,
    error::Error,
    fs::File,
    io::{Read, Write},
    path::Path,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tele_drive_core::{
    Engine, ImportCandidate, ImportSourceKind, ImportStatus, ImportStatusUpdate, ImportedFile,
};

use super::{Transport, with_session};
use crate::i18n::{Locale, message};

const REQUEST_TIMEOUT: Duration = Duration::from_secs(120);

/// Bounded scan request for importing Telegram file references.
#[derive(Debug, Clone)]
pub struct ImportRequest {
    /// Explicit chat identifiers; when non-empty category flags are ignored.
    pub chat_ids: Vec<i64>,
    /// Include the account's Saved Messages chat during discovery.
    pub saved: bool,
    /// Include group and supergroup chats during discovery.
    pub groups: bool,
    /// Include broadcast channels during discovery.
    pub channels: bool,
    /// Destination root for mapped import paths.
    pub destination: String,
    /// Maximum discovered chats (explicit chat identifiers are not capped).
    pub max_chats: u32,
    /// Maximum messages scanned per chat.
    pub max_messages: u32,
}

enum TdResponse {
    Ok(Value),
    Error(i64),
}

fn request(
    client: &mut impl Transport,
    request: Value,
    tag: &str,
) -> Result<TdResponse, Box<dyn Error>> {
    let mut request = request;
    request["@extra"] = tag.into();
    client.send(&request)?;
    let deadline = Instant::now() + REQUEST_TIMEOUT;
    while Instant::now() < deadline {
        let Some(response) = client.receive(0.25)? else {
            continue;
        };
        if response["@extra"] != tag {
            continue;
        }
        if response["@type"] == "error" {
            return Ok(TdResponse::Error(
                response["code"].as_i64().unwrap_or_default(),
            ));
        }
        return Ok(TdResponse::Ok(response));
    }
    Err(message("error.transfer_timeout").into())
}

fn telegram_error(code: i64) -> Box<dyn Error> {
    message("error.telegram_request").with_code(code).into()
}

fn validate_request(request: &ImportRequest) -> Result<(), Box<dyn Error>> {
    if request.destination.is_empty()
        || !request.destination.starts_with('/')
        || request.destination.len() > 4096
        || !(1..=100).contains(&request.max_chats)
        || !(1..=1000).contains(&request.max_messages)
        || request.chat_ids.len() > 100
        || request.chat_ids.contains(&0)
        || (request.chat_ids.is_empty() && !request.saved && !request.groups && !request.channels)
    {
        return Err(message("error.transfer_input").into());
    }
    Ok(())
}

/// Scan selected chats and import file references into the repository.
pub fn scan(
    library: &Path,
    root: &Path,
    request: &ImportRequest,
    locale: Locale,
) -> Result<Value, Box<dyn Error>> {
    validate_request(request)?;
    with_session(library, root, false, locale, |client, account| {
        let account_id = account["user_id"]
            .as_i64()
            .filter(|id| *id > 0)
            .ok_or_else(|| message("error.account_response"))?;
        let mut engine = Engine::open(root)?;
        scan_with(client, &mut engine, account_id, request)
    })
}

fn classify_chat(chat: &Value, account_id: i64) -> Option<(ImportSourceKind, String)> {
    if chat["@type"] != "chat" {
        return None;
    }
    let id = chat["id"].as_i64()?;
    let kind = match chat["type"]["@type"].as_str()? {
        "chatTypePrivate" if id == account_id => ImportSourceKind::Saved,
        "chatTypeSupergroup" => {
            if chat["type"]["is_channel"].as_bool()? {
                ImportSourceKind::Channel
            } else {
                ImportSourceKind::Group
            }
        }
        "chatTypeBasicGroup" => ImportSourceKind::Group,
        _ => return None,
    };
    let title = chat["title"]
        .as_str()
        .filter(|title| !title.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| match kind {
            ImportSourceKind::Saved => "Saved Messages".into(),
            ImportSourceKind::Group => format!("Group {id}"),
            ImportSourceKind::Channel => format!("Channel {id}"),
        });
    Some((kind, title))
}

struct ScannedChat {
    chat_id: i64,
    title: String,
    kind: ImportSourceKind,
}

struct ExtractedFile {
    file_id: i64,
    name: String,
    size: u64,
}

fn extract_file(message: &Value, message_id: i64) -> Option<ExtractedFile> {
    let content = &message["content"];
    let (content_key, file_key, default_name) = match content["@type"].as_str()? {
        "messageDocument" => ("document", "document", format!("document-{message_id}.bin")),
        "messageVideo" => ("video", "video", format!("video-{message_id}.mp4")),
        "messageAudio" => ("audio", "audio", format!("audio-{message_id}.mp3")),
        "messageAnimation" => (
            "animation",
            "animation",
            format!("animation-{message_id}.mp4"),
        ),
        "messageVoice" => ("voice", "voice", format!("voice-{message_id}.ogg")),
        _ => return None,
    };
    let media = &content[content_key];
    let file = &media[file_key];
    let file_id = file["id"].as_i64().filter(|id| *id > 0)?;
    let size = file["size"].as_u64()?;
    let name = media["file_name"]
        .as_str()
        .filter(|name| !name.is_empty())
        .map(str::to_string)
        .unwrap_or(default_name);
    Some(ExtractedFile {
        file_id,
        name,
        size,
    })
}

fn existing_for_chat(
    engine: &Engine,
    chat_id: i64,
) -> Result<Vec<tele_drive_core::ImportedFile>, Box<dyn Error>> {
    Ok(engine
        .imported_files()?
        .into_iter()
        .filter(|file| file.chat_id == chat_id)
        .collect())
}

fn mark_chat_inaccessible(
    engine: &mut Engine,
    chat_id: i64,
    error: &str,
) -> Result<u64, Box<dyn Error>> {
    let updates = existing_for_chat(engine, chat_id)?
        .into_iter()
        .map(|file| ImportStatusUpdate {
            chat_id: file.chat_id,
            message_id: file.message_id,
            status: ImportStatus::Inaccessible,
            error: Some(error.to_string()),
            file_id: None,
            size: None,
        })
        .collect::<Vec<_>>();
    Ok(engine.update_import_statuses(&updates)?)
}

fn refresh_existing(
    client: &mut impl Transport,
    engine: &mut Engine,
    chat: &ScannedChat,
) -> Result<u64, Box<dyn Error>> {
    let mut updates = Vec::new();
    for file in existing_for_chat(engine, chat.chat_id)? {
        match request(
            client,
            json!({"@type":"getMessage","chat_id":chat.chat_id,"message_id":file.message_id}),
            "import_message",
        )? {
            TdResponse::Ok(response) => {
                if response["@type"] != "message"
                    || response["id"].as_i64() != Some(file.message_id)
                {
                    updates.push(ImportStatusUpdate {
                        chat_id: chat.chat_id,
                        message_id: file.message_id,
                        status: ImportStatus::Missing,
                        error: Some("source_message_without_file".into()),
                        file_id: None,
                        size: None,
                    });
                } else if let Some(extracted) = extract_file(&response, file.message_id) {
                    updates.push(ImportStatusUpdate {
                        chat_id: chat.chat_id,
                        message_id: file.message_id,
                        status: ImportStatus::Available,
                        error: None,
                        file_id: Some(extracted.file_id),
                        size: Some(extracted.size),
                    });
                } else {
                    updates.push(ImportStatusUpdate {
                        chat_id: chat.chat_id,
                        message_id: file.message_id,
                        status: ImportStatus::Missing,
                        error: Some("source_message_without_file".into()),
                        file_id: None,
                        size: None,
                    });
                }
            }
            TdResponse::Error(code) => {
                let (status, error) = match code {
                    404 => (ImportStatus::Missing, "source_message_deleted"),
                    400 | 403 => (ImportStatus::Inaccessible, "source_access_lost"),
                    _ => (ImportStatus::Inaccessible, "source_check_failed"),
                };
                updates.push(ImportStatusUpdate {
                    chat_id: chat.chat_id,
                    message_id: file.message_id,
                    status,
                    error: Some(error.into()),
                    file_id: None,
                    size: None,
                });
            }
        }
    }
    Ok(engine.update_import_statuses(&updates)?)
}

fn inaccessible_report(
    engine: &mut Engine,
    chat_id: i64,
    code: i64,
    error: &str,
) -> Result<Value, Box<dyn Error>> {
    let existing = existing_for_chat(engine, chat_id)?;
    let title = existing
        .first()
        .map(|file| file.source_title.clone())
        .unwrap_or_else(|| format!("Chat {chat_id}"));
    let kind = existing
        .first()
        .map(|file| file.source_kind)
        .unwrap_or(ImportSourceKind::Group);
    let statuses_updated = mark_chat_inaccessible(engine, chat_id, error)?;
    Ok(json!({
        "chat_id": chat_id.to_string(),
        "title": title,
        "source_kind": match kind {
            ImportSourceKind::Saved => "saved",
            ImportSourceKind::Group => "group",
            ImportSourceKind::Channel => "channel",
        },
        "status": "inaccessible",
        "error": error,
        "telegram_code": code,
        "scanned_messages": 0,
        "found_files": 0,
        "inserted": 0,
        "updated": 0,
        "statuses_updated": statuses_updated
    }))
}

fn discover_chats(
    client: &mut impl Transport,
    engine: &mut Engine,
    account_id: i64,
    request_spec: &ImportRequest,
) -> Result<(Vec<ScannedChat>, Vec<Value>), Box<dyn Error>> {
    let mut chats = Vec::new();
    let mut reports = Vec::new();
    let mut seen = BTreeSet::new();
    if !request_spec.chat_ids.is_empty() {
        for chat_id in &request_spec.chat_ids {
            match request(
                client,
                json!({"@type":"getChat","chat_id":chat_id}),
                "import_chat",
            )? {
                TdResponse::Ok(chat) => {
                    if let Some((kind, title)) = classify_chat(&chat, account_id)
                        && seen.insert(*chat_id)
                    {
                        chats.push(ScannedChat {
                            chat_id: *chat_id,
                            title,
                            kind,
                        });
                    }
                }
                TdResponse::Error(code) => {
                    let error = if matches!(code, 400 | 403 | 404) {
                        "source_access_lost"
                    } else {
                        "source_check_failed"
                    };
                    reports.push(inaccessible_report(engine, *chat_id, code, error)?);
                }
            }
        }
        return Ok((chats, reports));
    }
    if request_spec.saved {
        match request(
            client,
            json!({"@type":"createPrivateChat","user_id":account_id,"force":false}),
            "import_saved",
        )? {
            TdResponse::Ok(chat) => {
                if let Some(id) = chat["id"].as_i64()
                    && seen.insert(id)
                {
                    chats.push(ScannedChat {
                        chat_id: id,
                        title: chat["title"]
                            .as_str()
                            .filter(|title| !title.is_empty())
                            .unwrap_or("Saved Messages")
                            .to_string(),
                        kind: ImportSourceKind::Saved,
                    });
                }
            }
            TdResponse::Error(code) => return Err(telegram_error(code)),
        }
    }
    if (request_spec.groups || request_spec.channels)
        && (chats.len() as u32) < request_spec.max_chats
    {
        let _ = request(
            client,
            json!({"@type":"loadChats","chat_list":{"@type":"chatListMain"},"limit":100}),
            "import_load_chats",
        )?;
        let chat_ids = match request(
            client,
            json!({"@type":"getChats","chat_list":{"@type":"chatListMain"},"limit":100}),
            "import_chats",
        )? {
            TdResponse::Ok(response) => {
                response["chat_ids"].as_array().cloned().unwrap_or_default()
            }
            TdResponse::Error(404) => Vec::new(),
            TdResponse::Error(code) => return Err(telegram_error(code)),
        };
        for value in chat_ids {
            if chats.len() as u32 >= request_spec.max_chats {
                break;
            }
            let Some(chat_id) = value.as_i64() else {
                continue;
            };
            if seen.contains(&chat_id) {
                continue;
            }
            match request(
                client,
                json!({"@type":"getChat","chat_id":chat_id}),
                "import_chat",
            )? {
                TdResponse::Ok(chat) => {
                    let Some((kind, title)) = classify_chat(&chat, account_id) else {
                        continue;
                    };
                    let allowed = match kind {
                        ImportSourceKind::Saved => request_spec.saved,
                        ImportSourceKind::Group => request_spec.groups,
                        ImportSourceKind::Channel => request_spec.channels,
                    };
                    if allowed && seen.insert(chat_id) {
                        chats.push(ScannedChat {
                            chat_id,
                            title,
                            kind,
                        });
                    }
                }
                TdResponse::Error(code) => {
                    if matches!(code, 400 | 403 | 404) {
                        reports.push(inaccessible_report(
                            engine,
                            chat_id,
                            code,
                            "source_access_lost",
                        )?);
                    }
                    continue;
                }
            }
        }
    }
    Ok((chats, reports))
}

fn scan_chat(
    client: &mut impl Transport,
    engine: &mut Engine,
    chat: &ScannedChat,
    request_spec: &ImportRequest,
) -> Result<Value, Box<dyn Error>> {
    let statuses_updated = refresh_existing(client, engine, chat)?;
    let mut candidates = Vec::new();
    let mut seen = BTreeSet::new();
    let mut scanned_messages = 0_u32;
    let mut from_message_id = 0_i64;
    let mut chat_error = None;
    while scanned_messages < request_spec.max_messages {
        let limit = (request_spec.max_messages - scanned_messages).min(100);
        let response = match request(
            client,
            json!({"@type":"getChatHistory","chat_id":chat.chat_id,
                "from_message_id":from_message_id,"offset":0,"limit":limit,
                "only_local":false}),
            "import_history",
        )? {
            TdResponse::Ok(response) => response,
            TdResponse::Error(code) => {
                let error = match code {
                    400 | 403 => "source_access_lost",
                    _ => "source_check_failed",
                };
                mark_chat_inaccessible(engine, chat.chat_id, error)?;
                chat_error = Some((code, error));
                break;
            }
        };
        let Some(messages) = response["messages"].as_array() else {
            return Err(message("error.transfer_response").into());
        };
        if messages.is_empty() {
            break;
        }
        let mut next_from = from_message_id;
        for message in messages {
            let Some(id) = message["id"].as_i64().filter(|id| *id > 0) else {
                continue;
            };
            if !seen.insert(id) {
                continue;
            }
            scanned_messages += 1;
            next_from = if next_from == 0 {
                id
            } else {
                next_from.min(id)
            };
            if message["chat_id"].as_i64() != Some(chat.chat_id)
                || !message["sending_state"].is_null()
            {
                continue;
            }
            let Some(extracted) = extract_file(message, id) else {
                continue;
            };
            candidates.push(ImportCandidate {
                source_kind: chat.kind,
                source_title: chat.title.clone(),
                chat_id: chat.chat_id,
                message_id: id,
                file_id: extracted.file_id,
                original_name: extracted.name,
                size: extracted.size,
                source_date: message["date"]
                    .as_i64()
                    .and_then(|date| u64::try_from(date).ok()),
                status: ImportStatus::Available,
                last_error: None,
            });
            if scanned_messages >= request_spec.max_messages {
                break;
            }
        }
        if (messages.len() as u32) < limit || next_from == from_message_id {
            break;
        }
        from_message_id = next_from;
    }
    let summary = engine.import_candidates(&request_spec.destination, &candidates)?;
    let (status, error_code, error) = match chat_error {
        Some((code, error)) => ("inaccessible", Some(code), Some(error)),
        None => ("ok", None, None),
    };
    Ok(json!({
        "chat_id": chat.chat_id.to_string(),
        "title": chat.title,
        "source_kind": match chat.kind {
            ImportSourceKind::Saved => "saved",
            ImportSourceKind::Group => "group",
            ImportSourceKind::Channel => "channel",
        },
        "status": status,
        "error": error,
        "telegram_code": error_code,
        "scanned_messages": scanned_messages,
        "found_files": candidates.len(),
        "inserted": summary.inserted,
        "updated": summary.updated,
        "statuses_updated": statuses_updated
    }))
}

fn scan_with(
    client: &mut impl Transport,
    engine: &mut Engine,
    account_id: i64,
    request_spec: &ImportRequest,
) -> Result<Value, Box<dyn Error>> {
    let (chats, mut reports) = discover_chats(client, engine, account_id, request_spec)?;
    let mut inserted = 0_u64;
    let mut updated = 0_u64;
    let mut statuses_updated = reports
        .iter()
        .map(|report| report["statuses_updated"].as_u64().unwrap_or_default())
        .sum::<u64>();
    for chat in &chats {
        let report = scan_chat(client, engine, chat, request_spec)?;
        inserted += report["inserted"].as_u64().unwrap_or_default();
        updated += report["updated"].as_u64().unwrap_or_default();
        statuses_updated += report["statuses_updated"].as_u64().unwrap_or_default();
        reports.push(report);
    }
    Ok(json!({
        "status": "scanned",
        "account_id": account_id.to_string(),
        "destination": request_spec.destination,
        "chats": reports,
        "inserted": inserted,
        "updated": updated,
        "statuses_updated": statuses_updated,
        "remote_mutations_performed": false
    }))
}

fn record_status(root: &Path, imported: &ImportedFile, status: ImportStatus, error: &str) {
    if let Ok(mut engine) = Engine::open(root) {
        let _ = engine.update_import_statuses(&[ImportStatusUpdate {
            chat_id: imported.chat_id,
            message_id: imported.message_id,
            status,
            error: Some(error.to_string()),
            file_id: None,
            size: None,
        }]);
    }
}

fn copy_and_hash(source: &Path, output: &mut File) -> Result<(u64, String), Box<dyn Error>> {
    let mut input = File::open(source)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0_u8; 1024 * 1024];
    let mut size = 0_u64;
    loop {
        let count = input.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        output.write_all(&buffer[..count])?;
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

fn message_file(message: &Value, message_id: i64) -> Result<Option<ExtractedFile>, Box<dyn Error>> {
    if message["@type"] != "message" || message["id"].as_i64() != Some(message_id) {
        return Err(message_error("error.transfer_response"));
    }
    Ok(extract_file(message, message_id))
}

fn message_error(key: &'static str) -> Box<dyn Error> {
    message(key).into()
}

fn failure_for_code(root: &Path, imported: &ImportedFile, code: i64) -> Box<dyn Error> {
    match code {
        404 => {
            record_status(
                root,
                imported,
                ImportStatus::Missing,
                "source_message_deleted",
            );
            message_error("error.import_missing")
        }
        400 | 403 => {
            record_status(
                root,
                imported,
                ImportStatus::Inaccessible,
                "source_access_lost",
            );
            message_error("error.import_inaccessible")
        }
        _ => telegram_error(code),
    }
}

/// Download the content of an imported reference and verify its integrity.
///
/// The source message is checked first so deleted messages and lost access are
/// reflected in the import status. If TDLib rejects a file reference, the
/// message is fetched once more to refresh the file identifier before retrying.
pub fn download_imported(
    library: &Path,
    root: &Path,
    id: i64,
    destination: &Path,
    locale: Locale,
) -> Result<Value, Box<dyn Error>> {
    if id <= 0 {
        return Err(message("error.transfer_input").into());
    }
    if destination.exists() {
        return Err(message("error.conflict").into());
    }
    with_session(library, root, false, locale, |client, _| {
        download_imported_with(client, root, id, destination)
    })
}

fn download_imported_with(
    client: &mut impl Transport,
    root: &Path,
    id: i64,
    destination: &Path,
) -> Result<Value, Box<dyn Error>> {
    let imported = {
        let engine = Engine::open(root)?;
        engine.imported_file(id)?
    };
    if destination.exists() {
        return Err(message("error.conflict").into());
    }
    let response_message = match request(
        client,
        json!({"@type":"getMessage","chat_id":imported.chat_id,"message_id":imported.message_id}),
        "import_download_message",
    )? {
        TdResponse::Ok(message) => message,
        TdResponse::Error(code) => return Err(failure_for_code(root, &imported, code)),
    };
    let mut extracted = match message_file(&response_message, imported.message_id)? {
        Some(extracted) => extracted,
        None => {
            record_status(
                root,
                &imported,
                ImportStatus::Missing,
                "source_message_without_file",
            );
            return Err(message_error("error.import_missing"));
        }
    };
    let mut downloaded = None;
    for attempt in 0..2 {
        match request(
            client,
            json!({"@type":"downloadFile","file_id":extracted.file_id,"priority":32,
                "offset":0,"limit":0,"synchronous":true}),
            "import_download_file",
        )? {
            TdResponse::Ok(response) => {
                downloaded = Some(response);
                break;
            }
            TdResponse::Error(code) if attempt == 0 && matches!(code, 400 | 403 | 404) => {
                match request(
                    client,
                    json!({"@type":"getMessage","chat_id":imported.chat_id,
                        "message_id":imported.message_id}),
                    "import_download_refresh",
                )? {
                    TdResponse::Ok(message) => {
                        extracted = match message_file(&message, imported.message_id)? {
                            Some(extracted) => extracted,
                            None => {
                                record_status(
                                    root,
                                    &imported,
                                    ImportStatus::Missing,
                                    "source_message_without_file",
                                );
                                return Err(message_error("error.import_missing"));
                            }
                        };
                    }
                    TdResponse::Error(code) => {
                        return Err(failure_for_code(root, &imported, code));
                    }
                }
            }
            TdResponse::Error(code) => {
                return Err(failure_for_code(root, &imported, code));
            }
        }
    }
    let downloaded = downloaded.ok_or_else(|| message_error("error.transfer_response"))?;
    if downloaded["@type"] != "file"
        || downloaded["id"].as_i64() != Some(extracted.file_id)
        || downloaded["local"]["is_downloading_completed"] != true
    {
        return Err(message_error("error.transfer_response"));
    }
    let remote_path = downloaded["local"]["path"]
        .as_str()
        .ok_or_else(|| message_error("error.transfer_response"))?;
    let downloaded_size = downloaded["size"]
        .as_u64()
        .ok_or_else(|| message_error("error.transfer_response"))?;
    if extracted.size > 0 && downloaded_size != extracted.size {
        return Err(message_error("error.integrity"));
    }
    let parent = destination
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let mut output = tempfile::NamedTempFile::new_in(parent)?;
    let (size, actual) = copy_and_hash(Path::new(remote_path), output.as_file_mut())?;
    if size != downloaded_size {
        return Err(message_error("error.integrity"));
    }
    if let Some(expected) = imported.content_sha256.as_deref()
        && !expected.eq_ignore_ascii_case(&actual)
    {
        return Err(message_error("error.integrity"));
    }
    output.as_file().sync_all()?;
    if destination.exists() {
        return Err(message("error.conflict").into());
    }
    match output.persist_noclobber(destination) {
        Ok(_) => {}
        Err(error) if error.error.kind() == std::io::ErrorKind::AlreadyExists => {
            return Err(message("error.conflict").into());
        }
        Err(error) => return Err(error.error.into()),
    }
    let digest_recorded = Engine::open(root)
        .and_then(|mut engine| engine.record_import_download(imported.id, &actual, size))
        .is_ok();
    Ok(json!({
        "status": "verified",
        "import_id": imported.id,
        "chat_id": imported.chat_id.to_string(),
        "message_id": imported.message_id.to_string(),
        "file_id": extracted.file_id.to_string(),
        "mapped_path": imported.mapped_path,
        "original_name": imported.original_name,
        "size": size,
        "sha256": actual,
        "destination": destination,
        "digest_recorded": digest_recorded
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{collections::VecDeque, fs};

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
            self.events
                .pop_front()
                .map(Some)
                .ok_or_else(|| "script exhausted".into())
        }
    }

    fn request_spec() -> ImportRequest {
        ImportRequest {
            chat_ids: Vec::new(),
            saved: true,
            groups: true,
            channels: true,
            destination: "/Imported".into(),
            max_chats: 20,
            max_messages: 200,
        }
    }

    #[test]
    fn scan_imports_files_and_reports_saved_chat_without_remote_mutations()
    -> Result<(), Box<dyn Error>> {
        let directory = tempfile::tempdir()?;
        let root = directory.path().join("repository");
        let mut engine = Engine::open(&root)?;
        let mut client = Script {
            events: [
                json!({"@type":"chat","@extra":"import_saved","id":42,"title":"Saved Messages","type":{"@type":"chatTypePrivate"}}),
                json!({"@type":"ok","@extra":"import_load_chats"}),
                json!({"@type":"chats","@extra":"import_chats","chat_ids":[42,-100,-200]}),
                json!({"@type":"chat","@extra":"import_chat","id":-100,"title":"Team","type":{"@type":"chatTypeSupergroup","is_channel":false}}),
                json!({"@type":"chat","@extra":"import_chat","id":-200,"title":"News","type":{"@type":"chatTypeSupergroup","is_channel":true}}),
                json!({"@type":"messages","@extra":"import_history","messages":[
                    {"id":10,"chat_id":42,"date":1760000000,"sending_state":null,
                     "content":{"@type":"messageDocument","document":{"file_name":"cafe\u{301}.txt","document":{"id":100,"size":5}}}},
                    {"id":9,"chat_id":42,"sending_state":null,"content":{"@type":"messageText","text":{"text":"note"}}}
                ]}),
                json!({"@type":"messages","@extra":"import_history","messages":[
                    {"id":20,"chat_id":-100,"date":1760000100,"sending_state":null,
                     "content":{"@type":"messageVideo","video":{"file_name":"clip.mp4","video":{"id":101,"size":2048}}}}
                ]}),
                json!({"@type":"messages","@extra":"import_history","messages":[
                    {"id":30,"chat_id":-200,"sending_state":null,
                     "content":{"@type":"messageAudio","audio":{"audio":{"id":102,"size":77}}}}
                ]}),
            ]
            .into(),
            requests: Vec::new(),
        };
        let report = scan_with(&mut client, &mut engine, 42, &request_spec())?;
        assert_eq!(report["remote_mutations_performed"], false);
        assert_eq!(report["inserted"], 3);
        let chats = report["chats"].as_array().ok_or("chats")?;
        assert_eq!(chats.len(), 3);
        let imported = engine.imported_files()?;
        assert_eq!(imported.len(), 3);
        assert!(imported.iter().any(|file| file.mapped_path
            == "/Imported/Saved Messages/café.txt"
            && file.source_kind == ImportSourceKind::Saved));
        assert!(
            imported
                .iter()
                .any(|file| file.mapped_path == "/Imported/Team/clip.mp4"
                    && file.source_kind == ImportSourceKind::Group)
        );
        assert!(
            imported
                .iter()
                .any(|file| file.mapped_path == "/Imported/News/audio-30.mp3"
                    && file.source_kind == ImportSourceKind::Channel)
        );
        assert!(client.requests.iter().all(|request| !matches!(
            request["@type"].as_str(),
            Some("sendMessage" | "deleteMessages" | "forwardMessages")
        )));
        Ok(())
    }

    #[test]
    fn rescan_marks_deleted_and_inaccessible_sources_and_can_restore_available()
    -> Result<(), Box<dyn Error>> {
        let directory = tempfile::tempdir()?;
        let root = directory.path().join("repository");
        let mut engine = Engine::open(&root)?;
        let mut spec = request_spec();
        spec.chat_ids = vec![-100, -200];
        // Seed existing references through a successful scan.
        let mut client = Script {
            events: [
                json!({"@type":"chat","@extra":"import_chat","id":-100,"title":"Team","type":{"@type":"chatTypeSupergroup","is_channel":false}}),
                json!({"@type":"chat","@extra":"import_chat","id":-200,"title":"News","type":{"@type":"chatTypeSupergroup","is_channel":true}}),
                json!({"@type":"messages","@extra":"import_history","messages":[
                    {"id":10,"chat_id":-100,"sending_state":null,"content":{"@type":"messageDocument","document":{"file_name":"a.txt","document":{"id":1,"size":3}}}},
                    {"id":11,"chat_id":-100,"sending_state":null,"content":{"@type":"messageDocument","document":{"file_name":"b.txt","document":{"id":2,"size":4}}}}
                ]}),
                json!({"@type":"messages","@extra":"import_history","messages":[
                    {"id":20,"chat_id":-200,"sending_state":null,"content":{"@type":"messageDocument","document":{"file_name":"c.txt","document":{"id":3,"size":5}}}}
                ]}),
            ]
            .into(),
            requests: Vec::new(),
        };
        let first = scan_with(&mut client, &mut engine, 42, &spec)?;
        assert_eq!(first["inserted"], 3);

        // Rescan: one message deleted (404), one still available, one chat
        // inaccessible through getMessage (403) and history error (403).
        let mut client = Script {
            events: [
                json!({"@type":"chat","@extra":"import_chat","id":-100,"title":"Team","type":{"@type":"chatTypeSupergroup","is_channel":false}}),
                json!({"@type":"chat","@extra":"import_chat","id":-200,"title":"News","type":{"@type":"chatTypeSupergroup","is_channel":true}}),
                json!({"@type":"error","@extra":"import_message","code":404,"message":"message not found"}),
                json!({"@type":"message","@extra":"import_message","id":11,"chat_id":-100,"sending_state":null,"content":{"@type":"messageDocument","document":{"file_name":"b.txt","document":{"id":2,"size":4}}}}),
                json!({"@type":"messages","@extra":"import_history","messages":[
                    {"id":11,"chat_id":-100,"sending_state":null,"content":{"@type":"messageDocument","document":{"file_name":"b.txt","document":{"id":2,"size":4}}}}
                ]}),
                json!({"@type":"error","@extra":"import_message","code":403,"message":"forbidden"}),
                json!({"@type":"error","@extra":"import_history","code":403,"message":"forbidden"}),
            ]
            .into(),
            requests: Vec::new(),
        };
        let second = scan_with(&mut client, &mut engine, 42, &spec)?;
        let chats = second["chats"].as_array().ok_or("chats")?;
        assert_eq!(chats[0]["status"], "ok");
        assert_eq!(chats[1]["status"], "inaccessible");
        let imported = engine.imported_files()?;
        let a = imported
            .iter()
            .find(|file| file.original_name == "a.txt")
            .ok_or("missing a")?;
        assert_eq!(a.status, ImportStatus::Missing);
        assert_eq!(a.last_error.as_deref(), Some("source_message_deleted"));
        let b = imported
            .iter()
            .find(|file| file.original_name == "b.txt")
            .ok_or("missing b")?;
        assert_eq!(b.status, ImportStatus::Available);
        let c = imported
            .iter()
            .find(|file| file.original_name == "c.txt")
            .ok_or("missing c")?;
        assert_eq!(c.status, ImportStatus::Inaccessible);
        assert_eq!(c.last_error.as_deref(), Some("source_access_lost"));

        // An explicit chat that can no longer be opened still updates existing
        // references for that chat instead of leaving stale availability.
        let mut explicit = spec.clone();
        explicit.chat_ids = vec![-200];
        let mut client = Script {
            events: [
                json!({"@type":"error","@extra":"import_chat","code":403,"message":"forbidden"}),
            ]
            .into(),
            requests: Vec::new(),
        };
        let report = scan_with(&mut client, &mut engine, 42, &explicit)?;
        assert_eq!(report["chats"][0]["status"], "inaccessible");
        assert_eq!(report["chats"][0]["error"], "source_access_lost");
        assert_eq!(report["statuses_updated"], 1);
        let imported = engine.imported_files()?;
        let c = imported
            .iter()
            .find(|file| file.original_name == "c.txt")
            .ok_or("missing c after explicit scan")?;
        assert_eq!(c.status, ImportStatus::Inaccessible);
        Ok(())
    }

    #[test]
    fn invalid_requests_are_rejected_before_network_use() {
        let mut spec = request_spec();
        spec.destination = "relative".into();
        assert!(validate_request(&spec).is_err());
        let mut spec = request_spec();
        spec.max_messages = 0;
        assert!(validate_request(&spec).is_err());
        let mut spec = request_spec();
        spec.saved = false;
        spec.groups = false;
        spec.channels = false;
        assert!(validate_request(&spec).is_err());
    }

    fn digest_hex(bytes: &[u8]) -> String {
        Sha256::digest(bytes)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }

    fn seed_import(root: &Path) -> Result<(), Box<dyn Error>> {
        let mut engine = Engine::open(root)?;
        engine.import_candidates(
            "/Imported",
            &[ImportCandidate {
                source_kind: ImportSourceKind::Saved,
                source_title: "Saved Messages".into(),
                chat_id: 42,
                message_id: 10,
                file_id: 100,
                original_name: "file.txt".into(),
                size: 5,
                source_date: None,
                status: ImportStatus::Available,
                last_error: None,
            }],
        )?;
        Ok(())
    }

    #[test]
    fn download_imported_verifies_digest_and_records_download() -> Result<(), Box<dyn Error>> {
        let directory = tempfile::tempdir()?;
        let root = directory.path().join("repository");
        let remote = directory.path().join("cached.bin");
        fs::write(&remote, b"hello")?;
        let destination = directory.path().join("out.bin");
        seed_import(&root)?;
        let mut client = Script {
            events: [
                json!({"@type":"message","@extra":"import_download_message","id":10,"chat_id":42,
                    "content":{"@type":"messageDocument","document":{"file_name":"file.txt",
                        "document":{"id":100,"size":5}}}}),
                json!({"@type":"file","@extra":"import_download_file","id":100,"size":5,
                    "local":{"is_downloading_completed":true,"path":remote}}),
            ]
            .into(),
            requests: Vec::new(),
        };
        let report = download_imported_with(&mut client, &root, 1, &destination)?;
        let expected = digest_hex(b"hello");
        assert_eq!(report["status"], "verified");
        assert_eq!(report["size"], 5);
        assert_eq!(report["sha256"], expected);
        assert_eq!(report["digest_recorded"], true);
        assert_eq!(fs::read(&destination)?, b"hello");
        let engine = Engine::open(&root)?;
        let imported = engine.imported_file(1)?;
        assert_eq!(imported.content_sha256.as_deref(), Some(expected.as_str()));
        assert!(imported.downloaded_at.is_some());
        assert_eq!(imported.status, ImportStatus::Available);
        Ok(())
    }

    #[test]
    fn expired_file_reference_refreshes_message_and_retries_once() -> Result<(), Box<dyn Error>> {
        let directory = tempfile::tempdir()?;
        let root = directory.path().join("repository");
        let remote = directory.path().join("cached.bin");
        fs::write(&remote, b"hello")?;
        let destination = directory.path().join("out.bin");
        seed_import(&root)?;
        let mut client = Script {
            events: [
                json!({"@type":"message","@extra":"import_download_message","id":10,"chat_id":42,
                    "content":{"@type":"messageDocument","document":{"file_name":"file.txt",
                        "document":{"id":100,"size":5}}}}),
                json!({"@type":"error","@extra":"import_download_file","code":400,"message":"FILE_REFERENCE_EXPIRED"}),
                json!({"@type":"message","@extra":"import_download_refresh","id":10,"chat_id":42,
                    "content":{"@type":"messageDocument","document":{"file_name":"file.txt",
                        "document":{"id":101,"size":5}}}}),
                json!({"@type":"file","@extra":"import_download_file","id":101,"size":5,
                    "local":{"is_downloading_completed":true,"path":remote}}),
            ]
            .into(),
            requests: Vec::new(),
        };
        let report = download_imported_with(&mut client, &root, 1, &destination)?;
        assert_eq!(report["file_id"], "101");
        assert_eq!(fs::read(&destination)?, b"hello");
        assert_eq!(
            client
                .requests
                .iter()
                .filter(|request| request["@type"] == "downloadFile")
                .count(),
            2
        );
        Ok(())
    }

    #[test]
    fn deleted_or_inaccessible_imported_sources_update_status_and_fail_cleanly()
    -> Result<(), Box<dyn Error>> {
        let directory = tempfile::tempdir()?;
        let root = directory.path().join("repository");
        seed_import(&root)?;
        let destination = directory.path().join("out.bin");
        let mut client = Script {
            events: [
                json!({"@type":"error","@extra":"import_download_message","code":404,"message":"message not found"}),
            ]
            .into(),
            requests: Vec::new(),
        };
        let error = download_imported_with(&mut client, &root, 1, &destination)
            .err()
            .ok_or("expected missing failure")?;
        assert_eq!(
            Locale::En.error_json(error.as_ref())["code"],
            "error.import_missing"
        );
        assert!(!destination.exists());
        {
            let engine = Engine::open(&root)?;
            let imported = engine.imported_file(1)?;
            assert_eq!(imported.status, ImportStatus::Missing);
            assert_eq!(
                imported.last_error.as_deref(),
                Some("source_message_deleted")
            );
        }

        // Make the reference available again, then lose access on download.
        let mut client = Script {
            events: [
                json!({"@type":"message","@extra":"import_download_message","id":10,"chat_id":42,
                    "content":{"@type":"messageDocument","document":{"file_name":"file.txt",
                        "document":{"id":100,"size":5}}}}),
                json!({"@type":"error","@extra":"import_download_file","code":403,"message":"forbidden"}),
                json!({"@type":"error","@extra":"import_download_refresh","code":403,"message":"forbidden"}),
            ]
            .into(),
            requests: Vec::new(),
        };
        let error = download_imported_with(&mut client, &root, 1, &destination)
            .err()
            .ok_or("expected inaccessible failure")?;
        assert_eq!(
            Locale::En.error_json(error.as_ref())["code"],
            "error.import_inaccessible"
        );
        let engine = Engine::open(&root)?;
        let imported = engine.imported_file(1)?;
        assert_eq!(imported.status, ImportStatus::Inaccessible);
        assert_eq!(imported.last_error.as_deref(), Some("source_access_lost"));
        Ok(())
    }

    #[test]
    fn downloaded_content_must_match_previous_digest_and_never_overwrites()
    -> Result<(), Box<dyn Error>> {
        let directory = tempfile::tempdir()?;
        let root = directory.path().join("repository");
        let remote = directory.path().join("cached.bin");
        fs::write(&remote, b"hello")?;
        seed_import(&root)?;
        {
            let mut engine = Engine::open(&root)?;
            engine.record_import_download(1, &"0".repeat(64), 5)?;
        }
        let destination = directory.path().join("out.bin");
        let mut client = Script {
            events: [
                json!({"@type":"message","@extra":"import_download_message","id":10,"chat_id":42,
                    "content":{"@type":"messageDocument","document":{"file_name":"file.txt",
                        "document":{"id":100,"size":5}}}}),
                json!({"@type":"file","@extra":"import_download_file","id":100,"size":5,
                    "local":{"is_downloading_completed":true,"path":remote}}),
            ]
            .into(),
            requests: Vec::new(),
        };
        let error = download_imported_with(&mut client, &root, 1, &destination)
            .err()
            .ok_or("expected digest failure")?;
        assert_eq!(
            Locale::En.error_json(error.as_ref())["code"],
            "error.integrity"
        );
        assert!(!destination.exists());

        // Existing destination is rejected before any request is sent.
        fs::write(&destination, b"existing")?;
        let mut client = Script {
            events: VecDeque::new(),
            requests: Vec::new(),
        };
        let error = download_imported_with(&mut client, &root, 1, &destination)
            .err()
            .ok_or("expected conflict")?;
        assert_eq!(
            Locale::En.error_json(error.as_ref())["code"],
            "error.conflict"
        );
        assert_eq!(fs::read(&destination)?, b"existing");
        Ok(())
    }
}
