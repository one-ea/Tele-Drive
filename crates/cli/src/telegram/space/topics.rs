//! Recoverable top-level directory topic mappings, stored in the space receipt.

use super::*;

pub(super) fn validate_name(name: &str) -> Result<(), Box<dyn Error>> {
    if name.is_empty()
        || name.trim() != name
        || name.chars().count() > 80
        || matches!(name, "." | "..")
        || name
            .chars()
            .any(|c| c.is_control() || matches!(c, '/' | '\\'))
    {
        return Err(message("error.topic_name").into());
    }
    Ok(())
}

pub(super) fn ensure_with(
    client: &mut impl Transport,
    state: &mut Value,
    path: &Path,
    name: &str,
    locale: Locale,
) -> Result<Value, Box<dyn Error>> {
    validate_name(name)?;
    let chat = state["chat_id"]
        .as_str()
        .and_then(|v| v.parse::<i64>().ok())
        .filter(|id| *id < 0)
        .ok_or_else(|| message("error.receipt"))?;
    if state["status"] != "ready" {
        return Err(message("error.receipt").into());
    }
    if state.get("directories").is_none() {
        state["directories"] = json!({});
    }
    let key = name.to_lowercase();
    let directories = state["directories"]
        .as_object()
        .ok_or_else(|| message("error.receipt"))?;
    if let Some(existing) = directories.get(&key) {
        if existing["name"] != name {
            return Err(message("error.topic_name").into());
        }
    } else {
        let id = operation_id(path)?;
        // Keep the operation marker in the remote title until a remote index
        // provides a durable second source of identity.
        state["directories"][&key] = json!({"directory_id":id,"name":name,
            "topic_name":format!("{name} [{}]", &id[..24]),"status":"prepared"});
        replace_receipt(path, state)?;
    }
    let mapping = state["directories"][&key].clone();
    let id = mapping["directory_id"]
        .as_str()
        .filter(|id| id.len() == 64 && id.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or_else(|| message("error.receipt"))?;
    let title = format!("{name} [{}]", &id[..24]);
    if mapping["topic_name"] != title
        || !matches!(
            mapping["status"].as_str(),
            Some("prepared" | "creating" | "ready")
        )
    {
        return Err(message("error.receipt").into());
    }
    let info = if let Some(topic_id) = mapping.get("forum_topic_id") {
        let topic_id = topic_id
            .as_str()
            .and_then(|id| id.parse::<i32>().ok())
            .filter(|id| *id > 0)
            .ok_or_else(|| message("error.receipt"))?;
        let response = query(
            client,
            json!({"@type":"getForumTopic","chat_id":chat,"forum_topic_id":topic_id}),
            "directory_lookup",
            locale,
        )?;
        if response["@type"] != "forumTopic" || response["info"]["forum_topic_id"] != topic_id {
            return Err(message("error.forum_response").into());
        }
        response["info"].clone()
    } else {
        let report = inspect_with(client, chat, 100, locale)?;
        let topics = report["topics"]
            .as_array()
            .ok_or_else(|| message("error.forum_response"))?;
        let matches: Vec<_> = topics
            .iter()
            .filter(|topic| topic["name"] == title)
            .collect();
        match matches.as_slice() {
            [found] => {
                let topic_id = found["forum_topic_id"]
                    .as_str()
                    .and_then(|id| id.parse::<i32>().ok())
                    .filter(|id| *id > 0)
                    .ok_or_else(|| message("error.forum_response"))?;
                let response = query(
                    client,
                    json!({"@type":"getForumTopic","chat_id":chat,"forum_topic_id":topic_id}),
                    "directory_lookup",
                    locale,
                )?;
                if response["@type"] != "forumTopic"
                    || response["info"]["forum_topic_id"] != topic_id
                {
                    return Err(message("error.forum_response").into());
                }
                response["info"].clone()
            }
            [] if mapping["status"] == "prepared" && report["topics_exhausted"] == true => {
                state["directories"][&key]["status"] = "creating".into();
                replace_receipt(path, state)?;
                let response = query(
                    client,
                    json!({"@type":"createForumTopic","chat_id":chat,"name":title,"is_name_implicit":false,
                    "icon":{"@type":"forumTopicIcon","color":0x6FB9F0,"custom_emoji_id":"0"}}),
                    "directory_create",
                    locale,
                )?;
                if response["@type"] != "forumTopicInfo" {
                    return Err(message("error.forum_response").into());
                }
                response
            }
            _ => return Err(message("error.topic_unresolved").into()),
        }
    };
    let topic_id = info["forum_topic_id"]
        .as_i64()
        .filter(|id| *id > 0 && i32::try_from(*id).is_ok())
        .ok_or_else(|| message("error.forum_response"))?;
    if info["chat_id"] != chat
        || info["name"] != title
        || info["is_closed"] != false
        || info["is_general"] != false
        || info["is_hidden"] != false
    {
        return Err(message("error.topic_settings").into());
    }
    state["directories"][&key]["status"] = "ready".into();
    state["directories"][&key]["forum_topic_id"] = topic_id.to_string().into();
    replace_receipt(path, state)?;
    Ok(state["directories"][&key].clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    struct Script {
        replies: VecDeque<Value>,
        requests: Vec<Value>,
        fail_create: bool,
    }
    impl Transport for Script {
        fn send(&mut self, value: &Value) -> Result<(), Box<dyn Error>> {
            self.requests.push(value.clone());
            if self.fail_create && value["@type"] == "createForumTopic" {
                return Err("injected disconnect".into());
            }
            Ok(())
        }
        fn receive(&mut self, _: f64) -> Result<Option<Value>, Box<dyn Error>> {
            let mut value = self.replies.pop_front().ok_or("no reply")?;
            value["@extra"] = self.requests.last().ok_or("no request")?["@extra"].clone();
            Ok(Some(value))
        }
    }
    fn report(topics: Vec<Value>) -> Vec<Value> {
        vec![
            json!({"@type":"chat","id":-100,"type":{"@type":"chatTypeSupergroup","supergroup_id":123,"is_channel":false},"message_auto_delete_time":0}),
            json!({"@type":"supergroup","id":123,"is_channel":false,"is_forum":true,"has_linked_chat":false,"status":{"@type":"chatMemberStatusMember"}}),
            json!({"@type":"supergroupFullInfo","linked_chat_id":0}),
            json!({"@type":"forumTopics","topics":topics,"next_offset_date":1,"next_offset_message_id":1,"next_offset_forum_topic_id":2}),
            json!({"@type":"forumTopics","topics":[]}),
        ]
    }
    fn info(title: &str) -> Value {
        json!({"@type":"forumTopicInfo","chat_id":-100,"forum_topic_id":2,"name":title,"is_closed":false,"is_hidden":false,"is_general":false})
    }

    #[test]
    fn interrupted_creation_reconciles_and_reopen_reuses_mapping() -> Result<(), Box<dyn Error>> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("space.json");
        let mut state = json!({"status":"ready","chat_id":"-100"});
        let mut replies = report(vec![]);
        replies.truncate(4);
        let mut client = Script {
            replies: replies.into(),
            requests: vec![],
            fail_create: true,
        };
        assert!(ensure_with(&mut client, &mut state, &path, "文档", Locale::En).is_err());
        let mut state: Value = serde_json::from_slice(&fs::read(&path)?)?;
        assert_eq!(state["directories"]["文档"]["status"], "creating");
        let title = state["directories"]["文档"]["topic_name"]
            .as_str()
            .ok_or("title")?
            .to_owned();
        let mut replies = report(vec![json!({"info":info(&title)})]);
        replies.push(json!({"@type":"forumTopic","info":info(&title)}));
        let mut client = Script {
            replies: replies.into(),
            requests: vec![],
            fail_create: false,
        };
        let ready = ensure_with(&mut client, &mut state, &path, "文档", Locale::En)?;
        assert_eq!(ready["forum_topic_id"], "2");
        assert!(
            !client
                .requests
                .iter()
                .any(|v| v["@type"] == "createForumTopic")
        );
        let mut client = Script {
            replies: vec![json!({"@type":"forumTopic","info":info(&title)})].into(),
            requests: vec![],
            fail_create: false,
        };
        assert_eq!(
            ensure_with(&mut client, &mut state, &path, "文档", Locale::En)?,
            ready
        );
        assert_eq!(client.requests.len(), 1);
        Ok(())
    }

    #[test]
    fn unresolved_and_unavailable_topics_never_create_replacements() -> Result<(), Box<dyn Error>> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("space.json");
        let title = format!("Files [{}]", "a".repeat(24));
        let original = json!({"status":"ready","chat_id":"-100","directories":{"files":{"directory_id":"a".repeat(64),"name":"Files","topic_name":title,"status":"creating"}}});
        let mut state = original.clone();
        let mut replies = report(vec![]);
        replies.truncate(4);
        let mut client = Script {
            replies: replies.into(),
            requests: vec![],
            fail_create: false,
        };
        assert!(ensure_with(&mut client, &mut state, &path, "Files", Locale::En).is_err());
        assert!(
            !client
                .requests
                .iter()
                .any(|v| v["@type"] == "createForumTopic")
        );
        let mut state = original;
        state["directories"]["files"]["forum_topic_id"] = "2".into();
        let mut closed = info(&title);
        closed["is_closed"] = true.into();
        let mut client = Script {
            replies: vec![json!({"@type":"forumTopic","info":closed})].into(),
            requests: vec![],
            fail_create: false,
        };
        assert!(ensure_with(&mut client, &mut state, &path, "Files", Locale::En).is_err());
        assert_eq!(client.requests.len(), 1);
        for name in ["", "../x", "nested/folder", "..", " foo", "a\\b"] {
            assert!(validate_name(name).is_err());
        }
        Ok(())
    }
}
