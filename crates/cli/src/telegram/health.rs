//! Persist observed account and access states without native diagnostic text.

use crate::i18n::message;
use serde_json::{Value, json};
use std::{error::Error, path::Path};

pub(super) fn observe(root: &Path, response: &Value) -> Result<(), Box<dyn Error>> {
    let Some(state) = event(response) else {
        return Ok(());
    };
    let path = root.join("account-state.json");
    let mut snapshot = if path.exists() {
        serde_json::from_slice::<Value>(&std::fs::read(&path)?)?
    } else {
        json!({"version":1,"authorization":"unknown","restriction":"unknown","access":"unknown"})
    };
    let field = state["scope"]
        .as_str()
        .ok_or_else(|| message("error.integrity"))?;
    if snapshot[field] == state["state"] && snapshot["last_event"] == state {
        return Ok(());
    }
    snapshot[field] = state["state"].clone();
    snapshot["last_event"] = state;
    super::transfer::replace_receipt(&path, &snapshot)
}

fn event(response: &Value) -> Option<Value> {
    if response["@type"] == "updateFreezeState" {
        return response["is_frozen"].as_bool().map(|frozen| {
            json!({
                "scope":"restriction","state":if frozen {"frozen"} else {"unrestricted"},
                "freezing_date":response["freezing_date"],"deletion_date":response["deletion_date"]
            })
        });
    }
    if let Some(state) = super::auth_state(response) {
        let state = match state["@type"].as_str()? {
            "authorizationStateReady" => "ready",
            "authorizationStateWaitPhoneNumber"
            | "authorizationStateWaitCode"
            | "authorizationStateWaitPassword"
            | "authorizationStateWaitOtherDeviceConfirmation" => "authentication_required",
            "authorizationStateLoggingOut" => "logging_out",
            _ => return None,
        };
        return Some(json!({"scope":"authorization","state":state}));
    }
    if response["@type"] != "error" {
        return None;
    }
    let code = response["code"].as_i64()?;
    let text = response["message"].as_str().unwrap_or_default();
    let (scope, state) = if matches!(text, "USER_DEACTIVATED" | "USER_DEACTIVATED_BAN") {
        ("restriction", "deactivated")
    } else if matches!(
        text,
        "SESSION_REVOKED" | "SESSION_EXPIRED" | "AUTH_KEY_UNREGISTERED" | "AUTH_KEY_INVALID"
    ) || code == 401
    {
        ("authorization", "authentication_required")
    } else if text == "FROZEN_METHOD_INVALID" {
        ("restriction", "frozen")
    } else if code == 403 {
        ("access", "denied")
    } else if code == 404 {
        ("access", "not_found")
    } else if code == 429 {
        ("access", "rate_limited")
    } else {
        return None;
    };
    Some(json!({"scope":scope,"state":state,"native_code":code}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn state_survives_reopen_without_secrets_or_erasing_freeze_on_ready()
    -> Result<(), Box<dyn Error>> {
        let directory = tempfile::tempdir()?;
        observe(
            directory.path(),
            &json!({"@type":"updateFreezeState","is_frozen":true,"freezing_date":10,"deletion_date":20,"appeal_link":"private"}),
        )?;
        observe(
            directory.path(),
            &json!({"@type":"error","code":403,"message":"private server details"}),
        )?;
        observe(
            directory.path(),
            &json!({"@type":"authorizationStateReady"}),
        )?;
        let path = directory.path().join("account-state.json");
        let bytes = std::fs::read(&path)?;
        let state: Value = serde_json::from_slice(&bytes)?;
        assert_eq!(state["restriction"], "frozen");
        assert_eq!(state["authorization"], "ready");
        assert_eq!(state["access"], "denied");
        assert!(!String::from_utf8(bytes)?.contains("private"));
        observe(
            directory.path(),
            &json!({"@type":"error","code":401,"message":"SESSION_REVOKED"}),
        )?;
        let state: Value = serde_json::from_slice(&std::fs::read(path)?)?;
        assert_eq!(state["authorization"], "authentication_required");
        assert_eq!(state["restriction"], "frozen");
        Ok(())
    }
}
