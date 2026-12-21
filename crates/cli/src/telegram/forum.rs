//! Read-only observations for the M0 forum storage layout experiment.

use std::{collections::BTreeSet, error::Error, path::Path};

use serde_json::{Value, json};

use super::{Transport, transfer::wait_for, with_session};
use crate::i18n::{Locale, message};

/// Inspect a candidate second administrator's membership and rights in a chat.
/// Read-only: only `getChat`, `getSupergroup` and `getChatMember` are sent.
pub fn check_admin(
    library: &Path,
    root: &Path,
    chat: i64,
    user_id: i64,
    locale: Locale,
) -> Result<Value, Box<dyn Error>> {
    if chat == 0 || user_id <= 0 {
        return Err(message("error.transfer_input").into());
    }
    with_session(library, root, false, locale, |client, _| {
        admin_check_with(client, chat, user_id, locale)
    })
}

pub fn admin_check_with(
    client: &mut impl Transport,
    chat: i64,
    user_id: i64,
    locale: Locale,
) -> Result<Value, Box<dyn Error>> {
    let details = query(
        client,
        json!({"@type":"getChat","chat_id":chat}),
        "admin_chat",
        locale,
    )?;
    if details["@type"] != "chat" || integer(&details["id"])? != chat {
        return Err(message("error.forum_response").into());
    }
    if details["type"]["@type"] != "chatTypeSupergroup" {
        return Err(message("error.forum_response").into());
    }
    let supergroup_id = integer(&details["type"]["supergroup_id"])?;
    let group = query(
        client,
        json!({"@type":"getSupergroup","supergroup_id":supergroup_id}),
        "admin_group",
        locale,
    )?;
    if group["@type"] != "supergroup" || integer(&group["id"])? != supergroup_id {
        return Err(message("error.forum_response").into());
    }
    let member = query(
        client,
        json!({"@type":"getChatMember","chat_id":chat,
            "member_id":{"@type":"messageSenderUser","user_id":user_id}}),
        "admin_member",
        locale,
    )?;
    if member["@type"] != "chatMember"
        || member["member_id"]["@type"] != "messageSenderUser"
        || integer(&member["member_id"]["user_id"])? != user_id
    {
        return Err(message("error.forum_response").into());
    }
    let role = member["status"]["@type"]
        .as_str()
        .ok_or_else(|| message("error.forum_response"))?;
    let is_member = match role {
        "chatMemberStatusCreator" | "chatMemberStatusAdministrator" | "chatMemberStatusMember" => {
            true
        }
        "chatMemberStatusRestricted" => member["status"]["is_member"].as_bool().unwrap_or(false),
        _ => false,
    };
    let rights = match role {
        "chatMemberStatusCreator" => json!({
            "can_manage_chat": true, "can_delete_messages": true, "can_manage_topics": true,
            "can_invite_users": true, "can_pin_messages": true
        }),
        "chatMemberStatusAdministrator" => json!({
            "can_manage_chat": member["status"]["rights"]["can_manage_chat"].as_bool(),
            "can_delete_messages": member["status"]["rights"]["can_delete_messages"].as_bool(),
            "can_manage_topics": member["status"]["rights"]["can_manage_topics"].as_bool(),
            "can_invite_users": member["status"]["rights"]["can_invite_users"].as_bool(),
            "can_pin_messages": member["status"]["rights"]["can_pin_messages"].as_bool()
        }),
        _ => Value::Null,
    };
    let permissions = match role {
        "chatMemberStatusRestricted" => json!({
            "can_send_documents": member["status"]["permissions"]["can_send_documents"].as_bool(),
            "can_create_topics": member["status"]["permissions"]["can_create_topics"].as_bool()
        }),
        _ => Value::Null,
    };
    let can_manage_topics = rights["can_manage_topics"].as_bool() == Some(true);
    Ok(json!({
        "status": "checked",
        "chat_id": chat.to_string(),
        "user_id": user_id.to_string(),
        "role": role,
        "is_member": is_member,
        "rights": rights,
        "permissions": permissions,
        "can_manage_space": can_manage_topics,
        "is_forum": group["is_forum"],
        "is_channel": group["is_channel"],
        "has_linked_chat": group["has_linked_chat"],
        "message_auto_delete_time": details["message_auto_delete_time"],
        "current_user_role": group["status"]["@type"],
        "remote_mutations_performed": false
    }))
}

pub fn inspect(
    library: &Path,
    root: &Path,
    chat: i64,
    max_pages: u32,
    locale: Locale,
) -> Result<Value, Box<dyn Error>> {
    if chat == 0 || !(1..=100).contains(&max_pages) {
        return Err(message("error.transfer_input").into());
    }
    with_session(library, root, false, locale, |client, _| {
        inspect_with(client, chat, max_pages, locale)
    })
}

pub(super) fn query(
    client: &mut impl Transport,
    request: Value,
    tag: &str,
    locale: Locale,
) -> Result<Value, Box<dyn Error>> {
    let mut request = request;
    request["@extra"] = tag.into();
    client.send(&request)?;
    wait_for(client, tag, locale)
}

fn integer(value: &Value) -> Result<i64, Box<dyn Error>> {
    value
        .as_i64()
        .ok_or_else(|| message("error.forum_response").into())
}

fn boolean(value: &Value) -> Result<bool, Box<dyn Error>> {
    value
        .as_bool()
        .ok_or_else(|| message("error.forum_response").into())
}

pub(super) fn inspect_with(
    client: &mut impl Transport,
    chat: i64,
    max_pages: u32,
    locale: Locale,
) -> Result<Value, Box<dyn Error>> {
    let details = query(
        client,
        json!({"@type":"getChat","chat_id":chat}),
        "forum_chat",
        locale,
    )?;
    if details["@type"] != "chat" || integer(&details["id"])? != chat {
        return Err(message("error.forum_response").into());
    }
    let kind = details["type"]["@type"]
        .as_str()
        .ok_or_else(|| message("error.forum_response"))?;
    let mut report = json!({"status":"inspected","chat_id":chat.to_string(),"chat_type":kind,
        "remote_mutations_performed":false,"media_transfer_tested":false,
        "topics":[],"scanned_pages":0,"topics_exhausted":false,"topics_stop_reason":"not_a_supergroup"});
    if kind != "chatTypeSupergroup" {
        return Ok(report);
    }
    let supergroup_id = integer(&details["type"]["supergroup_id"])?;
    if supergroup_id <= 0 {
        return Err(message("error.forum_response").into());
    }
    let group = query(
        client,
        json!({"@type":"getSupergroup","supergroup_id":supergroup_id}),
        "forum_group",
        locale,
    )?;
    if group["@type"] != "supergroup" || integer(&group["id"])? != supergroup_id {
        return Err(message("error.forum_response").into());
    }
    let is_channel = boolean(&group["is_channel"])?;
    if boolean(&details["type"]["is_channel"])? != is_channel {
        return Err(message("error.forum_response").into());
    }
    let full = query(
        client,
        json!({"@type":"getSupergroupFullInfo","supergroup_id":supergroup_id}),
        "forum_full",
        locale,
    )?;
    if full["@type"] != "supergroupFullInfo" {
        return Err(message("error.forum_response").into());
    }
    let membership = group["status"]["@type"]
        .as_str()
        .ok_or_else(|| message("error.forum_response"))?;
    let administrator = matches!(
        membership,
        "chatMemberStatusCreator" | "chatMemberStatusAdministrator"
    );
    let auto_delete = integer(&details["message_auto_delete_time"])?;
    if auto_delete < 0 {
        return Err(message("error.forum_response").into());
    }
    let is_forum = boolean(&group["is_forum"])?;
    report["supergroup_id"] = supergroup_id.to_string().into();
    report["is_channel"] = is_channel.into();
    report["is_forum"] = is_forum.into();
    report["has_linked_chat"] = boolean(&group["has_linked_chat"])?.into();
    report["linked_chat_id"] = integer(&full["linked_chat_id"])?.to_string().into();
    report["message_auto_delete_time"] = auto_delete.into();
    report["membership"] = membership.into();
    report["member_is_member"] = group["status"]["is_member"].clone();
    report["administrator_rights"] = json!({
        "can_manage_topics":group["status"]["rights"]["can_manage_topics"],
        "can_delete_messages":group["status"]["rights"]["can_delete_messages"]});
    report["default_permissions"] = json!({
        "can_create_topics":details["permissions"]["can_create_topics"],
        "can_send_documents":details["permissions"]["can_send_documents"]});
    report["restricted_permissions"] = json!({
        "can_create_topics":group["status"]["permissions"]["can_create_topics"],
        "can_send_documents":group["status"]["permissions"]["can_send_documents"]});
    // This field is available only to administrators. Do not turn a default
    // false observed by a regular member into a history accessibility claim.
    report["all_history_available_to_new_members"] = if administrator {
        boolean(&full["is_all_history_available"])?.into()
    } else {
        Value::Null
    };
    if !is_forum || is_channel {
        report["topics_stop_reason"] = if is_channel {
            "channel"
        } else {
            "forum_disabled"
        }
        .into();
        return Ok(report);
    }
    let mut topics = Vec::new();
    let mut identifiers = BTreeSet::new();
    let mut cursors = BTreeSet::new();
    let mut cursor = (0_i32, 0_i64, 0_i32);
    report["topics_stop_reason"] = "page_limit".into();
    for page in 1..=max_pages {
        cursors.insert(cursor);
        let response = query(
            client,
            json!({"@type":"getForumTopics","chat_id":chat,"query":"",
            "offset_date":cursor.0,"offset_message_id":cursor.1,"offset_forum_topic_id":cursor.2,"limit":100}),
            "forum_topics",
            locale,
        )?;
        if response["@type"] != "forumTopics" {
            return Err(message("error.forum_response").into());
        }
        let found = response["topics"]
            .as_array()
            .filter(|items| items.len() <= 100)
            .ok_or_else(|| message("error.forum_response"))?;
        report["scanned_pages"] = page.into();
        if found.is_empty() {
            report["topics_exhausted"] = true.into();
            report["topics_stop_reason"] = "empty_page".into();
            break;
        }
        for topic in found {
            let info = &topic["info"];
            let id = i32::try_from(integer(&info["forum_topic_id"])?)?;
            if id <= 0 || integer(&info["chat_id"])? != chat {
                return Err(message("error.forum_response").into());
            }
            if identifiers.insert(id) {
                topics.push(json!({"forum_topic_id":id.to_string(),
                    "name":info["name"].as_str().ok_or_else(|| message("error.forum_response"))?,
                    "is_closed":boolean(&info["is_closed"] )?,
                    "is_hidden":boolean(&info["is_hidden"] )?,
                    "is_general":boolean(&info["is_general"] )?}));
            }
        }
        let next = (
            i32::try_from(integer(&response["next_offset_date"])?)?,
            integer(&response["next_offset_message_id"])?,
            i32::try_from(integer(&response["next_offset_forum_topic_id"])?)?,
        );
        if next.0 < 0 || next.1 < 0 || next.2 < 0 {
            return Err(message("error.forum_response").into());
        }
        if cursors.contains(&next) {
            report["topics_stop_reason"] = "repeated_cursor".into();
            break;
        }
        cursor = next;
    }
    report["topics"] = topics.into();
    Ok(report)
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
            assert!(matches!(
                request["@type"].as_str(),
                Some(
                    "getChat"
                        | "getSupergroup"
                        | "getSupergroupFullInfo"
                        | "getForumTopics"
                        | "getChatMember"
                )
            ));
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

    fn script(administrator: bool, forum: bool, pages: Vec<Value>) -> Script {
        let status = if administrator {
            json!({"@type":"chatMemberStatusAdministrator","rights":{"can_manage_topics":true,"can_delete_messages":false}})
        } else {
            json!({"@type":"chatMemberStatusMember"})
        };
        let mut events = VecDeque::from([
            json!({"@type":"chat","@extra":"forum_chat","id":-100,"type":{"@type":"chatTypeSupergroup","supergroup_id":123,"is_channel":false},
                "message_auto_delete_time":0,"permissions":{"can_create_topics":false,"can_send_documents":true}}),
            json!({"@type":"supergroup","@extra":"forum_group","id":123,"is_channel":false,"is_forum":forum,"has_linked_chat":false,"status":status}),
            json!({"@type":"supergroupFullInfo","@extra":"forum_full","linked_chat_id":0,"is_all_history_available":false,
                "invite_link":{"invite_link":"private-invite-must-not-be-exported"}}),
        ]);
        events.extend(pages);
        Script {
            events,
            requests: Vec::new(),
        }
    }

    fn page(ids: &[i32], next: (i32, i64, i32)) -> Value {
        json!({"@type":"forumTopics","@extra":"forum_topics","total_count":999,
            "topics":ids.iter().map(|id| json!({"info":{"chat_id":-100,"forum_topic_id":id,"name":format!("目录 {id}"),"is_closed":false,"is_hidden":false,"is_general":*id==1}})).collect::<Vec<_>>(),
            "next_offset_date":next.0,"next_offset_message_id":next.1,"next_offset_forum_topic_id":next.2})
    }

    #[test]
    fn follows_short_overlapping_pages_without_mutations_or_private_invite_export()
    -> Result<(), Box<dyn Error>> {
        let mut client = script(
            true,
            true,
            vec![
                page(&[1], (10, 9_007_199_254_740_993, 1)),
                page(&[1, 2], (9, 400, 2)),
                page(&[], (0, 0, 0)),
            ],
        );
        let report = inspect_with(&mut client, -100, 10, Locale::En)?;
        assert_eq!(report["topics_exhausted"], true);
        assert_eq!(report["topics_stop_reason"], "empty_page");
        assert_eq!(report["scanned_pages"], 3);
        assert_eq!(report["topics"].as_array().ok_or("topics")?.len(), 2);
        assert_eq!(report["topics"][1]["forum_topic_id"], "2");
        assert_eq!(
            client.requests[4]["offset_message_id"],
            9_007_199_254_740_993_i64
        );
        assert_eq!(report["administrator_rights"]["can_manage_topics"], true);
        assert!(!report.to_string().contains("private-invite"));
        assert_eq!(report["remote_mutations_performed"], false);
        Ok(())
    }

    #[test]
    fn page_budget_and_repeated_cursor_never_claim_exhaustion() -> Result<(), Box<dyn Error>> {
        for (pages, budget, reason) in [
            (vec![page(&[1], (10, 20, 1))], 1, "page_limit"),
            (
                vec![page(&[1], (10, 20, 1)), page(&[1], (10, 20, 1))],
                10,
                "repeated_cursor",
            ),
        ] {
            let report = inspect_with(&mut script(false, true, pages), -100, budget, Locale::En)?;
            assert_eq!(report["topics_exhausted"], false);
            assert_eq!(report["topics_stop_reason"], reason);
            assert!(report["all_history_available_to_new_members"].is_null());
        }
        Ok(())
    }

    #[test]
    fn second_administrator_check_reports_rights_without_mutations() -> Result<(), Box<dyn Error>> {
        let events = VecDeque::from([
            json!({"@type":"chat","@extra":"admin_chat","id":-100,"type":{"@type":"chatTypeSupergroup","supergroup_id":123,"is_channel":false},"message_auto_delete_time":0}),
            json!({"@type":"supergroup","@extra":"admin_group","id":123,"is_channel":false,"is_forum":true,"has_linked_chat":false,"status":{"@type":"chatMemberStatusCreator","is_member":true}}),
            json!({"@type":"chatMember","@extra":"admin_member","member_id":{"@type":"messageSenderUser","user_id":77},"status":{"@type":"chatMemberStatusAdministrator","rights":{"can_manage_chat":true,"can_delete_messages":false,"can_manage_topics":true,"can_invite_users":true,"can_pin_messages":false}}}),
        ]);
        let mut client = Script {
            events,
            requests: Vec::new(),
        };
        let report = admin_check_with(&mut client, -100, 77, Locale::En)?;
        assert_eq!(report["role"], "chatMemberStatusAdministrator");
        assert_eq!(report["is_member"], true);
        assert_eq!(report["can_manage_space"], true);
        assert_eq!(report["rights"]["can_manage_topics"], true);
        assert_eq!(report["remote_mutations_performed"], false);
        assert_eq!(client.requests.len(), 3);
        assert!(client.requests.iter().all(|request| matches!(
            request["@type"].as_str(),
            Some("getChat" | "getSupergroup" | "getChatMember")
        )));
        Ok(())
    }

    #[test]
    fn nonforum_and_private_chat_skip_topic_queries() -> Result<(), Box<dyn Error>> {
        let mut client = script(false, false, vec![]);
        assert_eq!(
            inspect_with(&mut client, -100, 10, Locale::En)?["topics_stop_reason"],
            "forum_disabled"
        );
        assert_eq!(client.requests.len(), 3);
        let mut client = Script { requests: vec![], events: [json!({"@type":"chat","@extra":"forum_chat","id":42,"type":{"@type":"chatTypePrivate"}})].into() };
        assert_eq!(
            inspect_with(&mut client, 42, 10, Locale::En)?["topics_stop_reason"],
            "not_a_supergroup"
        );
        assert_eq!(client.requests.len(), 1);
        Ok(())
    }

    #[test]
    fn rejects_wrong_chat_and_invalid_pagination_metadata() -> Result<(), Box<dyn Error>> {
        for invalid in [
            {
                let mut p = page(&[1], (1, 2, 1));
                p["topics"][0]["info"]["chat_id"] = (-101).into();
                p
            },
            page(&[1], (-1, 2, 1)),
            {
                let mut p = page(&[1], (1, 2, 1));
                p["next_offset_message_id"] = "bad".into();
                p
            },
        ] {
            assert!(
                inspect_with(
                    &mut script(false, true, vec![invalid]),
                    -100,
                    10,
                    Locale::En
                )
                .is_err()
            );
        }
        let mut client = script(false, true, vec![]);
        client.events[0]["id"] = (-101).into();
        assert!(inspect_with(&mut client, -100, 10, Locale::En).is_err());
        assert_eq!(client.requests.len(), 1);

        let mut client = script(
            false,
            true,
            vec![json!({"@type":"error","@extra":"forum_topics",
            "code":403,"message":"private server details"})],
        );
        let error = inspect_with(&mut client, -100, 10, Locale::En)
            .err()
            .ok_or("permission error must be reported")?;
        let report = Locale::En.error_json(error.as_ref());
        assert_eq!(report["code"], "error.telegram_request");
        assert!(!report.to_string().contains("private server details"));
        Ok(())
    }
}
