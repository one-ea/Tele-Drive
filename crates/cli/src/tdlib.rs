use std::{
    error::Error,
    ffi::{CStr, c_char},
    path::Path,
    time::{Duration, Instant},
};

use crate::i18n::message;
use libloading::{Library, Symbol};
use serde_json::{Value, json};

/// Calls only synchronous TDLib metadata requests. It never creates a client,
/// opens a session database, contacts Telegram, or accepts authentication data.
pub fn probe(path: &Path) -> Result<Value, Box<dyn Error>> {
    if !path.is_absolute() {
        return Err(message("error.tdlib_path").into());
    }
    let path = path.canonicalize()?;
    // SAFETY: The user explicitly supplies a trusted native library. The symbol
    // uses TDLib's documented C ABI. Each returned string is copied before the
    // next execute call, and all symbols are dropped before the library.
    unsafe {
        let library = Library::new(&path)?;
        let execute: Symbol<'_, unsafe extern "C" fn(*const c_char) -> *const c_char> =
            library.get(b"td_execute\0")?;
        let response = execute(c"{\"@type\":\"getOption\",\"name\":\"version\"}".as_ptr());
        if response.is_null() {
            return Err(message("error.tdlib_response").into());
        }
        let response: Value = serde_json::from_slice(CStr::from_ptr(response).to_bytes())?;
        if response.get("@type").and_then(Value::as_str) != Some("optionValueString") {
            return Err(message("error.tdlib_response").into());
        }
        let version = response
            .get("value")
            .and_then(Value::as_str)
            .ok_or_else(|| message("error.tdlib_response"))?;
        // Validate the entry points needed by the planned asynchronous adapter.
        library.get::<unsafe extern "C" fn() -> i32>(b"td_create_client_id\0")?;
        library.get::<unsafe extern "C" fn(i32, *const c_char)>(b"td_send\0")?;
        library.get::<unsafe extern "C" fn(f64) -> *const c_char>(b"td_receive\0")?;
        Ok(json!({"status": "loaded", "version": version, "library": path, "login_tested": false}))
    }
}

/// Verify the native client lifecycle without providing application credentials
/// or database parameters. Initial state must request TDLib parameters.
pub fn check_client(path: &Path) -> Result<Value, Box<dyn Error>> {
    let metadata = probe(path)?;
    let path = path.canonicalize()?;
    // SAFETY: Entry point types match td_json_client.h. Requests are static,
    // NUL-terminated JSON. Responses are copied before another native call.
    // This CLI owns the only receiver. Keep TDLib mapped for the rest of this
    // short-lived process because its process-global workers may outlive clients.
    unsafe {
        let library = std::mem::ManuallyDrop::new(Library::new(path)?);
        let execute: Symbol<'_, unsafe extern "C" fn(*const c_char) -> *const c_char> =
            library.get(b"td_execute\0")?;
        execute(c"{\"@type\":\"setLogVerbosityLevel\",\"new_verbosity_level\":0}".as_ptr());
        let create: Symbol<'_, unsafe extern "C" fn() -> i32> =
            library.get(b"td_create_client_id\0")?;
        let send: Symbol<'_, unsafe extern "C" fn(i32, *const c_char)> =
            library.get(b"td_send\0")?;
        let receive: Symbol<'_, unsafe extern "C" fn(f64) -> *const c_char> =
            library.get(b"td_receive\0")?;
        let client_id = create();
        send(client_id, c"{\"@type\":\"getAuthorizationState\"}".as_ptr());
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut initial_state = None;
        let mut close_requested = false;
        let mut closed = false;
        while Instant::now() < deadline {
            let pointer = receive(0.25);
            if pointer.is_null() {
                continue;
            }
            let response: Value = serde_json::from_slice(CStr::from_ptr(pointer).to_bytes())?;
            if response.get("@client_id").and_then(Value::as_i64) != Some(client_id as i64) {
                continue;
            }
            let state = if response.get("@type").and_then(Value::as_str)
                == Some("updateAuthorizationState")
            {
                response
                    .get("authorization_state")
                    .and_then(|state| state.get("@type"))
                    .and_then(Value::as_str)
            } else {
                response
                    .get("@type")
                    .and_then(Value::as_str)
                    .filter(|kind| kind.starts_with("authorizationState"))
            };
            if let Some(state) = state {
                if initial_state.is_none() {
                    initial_state = Some(state.to_owned());
                }
                if state == "authorizationStateClosed" {
                    closed = true;
                    break;
                }
                if !close_requested {
                    send(client_id, c"{\"@type\":\"close\"}".as_ptr());
                    close_requested = true;
                }
            }
        }
        if !closed {
            return Err(message("error.lifecycle_timeout").into());
        }
        if initial_state.as_deref() != Some("authorizationStateWaitTdlibParameters") {
            return Err(message("error.initial_state").into());
        }
        Ok(
            json!({"status": "passed", "native": metadata, "initial_authorization_state": initial_state, "closed": true, "credentials_supplied": false, "login_tested": false}),
        )
    }
}
