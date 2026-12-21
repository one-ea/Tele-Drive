use std::{
    collections::BTreeSet,
    error::Error,
    fs::{self, File, OpenOptions},
    io::Read,
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::{Transport, replace_receipt, with_session};
use crate::i18n::{Locale, message};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ReceiptStatus {
    Preparing,
    Prepared,
    Pending,
    Retrying,
    Uploaded,
    WaitingRetry,
    Unresolved,
}

impl ReceiptStatus {
    fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "preparing" => Self::Preparing,
            "prepared" => Self::Prepared,
            "pending" => Self::Pending,
            "retrying" => Self::Retrying,
            "uploaded" => Self::Uploaded,
            "waiting_retry" => Self::WaitingRetry,
            "unresolved" => Self::Unresolved,
            _ => return None,
        })
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Preparing => "preparing",
            Self::Prepared => "prepared",
            Self::Pending => "pending",
            Self::Retrying => "retrying",
            Self::Uploaded => "uploaded",
            Self::WaitingRetry => "waiting_retry",
            Self::Unresolved => "unresolved",
        }
    }

    fn allows(self, next: Self) -> bool {
        self == next
            || matches!(
                (self, next),
                (Self::Preparing, Self::Prepared)
                    | (Self::Prepared, Self::Pending)
                    | (
                        Self::Pending,
                        Self::Retrying | Self::Uploaded | Self::WaitingRetry | Self::Unresolved
                    )
                    | (
                        Self::Retrying,
                        Self::Pending | Self::Uploaded | Self::WaitingRetry | Self::Unresolved
                    )
                    | (
                        Self::WaitingRetry,
                        Self::Pending | Self::Retrying | Self::Uploaded | Self::Unresolved
                    )
                    | (
                        Self::Unresolved,
                        Self::Pending | Self::Retrying | Self::Uploaded | Self::WaitingRetry
                    )
                    | (Self::Uploaded, Self::Unresolved)
            )
    }
}

pub(super) fn set_status(receipt: &mut Value, next: ReceiptStatus) -> Result<(), Box<dyn Error>> {
    let current = receipt["status"]
        .as_str()
        .and_then(ReceiptStatus::parse)
        .ok_or_else(|| message("error.receipt_transition"))?;
    if !current.allows(next) {
        return Err(message("error.receipt_transition").into());
    }
    receipt["status"] = next.as_str().into();
    Ok(())
}

pub(in crate::telegram) fn operation_id(path: &Path) -> Result<String, Box<dyn Error>> {
    // The staged file has a randomized, exclusively created name. Include time
    // and process identity so separate submissions of identical bytes differ.
    let mut hash = Sha256::new();
    hash.update(path.as_os_str().as_encoded_bytes());
    hash.update(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)?
            .as_nanos()
            .to_le_bytes(),
    );
    hash.update(std::process::id().to_le_bytes());
    let mut result = String::with_capacity(64);
    for byte in hash.finalize() {
        use std::fmt::Write;
        write!(&mut result, "{byte:02x}")?;
    }
    Ok(result)
}

fn identifier(value: &Value, field: &str) -> Result<i64, Box<dyn Error>> {
    value[field]
        .as_str()
        .and_then(|value| value.parse().ok())
        .filter(|value| *value != 0)
        .ok_or_else(|| message("error.receipt").into())
}

pub(super) fn caption(receipt: &Value) -> Result<String, Box<dyn Error>> {
    let operation = receipt["operation_id"]
        .as_str()
        .filter(|value| value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit()));
    let sha = receipt["sha256"]
        .as_str()
        .filter(|value| value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit()));
    let (Some(operation), Some(sha), Some(size)) = (operation, sha, receipt["size"].as_u64())
    else {
        return Err(message("error.receipt").into());
    };
    let mut caption =
        format!("Tele-Drive verification v2\noperation {operation}\nsha256 {sha}\nbytes {size}");
    if receipt["content_kind"] == "tele-drive-catalogue-v1" {
        caption.push_str("\nkind tele-drive-catalogue-v1");
    } else if receipt["content_kind"] == "tele-drive-sync-snapshot-v1" {
        caption.push_str("\nkind tele-drive-sync-snapshot-v1");
    }
    Ok(caption)
}

pub(super) fn load(path: &Path) -> Result<Value, Box<dyn Error>> {
    let mut bytes = Vec::new();
    File::open(path)?.take(65_537).read_to_end(&mut bytes)?;
    if bytes.len() > 65_536 {
        return Err(message("error.receipt").into());
    }
    let receipt: Value = serde_json::from_slice(&bytes).map_err(|_| message("error.receipt"))?;
    if receipt["version"] != 2 {
        return Err(message("error.receipt").into());
    }
    identifier(&receipt, "chat_id")?;
    topic_id(&receipt)?;
    if receipt["status"] == "preparing" {
        return Ok(receipt);
    }
    if receipt["status"]
        .as_str()
        .and_then(ReceiptStatus::parse)
        .is_none()
    {
        return Err(message("error.receipt").into());
    }
    caption(&receipt)?;
    Ok(receipt)
}

pub fn reconcile(
    library: &Path,
    root: &Path,
    receipt_path: &Path,
    max_pages: u32,
    retry_failed: bool,
    resume_prepared: bool,
    locale: Locale,
) -> Result<Value, Box<dyn Error>> {
    let _lock = lock_receipt(receipt_path)?;
    let mut receipt = load(receipt_path)?;
    if !(1..=100).contains(&max_pages) {
        return Err(message("error.receipt").into());
    }
    // This checkpoint is committed before entering a session or sending.
    // Missing account identity here cannot be evidence of a submitted message.
    if matches!(receipt["status"].as_str(), Some("preparing" | "prepared")) {
        if receipt["status"] == "preparing" {
            receipt["action"] = "preparation_incomplete_source_required".into();
            receipt["staging_valid"] = Value::Null;
        } else if let Some(staging) = receipt_staging_path(root, &receipt) {
            if let Some(staging) =
                owned_staging_path(root, &staging).or_else(|| direct_source_path(&receipt))
            {
                let mut staged = File::open(staging)?;
                let (size, sha256) = super::digest(&mut staged)?;
                if Some(size) != receipt["size"].as_u64()
                    || receipt["sha256"].as_str() != Some(sha256.as_str())
                {
                    receipt["action"] = "retained_staging_integrity_failed".into();
                    receipt["staging_valid"] = false.into();
                } else {
                    receipt["action"] = "retain_staging_not_submitted".into();
                    receipt["staging_valid"] = true.into();
                }
            } else {
                receipt["action"] = "staging_path_invalid_or_missing".into();
                receipt["staging_valid"] = false.into();
            }
        } else {
            receipt["action"] = "staging_missing_source_required".into();
            receipt["staging_valid"] = false.into();
        }
        if receipt["status"] == ReceiptStatus::Prepared.as_str()
            && resume_prepared
            && receipt["staging_valid"] == true
        {
            let chat = identifier(&receipt, "chat_id")?;
            let direct = receipt["upload_mode"] == "direct";
            let staging = if direct {
                direct_source_path(&receipt)
            } else {
                receipt["staging_path"]
                    .as_str()
                    .map(Path::new)
                    .and_then(|path| owned_staging_path(root, path))
            }
            .ok_or_else(|| message("error.upload_staging"))?;
            let result = with_session(library, root, false, locale, |client, account| {
                super::send_staged(
                    client,
                    &account,
                    chat,
                    &staging,
                    receipt_path,
                    &mut receipt,
                    locale,
                )
            });
            if result.is_ok() && !direct {
                fs::remove_file(staging)?;
            }
            return result;
        }
        replace_receipt(receipt_path, &receipt)?;
        return Ok(receipt);
    }
    identifier(&receipt, "account_id")?;
    with_session(library, root, false, locale, |client, account| {
        let account_id = account["user_id"]
            .as_i64()
            .ok_or_else(|| message("error.account_response"))?;
        if identifier(&receipt, "account_id")? != account_id {
            return Err(message("error.receipt_account").into());
        }
        reconcile_with(
            client,
            &mut receipt,
            receipt_path,
            max_pages,
            retry_failed,
            locale,
        )
    })
}

fn direct_source_path(receipt: &Value) -> Option<std::path::PathBuf> {
    if receipt["upload_mode"] != "direct" {
        return None;
    }
    let source = Path::new(receipt["source_path"].as_str()?);
    let staging = Path::new(receipt["staging_path"].as_str()?);
    let metadata = fs::symlink_metadata(source).ok()?;
    if !metadata.file_type().is_file() {
        return None;
    }
    let source = source.canonicalize().ok()?;
    let staging = staging.canonicalize().ok()?;
    (source == staging).then_some(source)
}

fn receipt_staging_path(root: &Path, receipt: &Value) -> Option<std::path::PathBuf> {
    if receipt["upload_mode"] == "direct" {
        return direct_source_path(receipt);
    }
    receipt["staging_path"]
        .as_str()
        .map(Path::new)
        .and_then(|path| owned_staging_path(root, path))
}

fn owned_staging_path(root: &Path, path: &Path) -> Option<std::path::PathBuf> {
    let staging_root = root.join("telegram/staging").canonicalize().ok()?;
    let metadata = fs::symlink_metadata(path).ok()?;
    if !metadata.file_type().is_file() {
        return None;
    }
    let path = path.canonicalize().ok()?;
    path.starts_with(staging_root).then_some(path)
}

pub(in crate::telegram) fn lock_receipt(path: &Path) -> Result<File, Box<dyn Error>> {
    let mut name = path.as_os_str().to_os_string();
    name.push(".lock");
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(Path::new(&name))?;
    file.try_lock().map_err(|_| message("error.receipt_busy"))?;
    Ok(file)
}

pub(super) fn topic_id(receipt: &Value) -> Result<Option<i32>, Box<dyn Error>> {
    let Some(value) = receipt.get("forum_topic_id") else {
        return Ok(None);
    };
    let id = value
        .as_str()
        .and_then(|v| v.parse::<i32>().ok())
        .filter(|id| *id > 0)
        .ok_or_else(|| message("error.receipt"))?;
    if receipt["topic_name"].as_str().is_none_or(str::is_empty) {
        return Err(message("error.receipt").into());
    }
    identifier(receipt, "account_id")?;
    Ok(Some(id))
}

pub(super) fn matches_receipt(candidate: &Value, receipt: &Value) -> bool {
    let topic_matches = match topic_id(receipt) {
        Ok(Some(id)) => {
            candidate["topic_id"]["@type"] == "messageTopicForum"
                && candidate["topic_id"]["forum_topic_id"] == id
        }
        Ok(None) => true,
        Err(_) => false,
    };
    candidate["@type"] == "message"
        && topic_matches
        && candidate["chat_id"].as_i64() == identifier(receipt, "chat_id").ok()
        && candidate["is_outgoing"] == true
        && candidate["sender_id"]["@type"] == "messageSenderUser"
        && candidate["sender_id"]["user_id"].as_i64() == identifier(receipt, "account_id").ok()
        && candidate["content"]["@type"] == "messageDocument"
        && candidate["content"]["caption"]["text"].as_str() == caption(receipt).ok().as_deref()
        && candidate["content"]["document"]["document"]["size"] == receipt["size"]
}

fn query(
    client: &mut impl Transport,
    mut request: Value,
    tag: &str,
    deferred: &mut std::collections::VecDeque<Value>,
    locale: Locale,
) -> Result<Value, Box<dyn Error>> {
    // Keep 404 distinct from transport failures. A missing temporary message
    // does not establish that its final remote message was never published.
    request["@extra"] = tag.into();
    client.send(&request)?;
    let deadline = std::time::Instant::now() + super::DEADLINE;
    while std::time::Instant::now() < deadline {
        let Some(response) = client.receive(0.25)? else {
            continue;
        };
        if let Some(state) = super::super::connection_state(&response) {
            eprintln!("{}", locale.text(state));
        }
        if response["@extra"] != tag {
            if matches!(
                response["@type"].as_str(),
                Some("updateMessageSendSucceeded" | "updateMessageSendFailed")
            ) {
                if deferred.len() >= 256 {
                    return Err(message("error.transfer_response").into());
                }
                deferred.push_back(response);
            }
            continue;
        }
        if response["@type"] == "error" && response["code"] != 404 {
            return Err(message("error.telegram_request")
                .with_code(response["code"].as_i64().unwrap_or_default())
                .into());
        }
        return Ok(response);
    }
    Err(message("error.transfer_timeout").into())
}

pub(super) fn reconcile_with(
    client: &mut impl Transport,
    receipt: &mut Value,
    path: &Path,
    max_pages: u32,
    retry_failed: bool,
    locale: Locale,
) -> Result<Value, Box<dyn Error>> {
    let chat = identifier(receipt, "chat_id")?;
    let mut deferred = std::collections::VecDeque::new();
    let mut found = None;
    for field in ["message_id", "temporary_message_id"] {
        if let Ok(id) = identifier(receipt, field) {
            let candidate = query(
                client,
                json!({"@type":"getMessage","chat_id":chat,"message_id":id}),
                "reconcile_message",
                &mut deferred,
                locale,
            )?;
            if candidate["@type"] == "error" && candidate["code"] == 404 {
                continue;
            }
            if !matches_receipt(&candidate, receipt) {
                return Err(message("error.receipt_mismatch").into());
            }
            found = Some(candidate);
            break;
        }
    }
    if found.is_none() {
        let mut from = 0;
        let mut seen = BTreeSet::new();
        let mut matches = Vec::new();
        let mut exhausted = false;
        for page in 0..max_pages {
            let request = if let Some(topic) = topic_id(receipt)? {
                json!({"@type":"getForumTopicHistory","chat_id":chat,"forum_topic_id":topic,"from_message_id":from,"offset":0,"limit":100})
            } else {
                json!({"@type":"getChatHistory","chat_id":chat,"from_message_id":from,"offset":0,"limit":100,"only_local":false})
            };
            let response = query(client, request, "reconcile_history", &mut deferred, locale)?;
            let messages = response["messages"]
                .as_array()
                .filter(|_| response["@type"] == "messages")
                .ok_or_else(|| message("error.transfer_response"))?;
            if messages.is_empty() {
                exhausted = true;
                break;
            }
            let mut next = from;
            let mut progressed = false;
            for candidate in messages {
                let id = candidate["id"]
                    .as_i64()
                    .filter(|id| *id != 0)
                    .ok_or_else(|| message("error.transfer_response"))?;
                if seen.insert(id) {
                    progressed = true;
                    if matches_receipt(candidate, receipt) {
                        matches.push(candidate.clone());
                    }
                }
                if id > 0 && (next == 0 || id < next) {
                    next = id;
                }
            }
            receipt["scanned_pages"] = (page + 1).into();
            if !progressed || next == from {
                break;
            }
            from = next;
        }
        if matches.len() > 1 {
            return Err(message("error.receipt_ambiguous").into());
        }
        receipt["history_exhausted"] = exhausted.into();
        found = matches.pop();
    }
    let Some(candidate) = found else {
        set_status(receipt, ReceiptStatus::Unresolved)?;
        receipt["action"] = "retain_staging_and_reconcile_again".into();
        replace_receipt(path, receipt)?;
        return Ok(receipt.clone());
    };
    match candidate["sending_state"]["@type"].as_str() {
        Some("messageSendingStateFailed") if retry_failed => {
            retry_message(
                client,
                receipt,
                path,
                chat,
                &candidate,
                &mut deferred,
                locale,
            )?;
        }
        Some("messageSendingStateFailed") => {
            store_failure(receipt, &candidate)?;
        }
        Some("messageSendingStatePending") => {
            let id = candidate["id"]
                .as_i64()
                .ok_or_else(|| message("error.transfer_response"))?;
            receipt["temporary_message_id"] = id.to_string().into();
            set_status(receipt, ReceiptStatus::Pending)?;
            replace_receipt(path, receipt)?;
            let result = wait_existing_send(client, chat, id, &mut deferred, locale)?;
            update_after_send(receipt, &result)?;
        }
        None if candidate.get("sending_state").is_none_or(Value::is_null) => {
            finish(receipt, &candidate)?
        }
        _ => return Err(message("error.transfer_response").into()),
    }
    replace_receipt(path, receipt)?;
    Ok(receipt.clone())
}

fn retry_message(
    client: &mut impl Transport,
    receipt: &mut Value,
    path: &Path,
    chat: i64,
    failed: &Value,
    deferred: &mut std::collections::VecDeque<Value>,
    locale: Locale,
) -> Result<(), Box<dyn Error>> {
    let Some(id) = failed["id"].as_i64().filter(|id| *id != 0) else {
        return Err(message("error.transfer_response").into());
    };
    let state = &failed["sending_state"];
    let can_retry = state["can_retry"] == true;
    let retry_after = state["retry_after"].as_f64().unwrap_or(f64::INFINITY);
    receipt["temporary_message_id"] = id.to_string().into();
    receipt["can_retry"] = can_retry.into();
    receipt["retry_after_seconds"] = state["retry_after"].clone();
    if !can_retry || !retry_after.is_finite() || retry_after != 0.0 {
        set_status(receipt, ReceiptStatus::WaitingRetry)?;
        receipt["action"] = "retry_after_delay_or_account_change".into();
        return Ok(());
    }

    // Persist before the only resend request. TDLib retries the existing
    // failed temporary message, so an interrupted retry remains discoverable
    // by the same operation marker.
    set_status(receipt, ReceiptStatus::Retrying)?;
    receipt["retry_attempts"] = (receipt["retry_attempts"].as_u64().unwrap_or(0) + 1).into();
    receipt["action"] = "reconcile_existing_message".into();
    replace_receipt(path, receipt)?;
    let response = match query(
        client,
        json!({"@type":"resendMessages","chat_id":chat,"message_ids":[id]}),
        "retry_send",
        deferred,
        locale,
    ) {
        Ok(response) => response,
        Err(error) => {
            set_status(receipt, ReceiptStatus::WaitingRetry)?;
            receipt["action"] = "reconcile_after_retry_error".into();
            replace_receipt(path, receipt)?;
            return Err(error);
        }
    };
    let messages = response["messages"]
        .as_array()
        .filter(|_| response["@type"] == "messages")
        .ok_or_else(|| message("error.transfer_response"))?;
    let Some(retried) = messages.first().filter(|message| !message.is_null()) else {
        set_status(receipt, ReceiptStatus::Unresolved)?;
        receipt["action"] = "retain_staging_and_reconcile_again".into();
        return Ok(());
    };
    if messages.len() != 1 || !matches_receipt(retried, receipt) {
        return Err(message("error.receipt_mismatch").into());
    }
    let new_id = retried["id"]
        .as_i64()
        .filter(|id| *id != 0)
        .ok_or_else(|| message("error.transfer_response"))?;
    receipt["temporary_message_id"] = new_id.to_string().into();
    match retried["sending_state"]["@type"].as_str() {
        None if retried.get("sending_state").is_none_or(Value::is_null) => {
            finish(receipt, retried)?
        }
        Some("messageSendingStatePending") => {
            set_status(receipt, ReceiptStatus::Pending)?;
            replace_receipt(path, receipt)?;
            let result = wait_existing_send(client, chat, new_id, deferred, locale)?;
            update_after_send(receipt, &result)?;
        }
        Some("messageSendingStateFailed") => store_failure(receipt, retried)?,
        _ => return Err(message("error.transfer_response").into()),
    }
    Ok(())
}

fn wait_existing_send(
    client: &mut impl Transport,
    chat: i64,
    id: i64,
    deferred: &mut std::collections::VecDeque<Value>,
    locale: Locale,
) -> Result<Value, Box<dyn Error>> {
    // Watch both the getMessage result and the matching send update. A fast
    // completion can precede the request response.
    client.send(
        &json!({"@type":"getMessage","chat_id":chat,"message_id":id,"@extra":"transfer_send"}),
    )?;
    let deadline = std::time::Instant::now() + super::DEADLINE;
    while std::time::Instant::now() < deadline {
        let response = if let Some(response) = deferred.pop_front() {
            Some(response)
        } else {
            client.receive(0.25)?
        };
        let Some(response) = response else {
            continue;
        };
        if let Some(state) = super::super::connection_state(&response) {
            eprintln!("{}", locale.text(state));
        }
        if matches!(
            response["@type"].as_str(),
            Some("updateMessageSendSucceeded" | "updateMessageSendFailed")
        ) && response["old_message_id"].as_i64() == Some(id)
            && response["message"]["chat_id"].as_i64() == Some(chat)
        {
            let mut message = response["message"].clone();
            message["recovery_send_result"] =
                (response["@type"] == "updateMessageSendSucceeded").into();
            if response["@type"] == "updateMessageSendFailed"
                && response["error"]["code"].is_number()
            {
                message["recovery_send_error_code"] = response["error"]["code"].clone();
            }
            return Ok(message);
        }
        if response["@extra"] != "transfer_send" {
            continue;
        }
        if response["@type"] == "error" {
            return Err(message("error.telegram_request")
                .with_code(response["code"].as_i64().unwrap_or_default())
                .into());
        }
        if response["@type"] != "message"
            || response["chat_id"].as_i64() != Some(chat)
            || response["id"].as_i64() != Some(id)
        {
            return Err(message("error.transfer_response").into());
        }
        match response["sending_state"]["@type"].as_str() {
            None if response.get("sending_state").is_none_or(Value::is_null) => {
                return Ok(response);
            }
            Some("messageSendingStateFailed") => return Ok(response),
            Some("messageSendingStatePending") => {
                // The snapshot is not the final result. Keep consuming the
                // original send's completion update until success or failure.
            }
            _ => return Err(message("error.transfer_response").into()),
        }
    }
    Err(message("error.transfer_timeout").into())
}

fn update_after_send(receipt: &mut Value, result: &Value) -> Result<(), Box<dyn Error>> {
    if result["recovery_send_result"] == false {
        store_failure(receipt, result)?;
        if result["recovery_send_error_code"].is_number() {
            receipt["telegram_error_code"] = result["recovery_send_error_code"].clone();
        }
        return Ok(());
    }
    if result["recovery_send_result"] == true {
        return finish(receipt, result);
    }
    match result["sending_state"]["@type"].as_str() {
        Some("messageSendingStateFailed") => store_failure(receipt, result),
        Some("messageSendingStatePending") => {
            set_status(receipt, ReceiptStatus::Pending)?;
            receipt["action"] = "reconcile_existing_message".into();
            Ok(())
        }
        None if result.get("sending_state").is_none_or(Value::is_null) => finish(receipt, result),
        _ => Err(message("error.transfer_response").into()),
    }
}

fn store_failure(receipt: &mut Value, failed: &Value) -> Result<(), Box<dyn Error>> {
    let id = failed["id"]
        .as_i64()
        .filter(|id| *id != 0)
        .ok_or_else(|| message("error.transfer_response"))?;
    receipt["temporary_message_id"] = id.to_string().into();
    set_status(receipt, ReceiptStatus::WaitingRetry)?;
    receipt["can_retry"] = (failed["sending_state"]["can_retry"] == true).into();
    receipt["retry_after_seconds"] = failed["sending_state"]["retry_after"].clone();
    receipt["action"] = "retry_after_delay_or_account_change".into();
    if failed["sending_state"]["error"]["code"].is_number() {
        receipt["telegram_error_code"] = failed["sending_state"]["error"]["code"].clone();
    }
    Ok(())
}

fn finish(receipt: &mut Value, sent: &Value) -> Result<(), Box<dyn Error>> {
    if !matches_receipt(sent, receipt) {
        return Err(message("error.receipt_mismatch").into());
    }
    let id = sent["id"]
        .as_i64()
        .filter(|id| *id > 0)
        .ok_or_else(|| message("error.transfer_response"))?;
    receipt["message_id"] = id.to_string().into();
    set_status(receipt, ReceiptStatus::Uploaded)?;
    receipt["reconciled"] = true.into();
    receipt["download_verified"] = false.into();
    receipt["action"] = "download_and_verify".into();
    if let Some(fields) = receipt.as_object_mut() {
        fields.remove("can_retry");
        fields.remove("retry_after_seconds");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Script {
        responses: std::collections::VecDeque<Value>,
        requests: Vec<Value>,
    }
    impl Transport for Script {
        fn send(&mut self, value: &Value) -> Result<(), Box<dyn Error>> {
            self.requests.push(value.clone());
            Ok(())
        }
        fn receive(&mut self, _: f64) -> Result<Option<Value>, Box<dyn Error>> {
            self.responses
                .pop_front()
                .map(Some)
                .ok_or_else(|| "script exhausted".into())
        }
    }
    fn make_receipt() -> Value {
        json!({"version":2,"status":"pending","chat_id":"42","account_id":"42","temporary_message_id":"9", "operation_id":"a".repeat(64), "sha256":"b".repeat(64),"size":3})
    }
    fn sent(receipt: &Value, id: i64) -> Result<Value, Box<dyn Error>> {
        Ok(
            json!({"@type":"message","id":id,"chat_id":42,"is_outgoing":true,"sender_id":{"@type":"messageSenderUser","user_id":42},
            "content":{"@type":"messageDocument","caption":{"text":caption(receipt)?},"document":{"document":{"size":3}}}}),
        )
    }
    fn script(responses: Vec<Value>) -> Script {
        Script {
            responses: responses.into(),
            requests: Vec::new(),
        }
    }
    fn assert_read_only(script: &Script) {
        assert!(script.requests.iter().all(|request| matches!(
            request["@type"].as_str(),
            Some("getMessage" | "getChatHistory")
        )));
    }

    #[test]
    fn topic_recovery_rejects_wrong_topic_and_scans_only_recorded_topic()
    -> Result<(), Box<dyn Error>> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("receipt.json");
        let mut receipt = make_receipt();
        receipt["forum_topic_id"] = "7".into();
        receipt["topic_name"] = "Documents".into();
        let mut matching = sent(&receipt, 12)?;
        assert!(!matches_receipt(&matching, &receipt));
        matching["topic_id"] = json!({"@type":"messageTopicForum","forum_topic_id":7});
        assert!(matches_receipt(&matching, &receipt));
        let mut wrong = matching.clone();
        wrong["topic_id"]["forum_topic_id"] = 8.into();
        assert!(!matches_receipt(&wrong, &receipt));
        let mut client = script(vec![
            json!({"@type":"error","@extra":"reconcile_message","code":404}),
            json!({"@type":"messages","@extra":"reconcile_history","messages":[matching]}),
            json!({"@type":"messages","@extra":"reconcile_history","messages":[]}),
        ]);
        assert_eq!(
            reconcile_with(&mut client, &mut receipt, &path, 5, false, Locale::En)?["status"],
            "uploaded"
        );
        assert!(
            client
                .requests
                .iter()
                .skip(1)
                .all(|r| r["@type"] == "getForumTopicHistory" && r["forum_topic_id"] == 7)
        );
        for value in [
            Value::Null,
            json!(0),
            json!("0"),
            json!("-1"),
            json!("2147483648"),
        ] {
            receipt["forum_topic_id"] = value;
            assert!(topic_id(&receipt).is_err());
        }
        Ok(())
    }

    #[test]
    fn repairs_lost_confirmation_using_marker_and_paginates_short_history_pages()
    -> Result<(), Box<dyn Error>> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("receipt.json");
        let mut receipt = make_receipt();
        let matching = sent(&receipt, 12)?;
        let mut other = matching.clone();
        other["id"] = 13.into();
        other["content"]["caption"]["text"] = "unrelated".into();
        let mut client = script(vec![
            json!({"@type":"error","@extra":"reconcile_message","code":404}),
            json!({"@type":"messages","@extra":"reconcile_history","messages":[other]}),
            json!({"@type":"messages","@extra":"reconcile_history","messages":[matching]}),
            json!({"@type":"messages","@extra":"reconcile_history","messages":[]}),
        ]);
        let report = reconcile_with(&mut client, &mut receipt, &path, 5, false, Locale::En)?;
        assert_eq!(report["status"], "uploaded");
        assert_eq!(report["message_id"], "12");
        assert_eq!(report["history_exhausted"], true);
        assert_eq!(client.requests[2]["from_message_id"], 13);
        assert_eq!(load(&path)?["message_id"], "12");
        assert_read_only(&client);
        Ok(())
    }

    #[test]
    fn unresolved_and_ambiguous_results_never_submit_another_upload() -> Result<(), Box<dyn Error>>
    {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("receipt.json");
        let mut receipt = make_receipt();
        receipt
            .as_object_mut()
            .ok_or("not object")?
            .remove("temporary_message_id");
        let mut client = script(vec![
            json!({"@type":"messages","@extra":"reconcile_history","messages":[]}),
        ]);
        assert_eq!(
            reconcile_with(&mut client, &mut receipt, &path, 1, false, Locale::En)?["status"],
            "unresolved"
        );
        assert_read_only(&client);
        let mut client = script(vec![
            json!({"@type":"messages","@extra":"reconcile_history","messages":[sent(&receipt,12)?,sent(&receipt,13)?]}),
        ]);
        let error = reconcile_with(&mut client, &mut receipt, &path, 1, false, Locale::En)
            .err()
            .ok_or("expected ambiguous")?;
        assert_eq!(
            Locale::En.error_json(error.as_ref())["code"],
            "error.receipt_ambiguous"
        );
        assert_read_only(&client);
        Ok(())
    }

    #[test]
    fn existing_pending_send_is_observed_and_failure_preserves_retry_information()
    -> Result<(), Box<dyn Error>> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("receipt.json");
        let mut receipt = make_receipt();
        let mut pending = sent(&receipt, 9)?;
        pending["sending_state"] = json!({"@type":"messageSendingStatePending"});
        let mut correlated = pending.clone();
        correlated["@extra"] = "reconcile_message".into();
        let mut initial = pending;
        initial["@extra"] = "transfer_send".into();
        let mut client = script(vec![
            correlated,
            json!({"@type":"updateMessageSendSucceeded","old_message_id":9,"message":sent(&receipt,12)?}),
            initial,
        ]);
        assert_eq!(
            reconcile_with(&mut client, &mut receipt, &path, 1, false, Locale::En)?["message_id"],
            "12"
        );
        assert_read_only(&client);
        let mut failed_receipt = make_receipt();
        let mut failed = sent(&failed_receipt, 12)?;
        failed["@extra"] = "reconcile_message".into();
        failed["sending_state"] = json!({"@type":"messageSendingStateFailed","can_retry":true,"retry_after":30.0,"error":{"code":429,"message":"private"}});
        let mut client = script(vec![failed]);
        let report = reconcile_with(
            &mut client,
            &mut failed_receipt,
            &path,
            1,
            false,
            Locale::En,
        )?;
        assert_eq!(report["status"], "waiting_retry");
        assert_eq!(report["retry_after_seconds"], 30.0);
        assert!(!report.to_string().contains("private"));
        assert_read_only(&client);

        let mut retry_receipt = make_receipt();
        let mut failed = sent(&retry_receipt, 9)?;
        failed["sending_state"] =
            json!({"@type":"messageSendingStateFailed","can_retry":true,"retry_after":30.0});
        let mut correlated = failed.clone();
        correlated["@extra"] = "reconcile_message".into();
        let mut client = script(vec![correlated]);
        let report = reconcile_with(&mut client, &mut retry_receipt, &path, 1, true, Locale::En)?;
        assert_eq!(report["status"], "waiting_retry");
        assert!(
            client
                .requests
                .iter()
                .all(|request| request["@type"] != "resendMessages")
        );
        assert_read_only(&client);
        Ok(())
    }

    #[test]
    fn long_retry_delays_survive_reopen_and_invalid_delays_never_resend()
    -> Result<(), Box<dyn Error>> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("receipt.json");
        for delay in [json!(86400.0), json!(-1.0), Value::Null, json!("invalid")] {
            let mut receipt = make_receipt();
            let mut failed = sent(&receipt, 9)?;
            failed["@extra"] = "reconcile_message".into();
            failed["sending_state"] = json!({"@type":"messageSendingStateFailed",
                "can_retry":true,"retry_after":delay,"error":{"code":429,"message":"private"}});
            let mut client = script(vec![failed.clone()]);
            let report = reconcile_with(&mut client, &mut receipt, &path, 1, true, Locale::En)?;
            assert_eq!(report["status"], "waiting_retry");
            assert_eq!(report["retry_after_seconds"], delay);
            assert_read_only(&client);
            let mut reopened = load(&path)?;
            let mut restarted = script(vec![failed]);
            reconcile_with(&mut restarted, &mut reopened, &path, 1, true, Locale::En)?;
            assert_eq!(reopened["status"], "waiting_retry");
            assert_read_only(&restarted);
        }
        Ok(())
    }

    #[test]
    fn explicit_retry_resends_only_the_failed_message_and_verifies_completion()
    -> Result<(), Box<dyn Error>> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("receipt.json");
        let mut receipt = make_receipt();
        let mut failed = sent(&receipt, 9)?;
        failed["sending_state"] =
            json!({"@type":"messageSendingStateFailed","can_retry":true,"retry_after":0.0});
        let mut correlated = failed;
        correlated["@extra"] = "reconcile_message".into();
        let mut retried = sent(&receipt, -10)?;
        retried["sending_state"] = json!({"@type":"messageSendingStatePending"});
        let completed = sent(&receipt, 12)?;
        let mut client = script(vec![
            correlated,
            json!({"@type":"messages","@extra":"retry_send","messages":[retried]}),
            json!({"@type":"updateMessageSendSucceeded","old_message_id":-10,"message":completed.clone()}),
        ]);
        let report = reconcile_with(&mut client, &mut receipt, &path, 1, true, Locale::En)?;
        assert_eq!(report["status"], "uploaded");
        assert_eq!(report["message_id"], "12");
        assert_eq!(report["retry_attempts"], 1);
        assert!(
            client
                .requests
                .iter()
                .any(|request| request["@type"] == "resendMessages")
        );
        assert!(
            client
                .requests
                .iter()
                .all(|request| request["@type"] != "sendMessage")
        );
        assert_eq!(client.requests[1]["message_ids"][0], 9);
        Ok(())
    }

    #[test]
    fn rejects_wrong_sender_and_legacy_receipts_without_replacing_evidence()
    -> Result<(), Box<dyn Error>> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("receipt.json");
        let mut receipt = make_receipt();
        replace_receipt(&path, &receipt)?;
        let mut wrong = sent(&receipt, 9)?;
        wrong["@extra"] = "reconcile_message".into();
        wrong["sender_id"]["user_id"] = 43.into();
        let mut client = script(vec![wrong]);
        assert!(reconcile_with(&mut client, &mut receipt, &path, 1, false, Locale::En).is_err());
        assert_eq!(load(&path)?["status"], "pending");
        assert_read_only(&client);
        replace_receipt(&path, &json!({"version":1,"status":"uploaded"}))?;
        assert!(load(&path).is_err());
        let first = lock_receipt(&path)?;
        assert!(lock_receipt(&path).is_err());
        drop(first);
        assert!(lock_receipt(&path).is_ok());
        Ok(())
    }

    #[test]
    fn prepared_checkpoint_needs_no_session_and_remains_unsent() -> Result<(), Box<dyn Error>> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("receipt.json");
        let mut receipt = make_receipt();
        receipt["status"] = "prepared".into();
        let staging_root = directory.path().join("telegram/staging");
        std::fs::create_dir_all(&staging_root)?;
        let staging = staging_root.join("prepared.bin");
        std::fs::write(&staging, b"abc")?;
        receipt["staging_path"] = staging.to_string_lossy().into_owned().into();
        receipt["size"] = 3.into();
        let digest = Sha256::digest(b"abc");
        receipt["sha256"] = digest
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>()
            .into();
        let fields = receipt.as_object_mut().ok_or("not object")?;
        fields.remove("account_id");
        fields.remove("temporary_message_id");
        replace_receipt(&path, &receipt)?;
        let report = reconcile(
            &directory.path().join("absent.dll"),
            directory.path(),
            &path,
            1,
            false,
            false,
            Locale::En,
        )?;
        assert_eq!(report["status"], "prepared");
        assert_eq!(report["action"], "retain_staging_not_submitted");
        assert_eq!(report["staging_valid"], true);
        assert!(!directory.path().join("telegram/database").exists());
        receipt["status"] = "preparing".into();
        receipt["staging_path"] = directory
            .path()
            .join("missing.bin")
            .to_string_lossy()
            .into_owned()
            .into();
        receipt
            .as_object_mut()
            .ok_or("not object")?
            .remove("action");
        replace_receipt(&path, &receipt)?;
        let report = reconcile(
            &directory.path().join("absent.dll"),
            directory.path(),
            &path,
            1,
            false,
            false,
            Locale::En,
        )?;
        assert_eq!(report["status"], "preparing");
        assert_eq!(report["action"], "preparation_incomplete_source_required");
        assert!(report["staging_valid"].is_null());
        Ok(())
    }

    #[test]
    fn direct_prepared_receipt_validates_source_in_place_without_staging_copy()
    -> Result<(), Box<dyn Error>> {
        let directory = tempfile::tempdir()?;
        let root = directory.path();
        let source = root.join("source.bin");
        std::fs::write(&source, b"direct bytes")?;
        let source = source.canonicalize()?;
        let path = root.join("receipt.json");
        let digest = Sha256::digest(b"direct bytes")
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        let mut receipt = json!({
            "version": 2,
            "status": "prepared",
            "chat_id": "-100",
            "operation_id": "a".repeat(64),
            "size": 12,
            "sha256": digest,
            "upload_mode": "direct",
            "source_path": source.to_string_lossy(),
            "staging_path": source.to_string_lossy()
        });
        receipt
            .as_object_mut()
            .ok_or("not object")?
            .remove("account_id");
        replace_receipt(&path, &receipt)?;
        let report = reconcile(
            &root.join("absent.dll"),
            root,
            &path,
            1,
            false,
            false,
            Locale::En,
        )?;
        assert_eq!(report["status"], "prepared");
        assert_eq!(report["action"], "retain_staging_not_submitted");
        assert_eq!(report["staging_valid"], true);
        assert!(!root.join("telegram/staging").exists());
        std::fs::write(&source, b"changed bytes")?;
        let report = reconcile(
            &root.join("absent.dll"),
            root,
            &path,
            1,
            false,
            false,
            Locale::En,
        )?;
        assert_eq!(report["action"], "retained_staging_integrity_failed");
        assert_eq!(report["staging_valid"], false);
        Ok(())
    }
}
