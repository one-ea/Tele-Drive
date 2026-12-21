use std::{
    cell::RefCell,
    error::Error,
    ffi::{CStr, CString, c_char},
    fs::{self, File, OpenOptions},
    io::{self, IsTerminal, Write},
    mem::ManuallyDrop,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use crate::i18n::{Locale, message};
use crate::network::Config;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use libloading::Library;
use qrcode::{QrCode, render::unicode};
use serde_json::{Value, json};

mod forum;
mod health;
mod imports;
mod migration;
mod space;
mod transfer;
pub use forum::check_admin as check_space_admin;
pub use forum::inspect as inspect_forum;
pub use imports::{ImportRequest, download_imported, scan as scan_imports};
pub use migration::{copy_message as copy_remote_message, copy_multipart as copy_remote_multipart};
pub use space::ensure_topic as ensure_space_topic;
pub use space::initialize as initialize_space;
pub use space::sync_receipt_bindings;
pub use space::takeover as takeover_space;
pub use transfer::delete_remote_message;
pub use transfer::directory_target;
pub use transfer::directory_upload;
pub use transfer::discover_catalogue;
pub use transfer::discover_sync_snapshot;
pub use transfer::download_metadata;
pub use transfer::recovery::reconcile;
pub use transfer::replace_receipt as save_metadata;
pub use transfer::{DirectoryMultipartUpload, directory_multipart_upload};
pub use transfer::{RecoveryDownload, recovery_downloads};
pub use transfer::{RemoteRange, RemoteRangeRequest, remote_range};
pub use transfer::{
    download, download_encrypted, multipart_download, multipart_download_encrypted,
    multipart_upload, upload,
};

type NativeSend = unsafe extern "C" fn(i32, *const c_char);
type NativeReceive = unsafe extern "C" fn(f64) -> *const c_char;
type EventObserver = Arc<dyn Fn(&Value) + Send + Sync>;
type PromptCallback = dyn FnMut(&str) -> Result<String, Box<dyn Error>>;
type QrCallback = dyn FnMut(&str) -> Result<(), Box<dyn Error>>;

// A CLI invocation owns the single TDLib receive loop. Library unloading is
// deferred to process exit because TDLib has process-global worker threads.
struct Client {
    id: i32,
    send: NativeSend,
    receive: NativeReceive,
    _library: ManuallyDrop<Library>,
    closed: bool,
    state_root: Option<std::path::PathBuf>,
    observer: Option<EventObserver>,
    cancel: Option<Arc<AtomicBool>>,
}

/// Credentials needed to open the encrypted TDLib session. They live only in
/// process memory and are never written to the repository.
#[derive(Clone)]
pub struct SessionCredentials {
    pub api_id: i32,
    pub api_hash: String,
    pub passphrase: String,
}

/// Non-terminal session driver installed on the current thread.
///
/// The CLI commands below stay unchanged: when this driver is present,
/// `with_session` uses the supplied credentials and callbacks instead of the
/// interactive console, attaches the progress observer/cancel flag to the
/// native client, and skips the terminal check.
pub struct DesktopRuntime {
    pub credentials: SessionCredentials,
    pub prompt: Box<PromptCallback>,
    pub show_qr: Box<QrCallback>,
    pub observer: Option<EventObserver>,
    pub cancel: Option<Arc<AtomicBool>>,
}

thread_local! {
    static DESKTOP_RUNTIME: RefCell<Option<DesktopRuntime>> = const { RefCell::new(None) };
    static TERMINAL_CREDENTIALS: RefCell<Option<SessionCredentials>> = const { RefCell::new(None) };
}

/// Run `operation` with a desktop session driver active on this thread.
pub fn with_desktop_runtime<T>(
    runtime: DesktopRuntime,
    operation: impl FnOnce() -> Result<T, Box<dyn Error>>,
) -> Result<T, Box<dyn Error>> {
    DESKTOP_RUNTIME.with(|slot| *slot.borrow_mut() = Some(runtime));
    let result = operation();
    DESKTOP_RUNTIME.with(|slot| {
        slot.borrow_mut().take();
    });
    result
}

pub(crate) fn desktop_mode() -> bool {
    DESKTOP_RUNTIME.with(|slot| slot.borrow().is_some())
}

trait Transport {
    fn send(&mut self, request: &Value) -> Result<(), Box<dyn Error>>;
    fn receive(&mut self, timeout: f64) -> Result<Option<Value>, Box<dyn Error>>;
}

impl Transport for Client {
    fn send(&mut self, request: &Value) -> Result<(), Box<dyn Error>> {
        Client::send(self, request)
    }
    fn receive(&mut self, timeout: f64) -> Result<Option<Value>, Box<dyn Error>> {
        Client::receive(self, timeout)
    }
}

impl Client {
    fn open(path: &Path) -> Result<Self, Box<dyn Error>> {
        if !path.is_absolute() {
            return Err(message("error.tdlib_path").into());
        }
        let path = path.canonicalize()?;
        // SAFETY: The explicit library is trusted. Signatures match
        // td_json_client.h, and the library remains mapped for process lifetime.
        unsafe {
            let library = ManuallyDrop::new(Library::new(path)?);
            let execute = library
                .get::<unsafe extern "C" fn(*const c_char) -> *const c_char>(b"td_execute\0")?;
            execute(c"{\"@type\":\"setLogVerbosityLevel\",\"new_verbosity_level\":0}".as_ptr());
            let create = library.get::<unsafe extern "C" fn() -> i32>(b"td_create_client_id\0")?;
            let send = *library.get::<NativeSend>(b"td_send\0")?;
            let receive = *library.get::<NativeReceive>(b"td_receive\0")?;
            let id = create();
            Ok(Self {
                id,
                send,
                receive,
                _library: library,
                closed: false,
                state_root: None,
                observer: None,
                cancel: None,
            })
        }
    }

    fn send(&self, request: &Value) -> Result<(), Box<dyn Error>> {
        let bytes = CString::new(serde_json::to_vec(request)?)?;
        // SAFETY: TDLib copies the NUL-terminated request during this call.
        unsafe {
            (self.send)(self.id, bytes.as_ptr());
        }
        Ok(())
    }

    fn receive(&mut self, timeout: f64) -> Result<Option<Value>, Box<dyn Error>> {
        if self
            .cancel
            .as_ref()
            .is_some_and(|flag| flag.load(Ordering::Relaxed))
        {
            return Err(message("error.cancelled").into());
        }
        // SAFETY: This process has one receiver. Copy and parse the response
        // before any subsequent td_receive or td_execute call can invalidate it.
        let response = unsafe {
            let pointer = (self.receive)(timeout);
            if pointer.is_null() {
                return Ok(None);
            }
            serde_json::from_slice::<Value>(CStr::from_ptr(pointer).to_bytes())?
        };
        if response.get("@client_id").and_then(Value::as_i64) != Some(self.id as i64) {
            return Ok(None);
        }
        if let Some(observer) = &self.observer {
            observer(&response);
        }
        if auth_state(&response)
            .and_then(|state| state.get("@type"))
            .and_then(Value::as_str)
            == Some("authorizationStateClosed")
        {
            self.closed = true;
        }
        if let Some(root) = &self.state_root {
            health::observe(root, &response)?;
        }
        Ok(Some(response))
    }

    fn close(&mut self) -> Result<(), Box<dyn Error>> {
        if self.closed {
            return Ok(());
        }
        // A cancelled operation still needs a clean shutdown handshake.
        self.cancel = None;
        self.send(&json!({"@type": "close"}))?;
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline && !self.closed {
            self.receive(0.25)?;
        }
        if !self.closed {
            return Err(message("error.shutdown").into());
        }
        Ok(())
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        if !self.closed {
            let _ = self.close();
        }
    }
}

fn auth_state(response: &Value) -> Option<&Value> {
    match response.get("@type").and_then(Value::as_str)? {
        "updateAuthorizationState" => response.get("authorization_state"),
        kind if kind.starts_with("authorizationState") => Some(response),
        _ => None,
    }
}

fn parameters(api_id: i32, api_hash: &str, key: &str, database: &Path, files: &Path) -> Value {
    json!({
        "@type": "setTdlibParameters", "@extra": "init",
        "use_test_dc": false,
        "database_directory": database.to_string_lossy(),
        "files_directory": files.to_string_lossy(),
        "database_encryption_key": key,
        "use_file_database": true, "use_chat_info_database": true,
        "use_message_database": true, "use_secret_chats": false,
        "api_id": api_id, "api_hash": api_hash,
        "system_language_code": "zh-Hans", "device_model": "Tele-Drive CLI",
        "system_version": std::env::consts::OS, "application_version": env!("CARGO_PKG_VERSION")
    })
}

fn prompt_nonempty(prompt: &str) -> Result<String, Box<dyn Error>> {
    // rpassword's prompt path writes UTF-8 bytes directly to CONOUT$ on
    // Windows, where a legacy console code page garbles Chinese. Rust's
    // standard terminal writer handles Unicode without changing code pages.
    {
        let mut terminal = io::stderr().lock();
        terminal.write_all(prompt.as_bytes())?;
        terminal.flush()?;
    }
    let value = rpassword::read_password()?;
    if value.trim().is_empty() {
        return Err(message("error.empty_auth").into());
    }
    Ok(value)
}

fn lock_session(directory: &Path) -> Result<File, Box<dyn Error>> {
    fs::create_dir_all(directory)?;
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(directory.join("session.lock"))?;
    lock.try_lock().map_err(|_| message("error.session_busy"))?;
    Ok(lock)
}

pub fn login(
    library: &Path,
    root: &Path,
    phone: bool,
    locale: Locale,
) -> Result<Value, Box<dyn Error>> {
    with_session(library, root, phone, locale, |_, report| Ok(report))
}

fn terminal_runtime(
    locale: Locale,
) -> Result<(DesktopRuntime, Option<std::path::PathBuf>), Box<dyn Error>> {
    if let Some(credentials) = TERMINAL_CREDENTIALS.with(|slot| slot.borrow().clone()) {
        return Ok((
            DesktopRuntime {
                credentials,
                prompt: Box::new(|_| Err(message("error.authentication_required").into())),
                show_qr: Box::new(|_| Err(message("error.authentication_required").into())),
                observer: None,
                cancel: None,
            },
            None,
        ));
    }
    if !io::stdin().is_terminal() || !io::stderr().is_terminal() {
        return Err(message("error.terminal").into());
    }
    eprintln!("{}", locale.text("auth.hidden_input"));
    let api_id = match std::env::var("TELE_DRIVE_API_ID") {
        Ok(value) => value,
        Err(_) => prompt_nonempty(locale.text("prompt.api_id"))?,
    }
    .trim()
    .parse::<i32>()
    .map_err(|_| message("error.api_id"))?;
    if api_id <= 0 {
        return Err(message("error.api_id").into());
    }
    let api_hash = match std::env::var("TELE_DRIVE_API_HASH") {
        Ok(value) => value,
        Err(_) => prompt_nonempty(locale.text("prompt.api_hash"))?,
    };
    if api_hash.len() != 32 || !api_hash.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(message("error.api_hash").into());
    }
    let passphrase = prompt_nonempty(locale.text("prompt.database"))?;
    let qr_path = std::env::var_os("TELE_DRIVE_LOGIN_QR_FILE").map(std::path::PathBuf::from);
    let qr_target = qr_path.clone();
    let prompt = move |kind: &str| -> Result<String, Box<dyn Error>> {
        let key = match kind {
            "phone" => "prompt.phone",
            "code" => "prompt.code",
            "password" => "prompt.password",
            _ => "prompt.api_id",
        };
        prompt_nonempty(locale.text(key))
    };
    let show_qr = move |link: &str| -> Result<(), Box<dyn Error>> {
        let code = QrCode::new(link.as_bytes())?;
        if let Some(path) = &qr_target {
            write_qr_bitmap(&code, path)?;
        }
        eprintln!("{}", locale.text("auth.qr"));
        let stderr = io::stderr();
        let mut terminal = stderr.lock();
        writeln!(terminal, "{}", code.render::<unicode::Dense1x2>().build())?;
        Ok(())
    };
    let credentials = SessionCredentials {
        api_id,
        api_hash,
        passphrase,
    };
    TERMINAL_CREDENTIALS.with(|slot| *slot.borrow_mut() = Some(credentials.clone()));
    Ok((
        DesktopRuntime {
            credentials,
            prompt: Box::new(prompt),
            show_qr: Box::new(show_qr),
            observer: None,
            cancel: None,
        },
        qr_path,
    ))
}

fn with_session<T>(
    library: &Path,
    root: &Path,
    phone: bool,
    locale: Locale,
    operation: impl FnOnce(&mut Client, Value) -> Result<T, Box<dyn Error>>,
) -> Result<T, Box<dyn Error>> {
    // Validate configuration and resolve secret references before creating a
    // client. A broken explicit proxy must never fall back to a direct login.
    let network = Config::load(root)?;
    let cache_policy = crate::cache::policy(root)?;
    let network_request = network.request()?;
    let desktop = DESKTOP_RUNTIME.with(|slot| slot.borrow().is_some());
    if desktop {
        DESKTOP_RUNTIME.with(|slot| {
            let mut borrowed = slot.borrow_mut();
            let Some(runtime) = borrowed.as_mut() else {
                return Err(message("error.authentication_required").into());
            };
            session_with_runtime(
                library,
                root,
                phone,
                locale,
                runtime,
                None,
                network_request,
                cache_policy,
                operation,
            )
        })
    } else {
        let (mut runtime, terminal_qr) = terminal_runtime(locale)?;
        session_with_runtime(
            library,
            root,
            phone,
            locale,
            &mut runtime,
            terminal_qr,
            network_request,
            cache_policy,
            operation,
        )
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "Session setup parameters are explicit"
)]
fn session_with_runtime<T>(
    library: &Path,
    root: &Path,
    phone: bool,
    locale: Locale,
    runtime: &mut DesktopRuntime,
    terminal_qr: Option<std::path::PathBuf>,
    network_request: Value,
    cache_policy: crate::cache::Policy,
    operation: impl FnOnce(&mut Client, Value) -> Result<T, Box<dyn Error>>,
) -> Result<T, Box<dyn Error>> {
    let key = STANDARD.encode(runtime.credentials.passphrase.as_bytes());
    let session_root = root.join("telegram");
    let _lock = lock_session(&session_root)?;
    let session_root = session_root.canonicalize()?;
    let database = session_root.join("database");
    let files = session_root.join("files");
    fs::create_dir_all(&database)?;
    fs::create_dir_all(&files)?;
    let mut client = Client::open(library)?;
    client.state_root = Some(session_root.clone());
    client.observer = runtime.observer.clone();
    client.cancel = runtime.cancel.clone();
    let mut params = parameters(
        runtime.credentials.api_id,
        &runtime.credentials.api_hash,
        &key,
        &database,
        &files,
    );
    params["system_language_code"] = locale.tag().into();
    let result = authenticate(
        &mut client,
        &params,
        phone,
        locale,
        &network_request,
        &mut *runtime.prompt,
        &mut *runtime.show_qr,
    )
    .and_then(|report| operation(&mut client, report));
    let maintenance = (|| -> Result<(), Box<dyn Error>> {
        if let Some(budget) = cache_policy.download_budget_bytes {
            crate::cache::maintain(root, Some(budget))?;
        }
        if result.is_ok() {
            let repository_policy = tele_drive_core::MaintenancePolicy {
                upload_staging_max_age_seconds: cache_policy.upload_staging_max_age_seconds,
                upload_staging_budget_bytes: cache_policy.upload_staging_budget_bytes,
                trash_max_age_seconds: cache_policy.trash_max_age_seconds,
                trash_max_bytes: cache_policy.trash_max_bytes,
            };
            let configured = repository_policy.upload_staging_max_age_seconds.is_some()
                || repository_policy.upload_staging_budget_bytes.is_some()
                || repository_policy.trash_max_age_seconds.is_some()
                || repository_policy.trash_max_bytes.is_some();
            if configured && let Ok(mut engine) = tele_drive_core::Engine::open(root) {
                engine.maintain(&repository_policy)?;
            }
            if let Some(max_age) = cache_policy.upload_staging_max_age_seconds {
                crate::cache::prune_staging(root, max_age)?;
            }
        }
        if let Some(budget) = cache_policy.tdlib_budget_bytes.filter(|_| result.is_ok()) {
            client.send(&json!({"@type":"optimizeStorage","@extra":"cache_optimize",
                "size":budget,"ttl":i32::MAX,"count":i32::MAX,"immunity_delay":0,
                "file_types":[{"@type":"fileTypeDocument"}],"chat_ids":[],"exclude_chat_ids":[],
                "return_deleted_file_statistics":true,"chat_limit":0}))?;
            transfer::wait_for(&mut client, "cache_optimize", locale)?;
        }
        Ok(())
    })();
    let shutdown = client.close();
    if let Some(path) = terminal_qr {
        let _ = fs::remove_file(path);
    }
    let result = result?;
    maintenance?;
    shutdown?;
    Ok(result)
}

fn authenticate(
    client: &mut Client,
    params: &Value,
    phone: bool,
    locale: Locale,
    network: &Value,
    prompt: &mut PromptCallback,
    show_qr: &mut QrCallback,
) -> Result<Value, Box<dyn Error>> {
    // Queue the route before initialization. TDLib processes these requests
    // while creating its networking layer, before authentication requests.
    client.send(network)?;
    authenticate_localized(client, params, phone, locale, true, prompt, show_qr)
}

fn write_qr_bitmap(code: &QrCode, path: &Path) -> Result<(), Box<dyn Error>> {
    // Render directly from the QR matrix. Console wrapping, font widths and
    // legacy code pages cannot alter the exported pixels.
    let pixels = code
        .render::<char>()
        .module_dimensions(1, 1)
        .dark_color('1')
        .light_color('0')
        .build();
    let rows: Vec<_> = pixels.lines().collect();
    let size = rows.len();
    if size == 0 || rows.iter().any(|row| row.len() != size) {
        return Err(message("error.qr_link").into());
    }
    let parent = path
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let mut temporary = tempfile::NamedTempFile::new_in(parent)?;
    writeln!(temporary, "P1\n{size} {size}")?;
    for row in rows {
        for byte in row.bytes() {
            write!(temporary, "{} ", char::from(byte))?;
        }
        writeln!(temporary)?;
    }
    temporary.as_file().sync_all()?;
    temporary.persist(path)?;
    Ok(())
}

/// Render a Telegram login link as a standalone SVG image for the desktop UI.
pub fn qr_svg(link: &str) -> Result<String, Box<dyn Error>> {
    let code = QrCode::new(link.as_bytes())?;
    let matrix = code
        .render::<char>()
        .module_dimensions(1, 1)
        .dark_color('1')
        .light_color('0')
        .build();
    let rows: Vec<_> = matrix.lines().collect();
    let size = rows.len();
    if size == 0 || rows.iter().any(|row| row.len() != size) {
        return Err(message("error.qr_link").into());
    }
    const QUIET: usize = 4;
    let total = size + QUIET * 2;
    let mut path = String::new();
    for (y, row) in rows.iter().enumerate() {
        for (x, cell) in row.chars().enumerate() {
            if cell == '1' {
                use std::fmt::Write as _;
                let _ = write!(path, "M{} {}h1v1h-1z", x + QUIET, y + QUIET);
            }
        }
    }
    Ok(format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {total} {total}\" shape-rendering=\"crispEdges\" role=\"img\" aria-label=\"Telegram login QR code\"><rect width=\"{total}\" height=\"{total}\" fill=\"#ffffff\"/><path d=\"{path}\" fill=\"#0f172a\"/></svg>"
    ))
}

fn authenticate_localized(
    client: &mut impl Transport,
    params: &Value,
    phone: bool,
    locale: Locale,
    mut network_pending: bool,
    mut prompt: impl FnMut(&str) -> Result<String, Box<dyn Error>>,
    mut show_qr: impl FnMut(&str) -> Result<(), Box<dyn Error>>,
) -> Result<Value, Box<dyn Error>> {
    client.send(&json!({"@type": "getAuthorizationState"}))?;
    let mut deadline = Instant::now() + Duration::from_secs(300);
    let mut last_state = None;
    let mut retry_state = None;
    let mut attempts = 0;
    let mut ready = false;
    let mut parameters_sent = false;
    let mut pending_state = None;
    let mut connection = None;
    let network_deadline = Instant::now() + Duration::from_secs(30);
    while Instant::now() < deadline {
        if network_pending && Instant::now() >= network_deadline {
            return Err(message("error.proxy_apply").into());
        }
        let response = if let Some(state) = retry_state.take() {
            state
        } else if let Some(response) = client.receive(0.5)? {
            response
        } else {
            continue;
        };
        if response.get("@extra").and_then(Value::as_str) == Some("network") {
            let valid = response["@type"] == "ok"
                || (response["@type"] == "addedProxy" && response["is_enabled"] == true);
            if !valid {
                return Err(message("error.proxy_apply").into());
            }
            network_pending = false;
            retry_state = pending_state.take();
            continue;
        }
        if let Some(state) = connection_state(&response) {
            if connection != Some(state) {
                eprintln!("{}", locale.text(state));
                connection = Some(state);
            }
            continue;
        }
        if response.get("@type").and_then(Value::as_str) == Some("error") {
            let code = response
                .get("code")
                .and_then(Value::as_i64)
                .unwrap_or_default();
            // Classify exact native errors without copying diagnostic text,
            // which may contain paths or authentication material.
            let native_message = response["message"].as_str().unwrap_or_default();
            if native_message == "API_ID_INVALID" {
                return Err(message("error.api_credentials").into());
            }
            if response["@extra"] == "init"
                || (last_state
                    .as_ref()
                    .and_then(|state: &Value| state["@type"].as_str())
                    == Some("authorizationStateWaitTdlibParameters")
                    && response["@extra"] == "auth")
            {
                return Err(message(initialization_error(native_message))
                    .with_code(code)
                    .into());
            }
            // Do not echo server messages, which can include authentication data.
            if response.get("@extra").and_then(Value::as_str) == Some("auth")
                && code == 400
                && attempts < 3
                && last_state.as_ref().is_some_and(|state| {
                    matches!(
                        state["@type"].as_str(),
                        Some("authorizationStateWaitCode" | "authorizationStateWaitPassword")
                    ) || (phone && state["@type"] == "authorizationStateWaitPhoneNumber")
                })
            {
                attempts += 1;
                eprintln!("{}", locale.text("auth.retry"));
                retry_state = last_state.take();
                if retry_state.is_some() {
                    continue;
                }
            }
            return Err(message("error.telegram_request").with_code(code).into());
        }
        if ready && response.get("@extra").and_then(Value::as_str) == Some("me") {
            if response.get("@type").and_then(Value::as_str) != Some("user") {
                return Err(message("error.account_response").into());
            }
            return Ok(
                json!({"authenticated": true, "user_id": response.get("id"), "session_saved": true}),
            );
        }
        let Some(state) = auth_state(&response) else {
            continue;
        };
        if matches!(
            state["@type"].as_str(),
            Some(
                "authorizationStateClosed"
                    | "authorizationStateClosing"
                    | "authorizationStateLoggingOut"
            )
        ) {
            return Err(message("error.session_closed").into());
        }
        if network_pending && state["@type"] != "authorizationStateWaitTdlibParameters" {
            pending_state = Some(state.clone());
            continue;
        }
        if state["@type"] == "authorizationStateWaitTdlibParameters" && parameters_sent {
            continue;
        }
        if last_state.as_ref() == Some(state) {
            continue;
        }
        last_state = Some(state.clone());
        deadline = Instant::now() + Duration::from_secs(300);
        match state.get("@type").and_then(Value::as_str) {
            Some("authorizationStateWaitTdlibParameters") => {
                client.send(params)?;
                parameters_sent = true;
            }
            Some("authorizationStateWaitPhoneNumber") => {
                if phone {
                    let number = prompt("phone")?;
                    client.send(&json!({"@type":"setAuthenticationPhoneNumber", "@extra":"auth", "phone_number":number, "settings":null}))?;
                } else {
                    client.send(&json!({"@type":"requestQrCodeAuthentication", "@extra":"auth", "other_user_ids":[]}))?;
                }
            }
            Some("authorizationStateWaitOtherDeviceConfirmation") => {
                let link = state
                    .get("link")
                    .and_then(Value::as_str)
                    .ok_or_else(|| message("error.qr_link"))?;
                show_qr(link)?;
            }
            Some("authorizationStateWaitCode") => {
                let code = prompt("code")?;
                client.send(
                    &json!({"@type":"checkAuthenticationCode", "@extra":"auth", "code":code}),
                )?;
            }
            Some("authorizationStateWaitPassword") => {
                let password = prompt("password")?;
                client.send(&json!({"@type":"checkAuthenticationPassword", "@extra":"auth", "password":password}))?;
            }
            Some("authorizationStateReady") => {
                ready = true;
                client.send(&json!({"@type":"getMe", "@extra":"me"}))?;
            }
            Some(
                "authorizationStateClosed"
                | "authorizationStateClosing"
                | "authorizationStateLoggingOut",
            ) => return Err(message("error.session_closed").into()),
            Some(_) | None => {
                return Err(message("error.auth_step").into());
            }
        }
    }
    Err(message(if network_pending {
        "error.proxy_apply"
    } else {
        "error.auth_timeout"
    })
    .into())
}

fn initialization_error(native_message: &str) -> &'static str {
    match native_message {
        "Wrong database encryption key" => "error.database_key",
        "Strings must be encoded in UTF-8" => "error.init_encoding",
        "System language code must be non-empty"
        | "Device model must be non-empty"
        | "Application version must be non-empty" => "error.init_parameters",
        text if text.starts_with("Valid api_id must be provided")
            || text.starts_with("Valid api_hash must be provided") =>
        {
            "error.api_credentials"
        }
        text if text.starts_with("Can't init database in the directory")
            || text.starts_with("Can't init files directory") =>
        {
            "error.session_directory"
        }
        _ => "error.tdlib_init",
    }
}

fn connection_state(response: &Value) -> Option<&'static str> {
    if response["@type"] != "updateConnectionState" {
        return None;
    }
    match response["state"]["@type"].as_str()? {
        "connectionStateWaitingForNetwork" => Some("network.waiting"),
        "connectionStateConnectingToProxy" => Some("network.proxy"),
        "connectionStateConnecting" => Some("network.connecting"),
        "connectionStateUpdating" => Some("network.updating"),
        "connectionStateReady" => Some("network.ready"),
        _ => None,
    }
}

pub fn check_proxy(
    library: &Path,
    config: &Config,
    resolved_server: &str,
    timeout: Duration,
) -> Result<Value, Box<dyn Error>> {
    let mut proxy = config.proxy()?;
    if proxy.is_null() {
        return Ok(json!({"status":"not_tested", "reason":"direct_mode"}));
    }
    // This pinned testProxy implementation accepts an IP address. Reuse the
    // endpoint selected by the bounded DNS/TCP check for this diagnostic only.
    proxy["server"] = resolved_server
        .parse::<std::net::IpAddr>()?
        .to_string()
        .into();
    let temporary = tempfile::tempdir()?;
    let mut params = parameters(
        1,
        "00000000000000000000000000000000",
        "",
        temporary.path(),
        temporary.path(),
    );
    // Isolated, disposable client. Placeholder app values only satisfy local
    // initialization. No account authentication or existing session is used.
    // TDLib may write native metadata inside this disposable directory.
    for field in [
        "use_file_database",
        "use_chat_info_database",
        "use_message_database",
    ] {
        params[field] = false.into();
    }
    params["@extra"] = "probe_init".into();
    let mut client = Client::open(library)?;
    client.send(
        &json!({"@type":"addProxy", "proxy":proxy, "enable":true, "@extra":"probe_network"}),
    )?;
    client.send(&params)?;
    let result = probe_loop(&mut client, &proxy, timeout);
    let shutdown = client.close();
    let result = result?;
    shutdown?;
    Ok(result)
}

fn probe_loop(
    client: &mut impl Transport,
    proxy: &Value,
    timeout: Duration,
) -> Result<Value, Box<dyn Error>> {
    let deadline = Instant::now() + timeout + Duration::from_secs(5);
    let mut initialized = false;
    let mut applied = false;
    let mut sent = false;
    while Instant::now() < deadline {
        let Some(response) = client.receive(0.25)? else {
            continue;
        };
        let extra = response["@extra"].as_str().unwrap_or_default();
        if !["probe_init", "probe_network", "probe_test"].contains(&extra) {
            continue;
        }
        if response["@type"] == "error" {
            return Ok(
                json!({"status":"failed", "stage":extra, "telegram_code":response["code"].as_i64(), "account_authenticated":false}),
            );
        }
        match extra {
            "probe_init" if response["@type"] == "ok" => initialized = true,
            "probe_network"
                if response["@type"] == "addedProxy" && response["is_enabled"] == true =>
            {
                applied = true
            }
            "probe_test" if sent && response["@type"] == "ok" => {
                return Ok(
                    json!({"status":"passed", "scope":"telegram_proxy_request", "account_authenticated":false}),
                );
            }
            _ => return Err(message("error.proxy_apply").into()),
        }
        if initialized && applied && !sent {
            client.send(&json!({"@type":"testProxy", "proxy":proxy, "dc_id":2, "timeout":timeout.as_secs_f64(), "@extra":"probe_test"}))?;
            sent = true;
        }
    }
    Ok(
        json!({"status":"timeout", "stage":if sent { "probe_test" } else { "initialization" }, "account_authenticated":false}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn qr_svg_renders_a_square_module_matrix_with_quiet_zone() -> Result<(), Box<dyn Error>> {
        let link = "tg://login?token=synthetic-test-only";
        let svg = qr_svg(link)?;
        let code = QrCode::new(link.as_bytes())?;
        let matrix = code
            .render::<char>()
            .module_dimensions(1, 1)
            .dark_color('1')
            .light_color('0')
            .build();
        let (x, y) = matrix
            .lines()
            .enumerate()
            .find_map(|(y, row)| row.chars().position(|cell| cell == '1').map(|x| (x, y)))
            .ok_or("matrix has no dark module")?;
        assert!(svg.starts_with("<svg "));
        assert!(svg.contains("shape-rendering=\"crispEdges\""));
        assert!(svg.contains("fill=\"#0f172a\""));
        assert!(svg.contains(&format!("M{} {}h1v1h-1z", x + 4, y + 4)));
        assert!(svg.contains("role=\"img\""));
        Ok(())
    }

    #[test]
    fn qr_bitmap_is_square_and_preserves_the_encoder_matrix() -> Result<(), Box<dyn Error>> {
        let code = QrCode::new(b"synthetic-login-test-only")?;
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("qr.pbm");
        write_qr_bitmap(&code, &path)?;
        let data = fs::read_to_string(path)?;
        let mut tokens = data.split_whitespace();
        assert_eq!(tokens.next(), Some("P1"));
        let width = tokens.next().ok_or("missing width")?.parse::<usize>()?;
        let height = tokens.next().ok_or("missing height")?.parse::<usize>()?;
        assert_eq!(width, height);
        let values: Vec<_> = tokens.collect();
        assert_eq!(values.len(), width * height);
        assert!(values.iter().all(|value| matches!(*value, "0" | "1")));
        let expected = code
            .render::<char>()
            .module_dimensions(1, 1)
            .dark_color('1')
            .light_color('0')
            .build();
        assert_eq!(values.concat(), expected.lines().collect::<String>());
        assert!(values[..width * 4].iter().all(|value| *value == "0"));
        Ok(())
    }

    #[test]
    #[ignore = "Requires an isolated interactive console and synthetic input"]
    fn unicode_password_prompt_reads_hidden_input() -> Result<(), Box<dyn Error>> {
        let value = prompt_nonempty("中文口令提示 > ")?;
        assert_eq!(value, "synthetic-input-only");
        Ok(())
    }

    #[test]
    fn login_waits_for_proxy_ack_and_never_prompts_after_proxy_failure()
    -> Result<(), Box<dyn Error>> {
        let mut client = scripted(&[
            r#"{"@type":"authorizationStateWaitTdlibParameters"}"#,
            r#"{"@type":"authorizationStateWaitPhoneNumber"}"#,
            r#"{"@type":"addedProxy","@extra":"network","is_enabled":true}"#,
            r#"{"@type":"authorizationStateReady"}"#,
            r#"{"@type":"user","@extra":"me","id":42}"#,
        ])?;
        authenticate_localized(
            &mut client,
            &json!({"@type":"setTdlibParameters"}),
            true,
            Locale::En,
            true,
            |_| Ok("+12345".into()),
            |_| Err("unexpected QR".into()),
        )?;
        assert_eq!(client.requests[1]["@type"], "setTdlibParameters");
        assert_eq!(client.requests[2]["@type"], "setAuthenticationPhoneNumber");
        let mut client = scripted(&[
            r#"{"@type":"authorizationStateWaitPhoneNumber"}"#,
            r#"{"@type":"error","@extra":"network","code":400,"message":"private proxy secret"}"#,
        ])?;
        let error = authenticate_localized(
            &mut client,
            &json!({}),
            true,
            Locale::En,
            true,
            |_| Err("must not prompt".into()),
            |_| Err("must not show QR".into()),
        )
        .err()
        .ok_or("expected failure")?;
        let report = Locale::En.error_json(error.as_ref());
        assert_eq!(report["code"], "error.proxy_apply");
        assert!(!report.to_string().contains("private proxy secret"));
        assert_eq!(client.requests.len(), 1);
        Ok(())
    }

    #[test]
    fn proxy_test_waits_for_initialization_and_omits_native_error_text()
    -> Result<(), Box<dyn Error>> {
        let mut client = scripted(&[
            r#"{"@type":"addedProxy","@extra":"probe_network","is_enabled":true}"#,
            r#"{"@type":"ok","@extra":"probe_init"}"#,
            r#"{"@type":"error","@extra":"probe_test","code":400,"message":"private proxy secret"}"#,
        ])?;
        let result = probe_loop(
            &mut client,
            &json!({"@type":"proxy"}),
            Duration::from_secs(1),
        )?;
        assert_eq!(result["status"], "failed");
        assert_eq!(result["telegram_code"], 400);
        assert!(!result.to_string().contains("private proxy secret"));
        assert_eq!(client.requests.len(), 1);
        assert_eq!(client.requests[0]["@type"], "testProxy");
        assert_eq!(client.requests[0]["dc_id"], 2);
        Ok(())
    }

    fn authenticate_with(
        client: &mut impl Transport,
        params: &Value,
        phone: bool,
        prompt: impl FnMut(&str) -> Result<String, Box<dyn Error>>,
        show_qr: impl FnMut(&str) -> Result<(), Box<dyn Error>>,
    ) -> Result<Value, Box<dyn Error>> {
        authenticate_localized(client, params, phone, Locale::En, false, prompt, show_qr)
    }

    struct ScriptedTransport {
        responses: std::collections::VecDeque<Value>,
        requests: Vec<Value>,
    }

    impl Transport for ScriptedTransport {
        fn send(&mut self, request: &Value) -> Result<(), Box<dyn Error>> {
            self.requests.push(request.clone());
            Ok(())
        }
        fn receive(&mut self, _: f64) -> Result<Option<Value>, Box<dyn Error>> {
            self.responses
                .pop_front()
                .map(Some)
                .ok_or_else(|| "script exhausted before authentication completed".into())
        }
    }

    fn scripted(events: &[&str]) -> Result<ScriptedTransport, Box<dyn Error>> {
        Ok(ScriptedTransport {
            responses: events
                .iter()
                .map(|event| serde_json::from_str(event))
                .collect::<Result<_, _>>()?,
            requests: Vec::new(),
        })
    }

    #[test]
    fn delayed_initial_state_queries_do_not_initialize_twice() -> Result<(), Box<dyn Error>> {
        let mut client = ScriptedTransport { responses: [
            json!({"@type":"updateAuthorizationState","authorization_state":{"@type":"authorizationStateWaitTdlibParameters"}}),
            json!({"@type":"authorizationStateWaitTdlibParameters","@extra":"state-query","@client_id":1}),
            json!({"@type":"ok","@extra":"init"}),
            json!({"@type":"authorizationStateWaitPhoneNumber"}),
            json!({"@type":"authorizationStateReady"}),
            json!({"@type":"user","@extra":"me","id":42}),
        ].into(), requests:Vec::new() };
        authenticate_with(
            &mut client,
            &json!({"@type":"setTdlibParameters","@extra":"init"}),
            false,
            |_| Err("unexpected prompt".into()),
            |_| Ok(()),
        )?;
        assert_eq!(
            client
                .requests
                .iter()
                .filter(|request| request["@type"] == "setTdlibParameters")
                .count(),
            1
        );
        Ok(())
    }

    #[test]
    fn initialization_failures_are_correlated_and_classified_without_secret_text()
    -> Result<(), Box<dyn Error>> {
        for (native, expected) in [
            ("Wrong database encryption key", "error.database_key"),
            ("Strings must be encoded in UTF-8", "error.init_encoding"),
            (
                "Can't init database in the directory private-path",
                "error.session_directory",
            ),
            ("private diagnostic", "error.tdlib_init"),
        ] {
            let mut client = ScriptedTransport {
                responses: [
                    json!({"@type":"authorizationStateWaitPhoneNumber"}),
                    json!({"@type":"error","@extra":"init","code":400,"message":native}),
                ]
                .into(),
                requests: Vec::new(),
            };
            let error = authenticate_with(
                &mut client,
                &json!({}),
                false,
                |_| Err("unexpected prompt".into()),
                |_| Ok(()),
            )
            .err()
            .ok_or("expected failure")?;
            let report = Locale::En.error_json(error.as_ref());
            assert_eq!(report["code"], expected);
            assert!(!report.to_string().contains("private"));
        }
        Ok(())
    }

    #[test]
    fn initialization_and_qr_errors_are_not_retried_as_credential_input()
    -> Result<(), Box<dyn Error>> {
        for (state, expected) in [
            ("authorizationStateWaitTdlibParameters", "error.tdlib_init"),
            (
                "authorizationStateWaitPhoneNumber",
                "error.telegram_request",
            ),
        ] {
            let mut client = ScriptedTransport { responses: [
                json!({"@type":state}),
                json!({"@type":"error","@extra":"auth","code":400,"message":"private diagnostic"}),
            ].into(), requests:Vec::new() };
            let error = authenticate_with(
                &mut client,
                &json!({"@type":"setTdlibParameters"}),
                false,
                |_| Err("unexpected prompt".into()),
                |_| Err("unexpected QR".into()),
            )
            .err()
            .ok_or("expected failure")?;
            let report = Locale::En.error_json(error.as_ref());
            assert_eq!(report["code"], expected);
            assert!(!report.to_string().contains("private diagnostic"));
            assert_eq!(client.requests.len(), 2);
        }
        Ok(())
    }

    #[test]
    fn phone_code_retry_and_two_step_verification_reach_ready() -> Result<(), Box<dyn Error>> {
        let mut client = scripted(&[
            r#"{"@type":"authorizationStateWaitTdlibParameters"}"#,
            r#"{"@type":"authorizationStateWaitPhoneNumber"}"#,
            r#"{"@type":"authorizationStateWaitCode"}"#,
            r#"{"@type":"error","@extra":"auth","code":400,"message":"secret must not be echoed"}"#,
            r#"{"@type":"authorizationStateWaitPassword"}"#,
            r#"{"@type":"authorizationStateReady"}"#,
            r#"{"@type":"user","@extra":"me","id":42,"phone_number":"sensitive"}"#,
        ])?;
        let mut inputs = ["+123456789", "wrong", "correct", "two-step"].into_iter();
        let mut prompts = Vec::new();
        let report = authenticate_localized(
            &mut client,
            &json!({"@type":"setTdlibParameters"}),
            true,
            Locale::ZhCn,
            false,
            |prompt| {
                prompts.push(prompt.to_owned());
                inputs
                    .next()
                    .map(String::from)
                    .ok_or_else(|| "unexpected prompt".into())
            },
            |_| Err("unexpected QR request".into()),
        )?;
        assert_eq!(
            report,
            json!({"authenticated":true,"user_id":42,"session_saved":true})
        );
        assert_eq!(prompts, ["phone", "code", "code", "password"]);
        let kinds: Vec<_> = client
            .requests
            .iter()
            .filter_map(|request| request["@type"].as_str())
            .collect();
        assert_eq!(
            kinds,
            [
                "getAuthorizationState",
                "setTdlibParameters",
                "setAuthenticationPhoneNumber",
                "checkAuthenticationCode",
                "checkAuthenticationCode",
                "checkAuthenticationPassword",
                "getMe"
            ]
        );
        Ok(())
    }

    #[test]
    fn qr_refresh_and_existing_session_do_not_prompt_for_phone() -> Result<(), Box<dyn Error>> {
        let mut client = scripted(&[
            r#"{"@type":"authorizationStateWaitPhoneNumber"}"#,
            r#"{"@type":"authorizationStateWaitOtherDeviceConfirmation","link":"tg://login?token=first"}"#,
            r#"{"@type":"authorizationStateWaitOtherDeviceConfirmation","link":"tg://login?token=second"}"#,
            r#"{"@type":"authorizationStateReady"}"#,
            r#"{"@type":"user","@extra":"me","id":42}"#,
        ])?;
        let mut links = Vec::new();
        authenticate_with(
            &mut client,
            &json!({}),
            false,
            |_| Err("unexpected prompt".into()),
            |link| {
                links.push(link.to_owned());
                Ok(())
            },
        )?;
        assert_eq!(links, ["tg://login?token=first", "tg://login?token=second"]);
        assert_eq!(client.requests[1]["@type"], "requestQrCodeAuthentication");
        let mut resumed = scripted(&[
            r#"{"@type":"authorizationStateReady"}"#,
            r#"{"@type":"user","@extra":"me","id":42}"#,
        ])?;
        authenticate_with(
            &mut resumed,
            &json!({}),
            false,
            |_| Err("unexpected prompt".into()),
            |_| Err("unexpected QR".into()),
        )?;
        assert_eq!(resumed.requests.len(), 2);
        Ok(())
    }

    #[test]
    fn flood_wait_and_unsupported_states_fail_without_exposing_server_details()
    -> Result<(), Box<dyn Error>> {
        let mut client = scripted(&[
            r#"{"@type":"error","@extra":"auth","code":429,"message":"secret token"}"#,
        ])?;
        let error = authenticate_with(
            &mut client,
            &json!({}),
            false,
            |_| Err("unexpected".into()),
            |_| Ok(()),
        )
        .err()
        .ok_or("expected error")?;
        assert!(error.to_string().contains("429"));
        assert!(!error.to_string().contains("secret token"));
        assert_eq!(client.requests.len(), 1);
        let mut client = scripted(&[r#"{"@type":"authorizationStateWaitRegistration"}"#])?;
        assert!(
            authenticate_with(
                &mut client,
                &json!({}),
                false,
                |_| Err("unexpected".into()),
                |_| Ok(())
            )
            .is_err()
        );
        Ok(())
    }

    #[test]
    fn extracts_both_authorization_responses_and_updates() {
        let state = json!({"@type":"authorizationStateWaitPassword"});
        assert_eq!(auth_state(&state), Some(&state));
        let update = json!({"@type":"updateAuthorizationState", "authorization_state":state});
        assert_eq!(auth_state(&update), update.get("authorization_state"));
        assert!(auth_state(&json!({"@type":"updateFile"})).is_none());
    }

    #[test]
    fn initialization_uses_persistent_file_database_and_base64_key() {
        let request = parameters(
            12345,
            "test-app-hash",
            &STANDARD.encode("本机数据库密码"),
            Path::new("database"),
            Path::new("files"),
        );
        assert_eq!(request["use_test_dc"], false);
        assert_eq!(request["use_file_database"], true);
        assert_eq!(request["use_message_database"], true);
        assert_eq!(
            STANDARD
                .decode(
                    request["database_encryption_key"]
                        .as_str()
                        .unwrap_or_default()
                )
                .ok(),
            Some("本机数据库密码".as_bytes().to_vec())
        );
    }
}
