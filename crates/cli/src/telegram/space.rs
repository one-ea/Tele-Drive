//! Persistent, account-bound initialization of one private forum per space.

use super::{
    Transport,
    forum::{inspect_with, query},
    transfer::{recovery::operation_id, replace_receipt},
    with_session,
};
use crate::i18n::{Locale, message};
use serde_json::{Value, json};
use std::{
    error::Error,
    fs::{self, OpenOptions},
    path::Path,
};

mod topics;

pub fn ensure_topic(
    library: &Path,
    root: &Path,
    path: &Path,
    name: &str,
    locale: Locale,
) -> Result<Value, Box<dyn Error>> {
    topics::validate_name(name)?;
    operate(library, root, path, Some(name), locale)
}

pub fn initialize(
    library: &Path,
    root: &Path,
    path: &Path,
    locale: Locale,
) -> Result<Value, Box<dyn Error>> {
    operate(library, root, path, None, locale)
}

/// Verify that the current account can safely take over an existing ready
/// space, then write a target receipt pointing at the same group and topics.
/// Only read-only Telegram queries are sent; source receipts are never mutated.
pub fn takeover(
    library: &Path,
    root: &Path,
    source_space: &Path,
    receipt: &Path,
    locale: Locale,
) -> Result<Value, Box<dyn Error>> {
    if source_space == receipt {
        return Err(message("error.receipt_mismatch").into());
    }
    let source: Value = serde_json::from_slice(&fs::read(source_space)?)?;
    with_session(library, root, false, locale, |client, account| {
        let target_account = account["user_id"]
            .as_i64()
            .filter(|id| *id > 0)
            .ok_or_else(|| message("error.account_response"))?;
        if receipt.exists() {
            let existing: Value = serde_json::from_slice(&fs::read(receipt)?)?;
            if existing["status"] == "ready"
                && existing["account_id"]
                    .as_str()
                    .and_then(|value| value.parse::<i64>().ok())
                    == Some(target_account)
                && existing["chat_id"] == source["chat_id"]
                && existing["operation_id"] == source["operation_id"]
                && existing["directories"] == source["directories"]
            {
                return Ok(json!({
                    "status": "ready",
                    "path": "same_group_takeover",
                    "already_verified": true,
                    "source_account_id": source["account_id"],
                    "target_account_id": target_account.to_string(),
                    "chat_id": existing["chat_id"],
                    "operation_id": existing["operation_id"],
                    "receipt": receipt,
                    "remote_mutations_performed": false
                }));
            }
            return Err(message("error.receipt_mismatch").into());
        }
        let mut state = source.clone();
        let report = verify_takeover_with(client, &mut state, target_account, locale)?;
        replace_receipt(receipt, &state)?;
        sync_bindings(root, &state)?;
        Ok(report)
    })
}

fn verify_takeover_with(
    client: &mut impl Transport,
    state: &mut Value,
    target_account: i64,
    locale: Locale,
) -> Result<Value, Box<dyn Error>> {
    let operation_id = state["operation_id"]
        .as_str()
        .filter(|id| id.len() == 64 && id.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or_else(|| message("error.receipt"))?
        .to_string();
    let title = format!("Tele-Drive {}", &operation_id[..24]);
    let source_account = state["account_id"]
        .as_str()
        .and_then(|value| value.parse::<i64>().ok())
        .filter(|id| *id > 0)
        .ok_or_else(|| message("error.receipt"))?;
    let chat = state["chat_id"]
        .as_str()
        .and_then(|value| value.parse::<i64>().ok())
        .filter(|id| *id < 0)
        .ok_or_else(|| message("error.receipt"))?;
    if state["version"] != 1
        || state["kind"] != "tele-drive-space"
        || state["title"] != title
        || state["status"] != "ready"
        || source_account == target_account
    {
        return Err(message("error.receipt_mismatch").into());
    }
    let details = query(
        client,
        json!({"@type":"getChat","chat_id":chat}),
        "takeover_chat",
        locale,
    )?;
    if details["@type"] != "chat"
        || details["id"] != chat
        || details["title"] != title
        || details["type"]["@type"] != "chatTypeSupergroup"
        || details["type"]["is_channel"] != false
        || details["message_auto_delete_time"] != 0
    {
        return Err(message("error.space_settings").into());
    }
    let group_id = details["type"]["supergroup_id"]
        .as_i64()
        .filter(|id| *id > 0)
        .ok_or_else(|| message("error.space_settings"))?;
    if state
        .get("supergroup_id")
        .and_then(Value::as_str)
        .is_some_and(|id| id != group_id.to_string())
    {
        return Err(message("error.receipt_mismatch").into());
    }
    let group = query(
        client,
        json!({"@type":"getSupergroup","supergroup_id":group_id}),
        "takeover_group",
        locale,
    )?;
    let status = group["status"]["@type"].as_str().unwrap_or_default();
    let can_manage_topics = match status {
        "chatMemberStatusCreator" => group["status"]["is_member"] == true,
        "chatMemberStatusAdministrator" => {
            // Real TDLib administrator status has no is_member field; the
            // status itself implies membership.
            group["status"]["rights"]["can_manage_topics"] == true
                && group["status"]["rights"]["can_manage_chat"] == true
        }
        _ => false,
    };
    if group["@type"] != "supergroup"
        || group["id"] != group_id
        || group["is_channel"] != false
        || group["is_forum"] != true
        || group["has_linked_chat"] != false
        || !can_manage_topics
    {
        return Err(message("error.takeover_denied").into());
    }
    let full = query(
        client,
        json!({"@type":"getSupergroupFullInfo","supergroup_id":group_id}),
        "takeover_full",
        locale,
    )?;
    if full["@type"] != "supergroupFullInfo"
        || full["description"] != format!("Tele-Drive storage space {operation_id}")
        || full["linked_chat_id"] != 0
        || group["usernames"]["active_usernames"]
            .as_array()
            .is_some_and(|names| !names.is_empty())
    {
        return Err(message("error.space_settings").into());
    }
    let mut ready = 0_u64;
    let empty = serde_json::Map::new();
    let directories = state
        .get("directories")
        .and_then(Value::as_object)
        .unwrap_or(&empty);
    for mapping in directories.values() {
        if mapping["status"] != "ready" {
            continue;
        }
        let name = mapping["name"]
            .as_str()
            .filter(|name| !name.is_empty())
            .ok_or_else(|| message("error.receipt"))?;
        let directory_id = mapping["directory_id"]
            .as_str()
            .filter(|id| id.len() == 64 && id.bytes().all(|b| b.is_ascii_hexdigit()))
            .ok_or_else(|| message("error.receipt"))?;
        let topic_name = format!("{name} [{}]", &directory_id[..24]);
        let topic_id = mapping["forum_topic_id"]
            .as_str()
            .and_then(|value| value.parse::<i32>().ok())
            .filter(|id| *id > 0)
            .ok_or_else(|| message("error.receipt"))?;
        if mapping["topic_name"] != topic_name {
            return Err(message("error.receipt_mismatch").into());
        }
        let found = query(
            client,
            json!({"@type":"getForumTopic","chat_id":chat,"forum_topic_id":topic_id}),
            "takeover_topic",
            locale,
        )?;
        if found["@type"] != "forumTopic"
            || found["info"]["chat_id"] != chat
            || found["info"]["forum_topic_id"] != topic_id
            || found["info"]["name"] != topic_name
            || found["info"]["is_closed"] != false
            || found["info"]["is_hidden"] != false
            || found["info"]["is_general"] != false
        {
            return Err(message("error.topic_settings").into());
        }
        ready += 1;
    }
    state["account_id"] = target_account.to_string().into();
    state["takeover_of_account_id"] = source_account.to_string().into();
    Ok(json!({
        "status": "ready",
        "path": "same_group_takeover",
        "already_verified": false,
        "source_account_id": source_account.to_string(),
        "target_account_id": target_account.to_string(),
        "chat_id": chat.to_string(),
        "operation_id": operation_id,
        "supergroup_id": group_id.to_string(),
        "directories": ready,
        "remote_mutations_performed": false
    }))
}

fn operate(
    library: &Path,
    root: &Path,
    path: &Path,
    topic: Option<&str>,
    locale: Locale,
) -> Result<Value, Box<dyn Error>> {
    // Session validation happens before creating local initialization material.
    with_session(library, root, false, locale, |client, account| {
        let lock_path = path.with_extension("space.lock");
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(lock_path)?;
        lock.try_lock().map_err(|_| message("error.receipt_busy"))?;
        let account_id = account["user_id"]
            .as_i64()
            .filter(|id| *id > 0)
            .ok_or_else(|| message("error.forum_response"))?;
        let mut state = if path.exists() {
            serde_json::from_slice(&fs::read(path)?)?
        } else {
            if topic.is_some() {
                return Err(message("error.receipt").into());
            }
            let id = operation_id(path)?;
            let state = json!({"version":1,"kind":"tele-drive-space","operation_id":id,
                "title":format!("Tele-Drive {}", &id[..24]),"account_id":account_id.to_string(),"status":"prepared"});
            replace_receipt(path, &state)?;
            state
        };
        initialize_with(client, &mut state, path, account_id, locale)?;
        if let Some(name) = topic {
            let result = topics::ensure_with(client, &mut state, path, name, locale)?;
            sync_bindings(root, &state)?;
            Ok(result)
        } else {
            Ok(state)
        }
    })
}

/// Import ready directory topics from a persisted space receipt into SQLite.
pub fn sync_receipt_bindings(root: &Path, state: &Value) -> Result<(), Box<dyn Error>> {
    sync_bindings(root, state)
}

fn sync_bindings(root: &Path, state: &Value) -> Result<(), Box<dyn Error>> {
    let space_id = state["operation_id"]
        .as_str()
        .ok_or_else(|| message("error.receipt"))?;
    let chat_id = state["chat_id"]
        .as_str()
        .and_then(|value| value.parse::<i64>().ok())
        .ok_or_else(|| message("error.receipt"))?;
    let account_id = state["account_id"]
        .as_str()
        .and_then(|value| value.parse::<i64>().ok())
        .ok_or_else(|| message("error.receipt"))?;
    let directories = state["directories"]
        .as_object()
        .ok_or_else(|| message("error.receipt"))?;
    let mut bindings = Vec::new();
    for mapping in directories
        .values()
        .filter(|mapping| mapping["status"] == "ready")
    {
        let topic_id = mapping["forum_topic_id"]
            .as_str()
            .and_then(|value| value.parse::<i64>().ok())
            .ok_or_else(|| message("error.receipt"))?;
        let name = mapping["name"]
            .as_str()
            .ok_or_else(|| message("error.receipt"))?;
        let directory_id = mapping["directory_id"]
            .as_str()
            .ok_or_else(|| message("error.receipt"))?;
        bindings.push(tele_drive_core::DirectoryBinding {
            space_id: space_id.into(),
            directory_id: directory_id.into(),
            name: name.into(),
            logical_path: format!("/{name}"),
            chat_id,
            topic_id,
            account_id,
        });
    }
    let mut engine = tele_drive_core::Engine::open(root)?;
    engine.import_directory_bindings(&bindings)?;
    Ok(())
}

fn initialize_with(
    client: &mut impl Transport,
    state: &mut Value,
    path: &Path,
    account: i64,
    locale: Locale,
) -> Result<Value, Box<dyn Error>> {
    let id = state["operation_id"]
        .as_str()
        .filter(|id| id.len() == 64 && id.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or_else(|| message("error.receipt"))?;
    let title = format!("Tele-Drive {}", &id[..24]);
    if state["version"] != 1
        || state["kind"] != "tele-drive-space"
        || state["title"] != title
        || state["account_id"]
            .as_str()
            .and_then(|id| id.parse::<i64>().ok())
            != Some(account)
        || !matches!(
            state["status"].as_str(),
            Some("prepared" | "creating" | "configuring" | "ready")
        )
    {
        return Err(message("error.receipt_mismatch").into());
    }
    let chat = if let Some(value) = state.get("chat_id") {
        value
            .as_str()
            .and_then(|id| id.parse::<i64>().ok())
            .filter(|id| *id < 0)
            .ok_or_else(|| message("error.receipt"))?
    } else {
        let found = query(
            client,
            json!({"@type":"searchChatsOnServer","query":"Tele-Drive","limit":100}),
            "space_search",
            locale,
        )?;
        let ids = found["chat_ids"]
            .as_array()
            .filter(|ids| found["@type"] == "chats" && ids.len() < 100)
            .ok_or_else(|| message("error.space_unresolved"))?;
        let mut candidates = ids.clone();
        if state["status"] == "creating" {
            // loadChats may report 404 when the list is already exhausted.
            // A failed load never permits creation in this state. Search what
            // is available and preserve uncertainty if no unique match exists.
            let _ = query(
                client,
                json!({"@type":"loadChats","chat_list":{"@type":"chatListMain"},"limit":100}),
                "space_load_chats",
                locale,
            );
            let local = query(
                client,
                json!({"@type":"searchChats","query":"Tele-Drive","limit":100}),
                "space_local_search",
                locale,
            )?;
            let local_ids = local["chat_ids"]
                .as_array()
                .filter(|ids| local["@type"] == "chats" && ids.len() < 100)
                .ok_or_else(|| message("error.space_unresolved"))?;
            candidates.extend(local_ids.iter().cloned());
        }
        let mut matches = std::collections::BTreeSet::new();
        for id in &candidates {
            let id = id
                .as_i64()
                .filter(|id| *id != 0)
                .ok_or_else(|| message("error.forum_response"))?;
            let chat = query(
                client,
                json!({"@type":"getChat","chat_id":id}),
                "space_candidate",
                locale,
            )?;
            if chat["@type"] != "chat" || chat["id"] != id {
                return Err(message("error.forum_response").into());
            }
            if chat["title"] == title {
                matches.insert(id);
            }
        }
        let matches: Vec<_> = matches.into_iter().collect();
        let id = match matches.as_slice() {
            [id] => *id,
            [] if state["status"] == "prepared" => {
                state["status"] = "creating".into();
                replace_receipt(path, state)?;
                let created = query(
                    client,
                    json!({"@type":"createNewSupergroupChat","title":title,"is_forum":false,"is_channel":false,
                    "description":format!("Tele-Drive storage space {}",state["operation_id"].as_str().unwrap_or_default()),
                    "location":null,"message_auto_delete_time":0,"for_import":false}),
                    "space_create",
                    locale,
                )?;
                created["id"]
                    .as_i64()
                    .filter(|id| *id < 0 && created["@type"] == "chat")
                    .ok_or_else(|| message("error.forum_response"))?
            }
            _ => return Err(message("error.space_unresolved").into()),
        };
        state["chat_id"] = id.to_string().into();
        state["status"] = "configuring".into();
        replace_receipt(path, state)?;
        id
    };
    let details = query(
        client,
        json!({"@type":"getChat","chat_id":chat}),
        "space_chat",
        locale,
    )?;
    let group_id = details["type"]["supergroup_id"]
        .as_i64()
        .filter(|id| *id > 0)
        .ok_or_else(|| message("error.space_settings"))?;
    let group = query(
        client,
        json!({"@type":"getSupergroup","supergroup_id":group_id}),
        "space_group",
        locale,
    )?;
    let full = query(
        client,
        json!({"@type":"getSupergroupFullInfo","supergroup_id":group_id}),
        "space_full",
        locale,
    )?;
    let description = format!(
        "Tele-Drive storage space {}",
        state["operation_id"].as_str().unwrap_or_default()
    );
    if details["@type"] != "chat"
        || details["id"] != chat
        || details["title"] != title
        || details["type"]["is_channel"] != false
        || details["message_auto_delete_time"] != 0
        || group["@type"] != "supergroup"
        || group["id"] != group_id
        || group["is_channel"] != false
        || group["has_linked_chat"] != false
        || group["status"]["@type"] != "chatMemberStatusCreator"
        || group["status"]["is_member"] != true
        || full["@type"] != "supergroupFullInfo"
        || full["description"] != description
        || full["linked_chat_id"] != 0
        || group["usernames"]["active_usernames"]
            .as_array()
            .is_some_and(|names| !names.is_empty())
    {
        return Err(message("error.space_settings").into());
    }
    if group["is_forum"] == false {
        query(
            client,
            json!({"@type":"toggleSupergroupIsForum","supergroup_id":group_id,"is_forum":true,"has_forum_tabs":false}),
            "space_enable",
            locale,
        )?;
    } else if group["is_forum"] != true {
        return Err(message("error.forum_response").into());
    }
    let report = inspect_with(client, chat, 10, locale)?;
    if report["is_forum"] != true
        || report["is_channel"] != false
        || report["message_auto_delete_time"] != 0
    {
        return Err(message("error.space_settings").into());
    }
    state["status"] = "ready".into();
    state["supergroup_id"] = group_id.to_string().into();
    replace_receipt(path, state)?;
    Ok(state.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    struct Script {
        replies: VecDeque<Value>,
        requests: Vec<Value>,
    }
    impl Transport for Script {
        fn send(&mut self, request: &Value) -> Result<(), Box<dyn Error>> {
            self.requests.push(request.clone());
            Ok(())
        }
        fn receive(&mut self, _: f64) -> Result<Option<Value>, Box<dyn Error>> {
            let mut reply = self.replies.pop_front().ok_or("script exhausted")?;
            reply["@extra"] = self.requests.last().ok_or("no request")?["@extra"].clone();
            Ok(Some(reply))
        }
    }
    fn state() -> Value {
        json!({"version":1,"kind":"tele-drive-space","operation_id":"a".repeat(64),
            "title":format!("Tele-Drive {}","a".repeat(24)),"account_id":"42","status":"prepared"})
    }
    fn chat() -> Value {
        json!({"@type":"chat","id":-100,"title":state()["title"],
        "type":{"@type":"chatTypeSupergroup","supergroup_id":123,"is_channel":false},"message_auto_delete_time":0})
    }
    fn group(forum: bool) -> Value {
        json!({"@type":"supergroup","id":123,"is_channel":false,"is_forum":forum,
        "has_linked_chat":false,"status":{"@type":"chatMemberStatusCreator","is_member":true}})
    }
    fn full() -> Value {
        json!({"@type":"supergroupFullInfo","description":format!("Tele-Drive storage space {}","a".repeat(64)),
        "linked_chat_id":0,"is_all_history_available":true})
    }
    fn finish() -> Vec<Value> {
        vec![
            chat(),
            group(true),
            full(),
            json!({"@type":"forumTopics","topics":[]}),
        ]
    }
    fn ready_takeover_state() -> Value {
        let id = "a".repeat(64);
        let topic_id = "b".repeat(64);
        json!({
            "version": 1,
            "kind": "tele-drive-space",
            "operation_id": id,
            "title": format!("Tele-Drive {}", "a".repeat(24)),
            "account_id": "42",
            "status": "ready",
            "chat_id": "-100",
            "supergroup_id": "123",
            "directories": {
                "documents": {
                    "directory_id": topic_id,
                    "name": "Documents",
                    "topic_name": format!("Documents [{}]", "b".repeat(24)),
                    "status": "ready",
                    "forum_topic_id": "7"
                }
            }
        })
    }

    #[test]
    fn takeover_verifies_admin_and_topics_without_remote_mutations() -> Result<(), Box<dyn Error>> {
        let mut state = ready_takeover_state();
        let topic_name = state["directories"]["documents"]["topic_name"]
            .as_str()
            .ok_or("topic name")?
            .to_string();
        let mut replies = vec![chat(), group(true), full()];
        replies.push(json!({
            "@type": "forumTopic",
            "info": {
                "chat_id": -100,
                "forum_topic_id": 7,
                "name": topic_name,
                "is_closed": false,
                "is_hidden": false,
                "is_general": false
            }
        }));
        let mut client = Script {
            replies: replies.into(),
            requests: vec![],
        };
        let report = verify_takeover_with(&mut client, &mut state, 77, Locale::En)?;
        assert_eq!(report["path"], "same_group_takeover");
        assert_eq!(report["directories"], 1);
        assert_eq!(report["target_account_id"], "77");
        assert_eq!(state["account_id"], "77");
        assert_eq!(state["takeover_of_account_id"], "42");
        assert_eq!(state["chat_id"], "-100");
        assert!(client.requests.iter().all(|request| matches!(
            request["@type"].as_str(),
            Some("getChat" | "getSupergroup" | "getSupergroupFullInfo" | "getForumTopic")
        )));
        Ok(())
    }

    #[test]
    fn takeover_rejects_non_admin_and_missing_topics() -> Result<(), Box<dyn Error>> {
        let mut state = ready_takeover_state();
        let mut member = group(true);
        member["status"] = json!({"@type": "chatMemberStatusMember", "is_member": true});
        let mut client = Script {
            replies: vec![chat(), member, full()].into(),
            requests: vec![],
        };
        assert!(verify_takeover_with(&mut client, &mut state, 77, Locale::En).is_err());
        assert_eq!(state["account_id"], "42");

        let mut admin = group(true);
        admin["status"] = json!({
            "@type": "chatMemberStatusAdministrator",
            "is_member": true,
            "rights": {"can_manage_topics": false, "can_manage_chat": true}
        });
        let mut client = Script {
            replies: vec![chat(), admin, full()].into(),
            requests: vec![],
        };
        assert!(verify_takeover_with(&mut client, &mut state, 77, Locale::En).is_err());
        Ok(())
    }

    #[test]
    fn takeover_accepts_real_administrator_status_without_is_member() -> Result<(), Box<dyn Error>>
    {
        let mut state = ready_takeover_state();
        let topic_name = state["directories"]["documents"]["topic_name"]
            .as_str()
            .ok_or("topic name")?
            .to_string();
        let mut admin = group(true);
        admin["status"] = json!({
            "@type": "chatMemberStatusAdministrator",
            "custom_title": "Tele-Drive test",
            "can_be_edited": false,
            "rights": {"can_manage_topics": true, "can_manage_chat": true}
        });
        let mut replies = vec![chat(), admin, full()];
        replies.push(json!({
            "@type": "forumTopic",
            "info": {
                "chat_id": -100,
                "forum_topic_id": 7,
                "name": topic_name,
                "is_closed": false,
                "is_hidden": false,
                "is_general": false
            }
        }));
        let mut client = Script {
            replies: replies.into(),
            requests: vec![],
        };
        let report = verify_takeover_with(&mut client, &mut state, 77, Locale::En)?;
        assert_eq!(report["path"], "same_group_takeover");
        assert_eq!(report["directories"], 1);
        Ok(())
    }

    #[test]
    fn persists_creation_and_reuses_space_after_restart() -> Result<(), Box<dyn Error>> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("space.json");
        let mut state = state();
        let mut replies = vec![
            json!({"@type":"chats","chat_ids":[]}),
            chat(),
            chat(),
            group(false),
            full(),
            json!({"@type":"ok"}),
        ];
        replies.extend(finish());
        let mut client = Script {
            replies: replies.into(),
            requests: vec![],
        };
        assert_eq!(
            initialize_with(&mut client, &mut state, &path, 42, Locale::En)?["status"],
            "ready"
        );
        assert_eq!(
            client
                .requests
                .iter()
                .filter(|r| r["@type"] == "createNewSupergroupChat")
                .count(),
            1
        );
        let mut reopened = serde_json::from_slice(&fs::read(&path)?)?;
        let mut replies = vec![chat(), group(true), full()];
        replies.extend(finish());
        let mut restarted = Script {
            replies: replies.into(),
            requests: vec![],
        };
        initialize_with(&mut restarted, &mut reopened, &path, 42, Locale::En)?;
        assert!(!restarted.requests.iter().any(|r| matches!(
            r["@type"].as_str(),
            Some("createNewSupergroupChat" | "toggleSupergroupIsForum")
        )));
        Ok(())
    }
    #[test]
    fn lost_confirmation_reconciles_without_second_creation() -> Result<(), Box<dyn Error>> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("space.json");
        let mut state = state();
        state["status"] = "creating".into();
        let mut replies = vec![
            json!({"@type":"chats","chat_ids":[]}),
            json!({"@type":"ok"}),
            json!({"@type":"chats","chat_ids":[-100]}),
            chat(),
            chat(),
            group(true),
            full(),
        ];
        replies.extend(finish());
        let mut client = Script {
            replies: replies.into(),
            requests: vec![],
        };
        initialize_with(&mut client, &mut state, &path, 42, Locale::En)?;
        assert!(
            !client
                .requests
                .iter()
                .any(|r| r["@type"] == "createNewSupergroupChat")
        );
        Ok(())
    }
    #[test]
    fn uncertainty_account_mismatch_and_auto_delete_never_create() -> Result<(), Box<dyn Error>> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("space.json");
        let mut uncertain = state();
        uncertain["status"] = "creating".into();
        let mut client = Script {
            replies: vec![
                json!({"@type":"chats","chat_ids":[]}),
                json!({"@type":"ok"}),
                json!({"@type":"chats","chat_ids":[]}),
            ]
            .into(),
            requests: vec![],
        };
        assert!(initialize_with(&mut client, &mut uncertain, &path, 42, Locale::En).is_err());
        assert_eq!(client.requests.len(), 3);
        let mut client = Script {
            replies: VecDeque::new(),
            requests: vec![],
        };
        assert!(initialize_with(&mut client, &mut state(), &path, 43, Locale::En).is_err());
        assert!(client.requests.is_empty());
        let mut existing = state();
        existing["chat_id"] = "-100".into();
        existing["status"] = "configuring".into();
        let mut unsafe_chat = chat();
        unsafe_chat["message_auto_delete_time"] = 86400.into();
        let mut client = Script {
            replies: vec![unsafe_chat, group(false), full()].into(),
            requests: vec![],
        };
        assert!(initialize_with(&mut client, &mut existing, &path, 42, Locale::En).is_err());
        assert!(
            !client
                .requests
                .iter()
                .any(|r| r["@type"] == "toggleSupergroupIsForum")
        );
        Ok(())
    }
}
