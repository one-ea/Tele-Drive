use std::{
    collections::{HashMap, HashSet, VecDeque},
    io::Read,
    net::{TcpStream, ToSocketAddrs},
    path::{Path, PathBuf},
    process::Command,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Sender},
        Arc, Mutex, MutexGuard, OnceLock,
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tauri::{
    menu::{Menu, MenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    Emitter, Manager,
};
use tele_drive_cli::{
    desktop,
    i18n::{message as locale_message, Locale},
    recovery, telegram,
};

fn repository_root(data_dir: Option<String>, app: &tauri::AppHandle) -> PathBuf {
    data_dir
        .filter(|path| !path.trim().is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            app.path()
                .app_data_dir()
                .map(|path| path.join("repository"))
                .unwrap_or_else(|_| PathBuf::from(".tele-drive"))
        })
}

fn read_json(path: PathBuf) -> Option<serde_json::Value> {
    std::fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
}

fn write_json_atomic(root: &Path, name: &str, value: &Value) -> Result<(), String> {
    std::fs::create_dir_all(root).map_err(|error| error.to_string())?;
    let mut temporary = tempfile::NamedTempFile::new_in(root).map_err(|error| error.to_string())?;
    serde_json::to_writer_pretty(temporary.as_file_mut(), value)
        .map_err(|error| error.to_string())?;
    use std::io::Write;
    temporary
        .as_file_mut()
        .write_all(b"\n")
        .map_err(|error| error.to_string())?;
    temporary
        .as_file()
        .sync_all()
        .map_err(|error| error.to_string())?;
    for attempt in 0..20 {
        match temporary.persist(root.join(name)) {
            Ok(_) => return Ok(()),
            Err(error)
                if cfg!(windows)
                    && matches!(error.error.raw_os_error(), Some(5 | 32 | 33))
                    && attempt < 19 =>
            {
                temporary = error.file;
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(error) => return Err(error.error.to_string()),
        }
    }
    Ok(())
}

fn network_summary(root: &Path) -> serde_json::Value {
    let path = root.join("network.json");
    if !path.exists() {
        return serde_json::json!({"configured": false, "valid": true, "mode": "direct"});
    }
    let Some(value) = read_json(path) else {
        return serde_json::json!({"configured": true, "valid": false, "mode": "invalid"});
    };
    // Only the shape is reported. An unknown mode or a missing endpoint is
    // treated as an unusable configuration rather than echoed back.
    let mode = value.get("mode").and_then(|mode| mode.as_str());
    let usable = match mode {
        Some("direct") => true,
        Some("socks5" | "http") => {
            value
                .get("server")
                .and_then(|server| server.as_str())
                .is_some_and(|server| !server.is_empty())
                && value
                    .get("port")
                    .and_then(|port| port.as_u64())
                    .is_some_and(|port| port > 0)
        }
        _ => false,
    };
    if !usable {
        return serde_json::json!({"configured": true, "valid": false, "mode": "invalid"});
    }
    serde_json::json!({
        "configured": true,
        "valid": true,
        "mode": mode,
        "server": value.get("server").cloned().unwrap_or(serde_json::Value::Null),
        "port": value.get("port").cloned().unwrap_or(serde_json::Value::Null),
        // Only the presence of credential references is exposed. Environment
        // variable names and values never reach the renderer.
        "authentication": value.get("username_env").is_some() || value.get("secret_env").is_some()
    })
}

fn write_network_config(
    root: &Path,
    mode: &str,
    server: Option<&str>,
    port: Option<u16>,
) -> Result<serde_json::Value, String> {
    let value = match mode {
        "direct" => serde_json::json!({"mode": "direct"}),
        "socks5" | "http" => {
            let server = server
                .map(str::trim)
                .filter(|server| !server.is_empty())
                .ok_or_else(|| "代理服务器不能为空".to_string())?;
            let invalid = server.len() > 253
                || server.chars().any(|ch| {
                    ch.is_whitespace()
                        || ch.is_control()
                        || matches!(ch, '/' | '\\' | '@' | '?' | '#')
                })
                || server.contains("://")
                || (server.contains(':') && server.parse::<std::net::Ipv6Addr>().is_err());
            if invalid {
                return Err("代理服务器地址无效".into());
            }
            let port = port
                .filter(|port| *port > 0)
                .ok_or_else(|| "代理端口无效".to_string())?;
            serde_json::json!({"mode": mode, "server": server, "port": port})
        }
        _ => return Err("不支持的代理模式".into()),
    };
    write_json_atomic(root, "network.json", &value)?;
    Ok(network_summary(root))
}

fn remove_job_temporary_source(request: &Value) {
    if let Some(directory) = request["temporary_source_dir"].as_str() {
        let _ = std::fs::remove_dir_all(directory);
    }
}

fn normalized_path(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// Remove plaintext upload temporary directories that are not referenced by
/// a queued or running job. Called when a repository job queue is loaded and
/// after jobs finish, cancel or fail.
fn cleanup_upload_temporary_dirs(root: &Path, active: &HashSet<PathBuf>) {
    let temporary_root = root.join("telegram").join("uploads").join("tmp");
    let Ok(entries) = std::fs::read_dir(&temporary_root) else {
        return;
    };
    let active: HashSet<PathBuf> = active.iter().map(|path| normalized_path(path)).collect();
    for entry in entries.flatten() {
        let path = entry.path();
        if active.contains(&normalized_path(&path)) {
            continue;
        }
        match entry.file_type() {
            Ok(kind) if kind.is_dir() => {
                let _ = std::fs::remove_dir_all(&path);
            }
            Ok(_) => {
                let _ = std::fs::remove_file(&path);
            }
            Err(_) => {}
        }
    }
}

fn register_vault_key(root: &Path, key: [u8; 32]) {
    tele_drive_core::register_local_key(root, key);
}

fn unregister_vault_key(root: &Path) {
    tele_drive_core::unregister_local_key(root);
}

fn repository_busy_error() -> String {
    "repository_busy: 只读盘正在挂载或另一个进程正在占用本地仓库，请先卸载或关闭后重试".to_string()
}

fn open_engine(root: &Path) -> Result<tele_drive_core::Engine, String> {
    // Commands and the media stream handler can briefly overlap on the
    // process-wide repository lock. Wait for those short in-process openings
    // instead of surfacing a transient repository_busy failure. A lock held by
    // another process (or a long-lived mount) still fails after the bounded wait.
    const ATTEMPTS: usize = 8;
    for attempt in 0..ATTEMPTS {
        match tele_drive_core::Engine::open(root) {
            Ok(engine) => return Ok(engine),
            Err(tele_drive_core::Error::Busy) if attempt + 1 < ATTEMPTS => {
                std::thread::sleep(Duration::from_millis(15));
            }
            Err(tele_drive_core::Error::Busy) => return Err(repository_busy_error()),
            Err(other) => return Err(other.to_string()),
        }
    }
    Err(repository_busy_error())
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0)
}

// ---------------------------------------------------------------------------
// UI settings
// ---------------------------------------------------------------------------

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
struct UiSettings {
    locale: String,
    theme: String,
    close_to_tray: bool,
    mountpoint: String,
    tdlib_path: String,
    auto_start: bool,
    auto_mount: bool,
    file_view: String,
}

impl Default for UiSettings {
    fn default() -> Self {
        Self {
            locale: "auto".into(),
            theme: "system".into(),
            close_to_tray: true,
            mountpoint: "T:".into(),
            tdlib_path: String::new(),
            auto_start: false,
            auto_mount: false,
            file_view: "list".into(),
        }
    }
}

const AUTOSTART_VALUE_NAME: &str = "TeleDriveDesktop";

#[cfg(windows)]
fn set_windows_autostart_value(value_name: &str, enabled: bool) -> Result<(), String> {
    let key = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
    let output = if enabled {
        let executable = std::env::current_exe().map_err(|error| error.to_string())?;
        let command = format!("\"{}\"", executable.display());
        Command::new("reg")
            .args([
                "add", key, "/v", value_name, "/t", "REG_SZ", "/d", &command, "/f",
            ])
            .output()
            .map_err(|error| error.to_string())?
    } else {
        Command::new("reg")
            .args(["delete", key, "/v", value_name, "/f"])
            .output()
            .map_err(|error| error.to_string())?
    };
    if output.status.success() {
        return Ok(());
    }
    if !enabled {
        // Deleting a value that is already absent is the desired state.
        let query = Command::new("reg")
            .args(["query", key, "/v", value_name])
            .output()
            .map_err(|error| error.to_string())?;
        if !query.status.success() {
            return Ok(());
        }
    }
    Err(String::from_utf8_lossy(&output.stderr).trim().to_string())
}

#[cfg(not(windows))]
fn set_windows_autostart_value(_value_name: &str, _enabled: bool) -> Result<(), String> {
    Err("autostart is only supported on Windows".into())
}

fn set_autostart(enabled: bool) -> Result<(), String> {
    set_windows_autostart_value(AUTOSTART_VALUE_NAME, enabled)
}

fn read_ui_settings(root: &Path) -> UiSettings {
    read_json(root.join("ui-settings.json"))
        .and_then(|value| serde_json::from_value::<UiSettings>(value).ok())
        .unwrap_or_default()
}

fn resolve_locale(tag: &str) -> Locale {
    match tag.trim().to_ascii_lowercase().as_str() {
        "en" | "en-us" | "en-gb" => Locale::En,
        "zh-cn" | "zh" | "zh-hans" => Locale::ZhCn,
        _ => Locale::detect(&[]).unwrap_or(Locale::En),
    }
}

fn validate_mountpoint(mountpoint: &str) -> Result<String, String> {
    let trimmed = mountpoint.trim().to_ascii_uppercase();
    if trimmed.len() == 2 && trimmed.as_bytes()[0].is_ascii_alphabetic() && trimmed.ends_with(':') {
        Ok(trimmed)
    } else {
        Err("挂载点必须是盘符，例如 T:".into())
    }
}

const WINFSP_REPOSITORY_URL: &str = "https://github.com/winfsp/winfsp";
const WINFSP_DOWNLOAD_URL: &str = "https://winfsp.dev/";
const VC_RUNTIME_DOWNLOAD_URL: &str =
    "https://learn.microsoft.com/cpp/windows/latest-supported-vc-redist";
const WEBVIEW2_DOWNLOAD_URL: &str = "https://developer.microsoft.com/microsoft-edge/webview2/";

const VC_RUNTIME_DLLS: [&str; 3] = ["msvcp140.dll", "vcruntime140.dll", "vcruntime140_1.dll"];

fn missing_vc_runtime_in(system32: &Path, executable_dir: Option<&Path>) -> Vec<String> {
    VC_RUNTIME_DLLS
        .iter()
        .filter(|name| {
            !system32.join(name).is_file()
                && !executable_dir.is_some_and(|directory| directory.join(name).is_file())
        })
        .map(|name| (*name).to_string())
        .collect()
}

fn missing_vc_runtime_components() -> Vec<String> {
    let system_root = std::env::var_os("SystemRoot")
        .or_else(|| std::env::var_os("windir"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    let executable = std::env::current_exe().ok();
    missing_vc_runtime_in(
        &system_root.join("System32"),
        executable.as_deref().and_then(Path::parent),
    )
}

fn winfsp_runtime_library_path() -> Option<PathBuf> {
    let root = std::env::var_os("ProgramFiles(x86)")?;
    Some(
        PathBuf::from(root)
            .join("WinFsp")
            .join("bin")
            .join("winfsp-x64.dll"),
    )
}

fn winfsp_runtime_installed() -> bool {
    winfsp_runtime_library_path().is_some_and(|path| path.is_file())
}

#[cfg(windows)]
fn widen_wide(value: &std::ffi::OsStr) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    value.encode_wide().chain(std::iter::once(0)).collect()
}

#[cfg(windows)]
fn open_external_url(target: &str) -> Result<(), String> {
    use windows_sys::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};
    let verb = widen_wide(std::ffi::OsStr::new("open"));
    let url = widen_wide(std::ffi::OsStr::new(target));
    let result = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            verb.as_ptr(),
            url.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    if (result as usize) <= 32 {
        Err("open_external_failed".into())
    } else {
        Ok(())
    }
}

#[cfg(not(windows))]
fn open_external_url(_target: &str) -> Result<(), String> {
    Err("open_external_failed".into())
}

// ---------------------------------------------------------------------------
// Application state
// ---------------------------------------------------------------------------

struct LoginControl {
    sender: Sender<String>,
    cancel: Arc<AtomicBool>,
}

#[derive(Clone)]
struct StoredCredentials {
    creds: desktop::Credentials,
    tdlib_path: PathBuf,
    user_id: i64,
}

struct MountInfo {
    mountpoint: String,
    stop: Arc<AtomicBool>,
}

struct LocalRunControl {
    pause: AtomicBool,
    cancel: AtomicBool,
}

struct AppState {
    credentials: Mutex<Option<StoredCredentials>>,
    login: Mutex<Option<LoginControl>>,
    queue: Arc<JobQueue>,
    mount: Mutex<Option<MountInfo>>,
    ui: Mutex<UiSettings>,
    vault_key: Mutex<Option<[u8; 32]>>,
    local_runs: Mutex<HashMap<i64, Arc<LocalRunControl>>>,
}

// ---------------------------------------------------------------------------
// Remote job queue
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum JobState {
    Queued,
    Running,
    Completed,
    Failed,
    Cancelled,
}

#[derive(Clone, Serialize, Deserialize)]
struct RemoteJob {
    id: String,
    kind: String,
    title: String,
    path: Option<String>,
    state: JobState,
    phase: String,
    bytes_done: u64,
    bytes_total: u64,
    speed_bps: u64,
    eta_seconds: Option<u64>,
    error_code: Option<String>,
    error: Option<String>,
    created_at: u64,
    updated_at: u64,
    attempts: u32,
    open_on_complete: bool,
    result: Option<Value>,
    request: Value,
    root: String,
}

struct JobProgress {
    files: HashMap<i64, (u64, u64)>,
    last_time: Instant,
    last_done: u64,
    speed: f64,
    total_override: Option<u64>,
    cancel: Arc<AtomicBool>,
    phase: String,
}

#[derive(Default)]
struct QueueInner {
    jobs: Vec<RemoteJob>,
    pending: VecDeque<String>,
    active: Option<String>,
    progress: HashMap<String, JobProgress>,
    loaded_roots: HashSet<String>,
    next_seq: u64,
}

#[derive(Default)]
struct JobQueue {
    inner: Mutex<QueueInner>,
}

impl JobQueue {
    fn lock(&self) -> MutexGuard<'_, QueueInner> {
        self.inner.lock().unwrap_or_else(|error| error.into_inner())
    }

    fn jobs_path(root: &Path) -> PathBuf {
        root.join("telegram").join("desktop-jobs.json")
    }

    fn ensure_loaded(&self, root: &Path) {
        let root_key = root.to_string_lossy().to_string();
        let mut inner = self.lock();
        if !inner.loaded_roots.insert(root_key.clone()) {
            return;
        }
        let Some(value) = read_json(Self::jobs_path(root)) else {
            cleanup_upload_temporary_dirs(root, &HashSet::new());
            return;
        };
        let Ok(loaded) = serde_json::from_value::<Vec<RemoteJob>>(value) else {
            cleanup_upload_temporary_dirs(root, &HashSet::new());
            return;
        };
        let mut changed = false;
        for mut job in loaded {
            if job.root != root_key {
                continue;
            }
            if matches!(job.state, JobState::Queued | JobState::Running) {
                job.state = JobState::Failed;
                job.phase = "interrupted".into();
                job.error_code = Some("interrupted".into());
                job.error = Some("应用退出时任务被中断，可重试继续".into());
                job.updated_at = now_ms();
                changed = true;
            }
            if !inner.jobs.iter().any(|existing| existing.id == job.id) {
                inner.jobs.push(job);
            }
        }
        let active_temporary: HashSet<PathBuf> = inner
            .jobs
            .iter()
            .filter(|job| job.root == root_key)
            .filter(|job| matches!(job.state, JobState::Queued | JobState::Running))
            .filter_map(|job| job.request["temporary_source_dir"].as_str())
            .map(PathBuf::from)
            .collect();
        cleanup_upload_temporary_dirs(root, &active_temporary);
        if changed {
            let snapshot: Vec<_> = inner
                .jobs
                .iter()
                .filter(|job| job.root == root_key)
                .cloned()
                .collect();
            let _ = write_json_atomic(
                &root.join("telegram"),
                "desktop-jobs.json",
                &serde_json::to_value(snapshot).unwrap_or(Value::Null),
            );
        }
    }

    fn persist(&self, root: &Path, inner: &QueueInner) {
        let root_key = root.to_string_lossy().to_string();
        let snapshot: Vec<_> = inner
            .jobs
            .iter()
            .filter(|job| job.root == root_key)
            .cloned()
            .collect();
        let _ = write_json_atomic(
            &root.join("telegram"),
            "desktop-jobs.json",
            &serde_json::to_value(snapshot).unwrap_or(Value::Null),
        );
    }

    fn snapshot(&self, root: &Path) -> Vec<RemoteJob> {
        self.ensure_loaded(root);
        let inner = self.lock();
        let mut jobs: Vec<_> = inner
            .jobs
            .iter()
            .filter(|job| Path::new(&job.root) == root)
            .cloned()
            .collect();
        jobs.sort_by_key(|job| std::cmp::Reverse(job.created_at));
        jobs
    }

    fn enqueue(
        &self,
        root: &Path,
        kind: &str,
        title: &str,
        path: Option<String>,
        request: Value,
        open_on_complete: bool,
    ) -> Result<RemoteJob, String> {
        self.ensure_loaded(root);
        let mut inner = self.lock();
        inner.next_seq = inner.next_seq.wrapping_add(1);
        let id = format!("{}-{}", now_ms(), inner.next_seq);
        let timestamp = now_ms();
        let job = RemoteJob {
            id: id.clone(),
            kind: kind.into(),
            title: title.into(),
            path,
            state: JobState::Queued,
            phase: "queued".into(),
            bytes_done: 0,
            bytes_total: 0,
            speed_bps: 0,
            eta_seconds: None,
            error_code: None,
            error: None,
            created_at: timestamp,
            updated_at: timestamp,
            attempts: 0,
            open_on_complete,
            result: None,
            request,
            root: root.to_string_lossy().to_string(),
        };
        inner.jobs.push(job.clone());
        inner.pending.push_back(id);
        self.persist(root, &inner);
        Ok(job)
    }

    fn cancel(&self, job_id: &str) -> Result<RemoteJob, String> {
        let mut inner = self.lock();
        let root = inner
            .jobs
            .iter()
            .find(|job| job.id == job_id)
            .map(|job| PathBuf::from(&job.root))
            .ok_or_else(|| "任务不存在".to_string())?;
        let state = inner
            .jobs
            .iter()
            .find(|job| job.id == job_id)
            .map(|job| job.state.clone())
            .ok_or_else(|| "任务不存在".to_string())?;
        match state {
            JobState::Queued => {
                inner.pending.retain(|id| id != job_id);
                if let Some(job) = inner.jobs.iter_mut().find(|job| job.id == job_id) {
                    job.state = JobState::Cancelled;
                    job.phase = "cancelled".into();
                    job.error_code = Some("cancelled".into());
                    job.updated_at = now_ms();
                    remove_job_temporary_source(&job.request);
                }
            }
            JobState::Running => {
                if let Some(progress) = inner.progress.get(job_id) {
                    progress.cancel.store(true, Ordering::Relaxed);
                }
                if let Some(job) = inner.jobs.iter_mut().find(|job| job.id == job_id) {
                    job.phase = "cancelling".into();
                    job.updated_at = now_ms();
                }
            }
            _ => return Err("任务已结束，不能取消".into()),
        }
        self.persist(&root, &inner);
        inner
            .jobs
            .iter()
            .find(|job| job.id == job_id)
            .cloned()
            .ok_or_else(|| "任务不存在".to_string())
    }

    fn retry(&self, job_id: &str) -> Result<RemoteJob, String> {
        let mut inner = self.lock();
        let root = inner
            .jobs
            .iter()
            .find(|job| job.id == job_id)
            .map(|job| PathBuf::from(&job.root))
            .ok_or_else(|| "任务不存在".to_string())?;
        let job = inner
            .jobs
            .iter_mut()
            .find(|job| job.id == job_id)
            .ok_or_else(|| "任务不存在".to_string())?;
        if !matches!(job.state, JobState::Failed | JobState::Cancelled) {
            return Err("只有失败或已取消的任务可以重试".into());
        }
        job.state = JobState::Queued;
        job.phase = "queued".into();
        job.bytes_done = 0;
        job.bytes_total = 0;
        job.speed_bps = 0;
        job.eta_seconds = None;
        job.error_code = None;
        job.error = None;
        job.result = None;
        job.attempts = job.attempts.saturating_add(1);
        job.updated_at = now_ms();
        let job = job.clone();
        inner.pending.push_back(job_id.to_string());
        self.persist(&root, &inner);
        Ok(job)
    }

    fn observe(&self, job_id: &str, response: &Value) {
        if response["@type"] != "updateFile" {
            return;
        }
        let file = &response["file"];
        let Some(file_id) = file["id"].as_i64() else {
            return;
        };
        let size = file["size"]
            .as_u64()
            .or_else(|| file["expected_size"].as_u64())
            .unwrap_or(0);
        let mut inner = self.lock();
        let Some(kind) = inner
            .jobs
            .iter()
            .find(|job| job.id == job_id)
            .map(|job| job.kind.clone())
        else {
            return;
        };
        let Some(progress) = inner.progress.get_mut(job_id) else {
            return;
        };
        let value = if kind == "upload" {
            file["remote"]["uploaded_size"].as_u64().unwrap_or(0)
        } else {
            file["local"]["downloaded_size"].as_u64().unwrap_or(0)
        };
        progress
            .files
            .entry(file_id)
            .and_modify(|(current, current_size)| {
                *current = (*current).max(value);
                if size > 0 {
                    *current_size = size;
                }
            })
            .or_insert((value, size));
        let now = Instant::now();
        let elapsed = now.duration_since(progress.last_time).as_secs_f64();
        let raw_done: u64 = progress.files.values().map(|(value, _)| *value).sum();
        let total = progress
            .total_override
            .unwrap_or_else(|| progress.files.values().map(|(_, size)| *size).sum());
        let done = if total > 0 {
            raw_done.min(total)
        } else {
            raw_done
        };
        if elapsed >= 0.2 {
            let delta = done.saturating_sub(progress.last_done) as f64;
            let instant = delta / elapsed;
            progress.speed = if progress.speed <= 0.0 {
                instant
            } else {
                progress.speed * 0.6 + instant * 0.4
            };
            progress.last_done = done;
            progress.last_time = now;
        }
        let phase = match kind.as_str() {
            "upload" => {
                if !progress.files.is_empty() || done > 0 {
                    "uploading"
                } else {
                    "preparing"
                }
            }
            "download" => {
                if progress.files.is_empty() {
                    "reading_manifest"
                } else {
                    "downloading"
                }
            }
            _ => "restoring",
        };
        let eta_seconds = if progress.speed > 1.0 && total > done {
            Some(((total - done) as f64 / progress.speed).ceil() as u64)
        } else {
            None
        };
        let speed_bps = progress.speed.max(0.0) as u64;
        progress.phase = phase.into();
        if let Some(job) = inner.jobs.iter_mut().find(|job| job.id == job_id) {
            job.bytes_done = done;
            job.bytes_total = total;
            job.speed_bps = speed_bps;
            job.eta_seconds = eta_seconds;
            job.phase = phase.into();
            job.updated_at = now_ms();
        }
    }
}

fn file_sha256(path: &Path) -> Result<String, String> {
    use sha2::{Digest, Sha256};
    let mut input = std::fs::File::open(path).map_err(|error| error.to_string())?;
    let mut hasher = Sha256::new();
    let mut buffer = [0_u8; 65536];
    loop {
        let count = input.read(&mut buffer).map_err(|error| error.to_string())?;
        if count == 0 {
            break;
        }
        hasher.update(&buffer[..count]);
    }
    Ok(hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
}

fn safe_file_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|ch| {
            if matches!(ch, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') || ch.is_control()
            {
                '_'
            } else {
                ch
            }
        })
        .collect();
    let trimmed = cleaned.trim().trim_end_matches(['.', ' ']).to_string();
    if trimmed.is_empty() {
        "download.bin".into()
    } else {
        trimmed
    }
}

fn unique_destination(path: &Path) -> PathBuf {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let stem = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("download");
    let extension = path.extension().and_then(|extension| extension.to_str());
    for index in 2..10_000 {
        let name = match extension {
            Some(extension) => format!("{stem}-{index}.{extension}"),
            None => format!("{stem}-{index}"),
        };
        let candidate = parent.join(name);
        if !candidate.exists() {
            return candidate;
        }
    }
    parent.join(format!("{stem}-{}", now_ms()))
}

#[cfg(windows)]
fn reveal_in_explorer(path: &Path) {
    let argument = format!("/select,\"{}\"", path.display());
    let _ = Command::new("explorer.exe").arg(argument).spawn();
}

#[cfg(not(windows))]
fn reveal_in_explorer(_path: &Path) {}

fn failure_outcome(
    cancel: &AtomicBool,
    error: &(dyn std::error::Error + 'static),
    locale: Locale,
) -> Outcome {
    if cancel.load(Ordering::Relaxed) {
        return Outcome::Cancelled;
    }
    let report = locale.error_json(error);
    Outcome::Failed {
        code: report["code"]
            .as_str()
            .unwrap_or("error.operation")
            .to_string(),
        message: report["details"].as_str().unwrap_or_default().to_string(),
        result: None,
    }
}

enum Outcome {
    Done(Value),
    Failed {
        code: String,
        message: String,
        result: Option<Value>,
    },
    Cancelled,
}

fn finish_job(app: &tauri::AppHandle, job_id: &str, outcome: Outcome) {
    let state = app.state::<AppState>();
    let queue = state.queue.clone();
    let (log_level, log_outcome, log_code) = match &outcome {
        Outcome::Done(_) => ("info", "ok", None),
        Outcome::Failed { code, .. } => ("error", "failed", Some(code.clone())),
        Outcome::Cancelled => ("warn", "cancelled", Some("cancelled".to_string())),
    };
    let mut inner = queue.lock();
    inner.progress.remove(job_id);
    if inner.active.as_deref() == Some(job_id) {
        inner.active = None;
    }
    let mut root = None;
    let mut log_action = None;
    if let Some(job) = inner.jobs.iter_mut().find(|job| job.id == job_id) {
        root = Some(PathBuf::from(&job.root));
        log_action = Some(format!("desktop.{}", job.kind));
        job.updated_at = now_ms();
        match outcome {
            Outcome::Done(value) => {
                job.state = JobState::Completed;
                job.phase = "done".into();
                if job.bytes_total > 0 {
                    job.bytes_done = job.bytes_total;
                }
                job.speed_bps = 0;
                job.eta_seconds = None;
                job.error_code = None;
                job.error = None;
                job.result = Some(value);
            }
            Outcome::Failed {
                code,
                message,
                result,
            } => {
                job.state = JobState::Failed;
                job.phase = "failed".into();
                job.speed_bps = 0;
                job.eta_seconds = None;
                job.error_code = Some(code);
                job.error = Some(message);
                job.result = result;
            }
            Outcome::Cancelled => {
                job.state = JobState::Cancelled;
                job.phase = "cancelled".into();
                job.speed_bps = 0;
                job.eta_seconds = None;
                job.error_code = Some("cancelled".into());
                job.error = None;
            }
        }
    }
    if let Some(root) = &root {
        queue.persist(root, &inner);
    }
    let updated = inner.jobs.iter().find(|job| job.id == job_id).cloned();
    drop(inner);
    if let (Some(root), Some(action)) = (&root, &log_action) {
        let _ = tele_drive_cli::activity_log::append(
            root,
            log_level,
            action,
            log_outcome,
            log_code.as_deref(),
        );
    }
    if let Some(job) = updated {
        let _ = app.emit("remote-job-updated", &job);
    }
}

fn run_job(app: &tauri::AppHandle, job_id: &str) {
    let state = app.state::<AppState>();
    let queue = state.queue.clone();
    let job = {
        let mut inner = queue.lock();
        let Some(job) = inner.jobs.iter_mut().find(|job| job.id == job_id) else {
            return;
        };
        job.state = JobState::Running;
        job.phase = match job.kind.as_str() {
            "upload" => "preparing",
            "download" => "reading_manifest",
            "sync" => "preparing",
            "snapshot_pull" => "preparing",
            "backup_audit" => "preparing",
            _ => "restoring",
        }
        .into();
        job.updated_at = now_ms();
        let job = job.clone();
        let root = PathBuf::from(&job.root);
        let total_override = if job.kind == "upload" {
            job.request["source"]
                .as_str()
                .and_then(|source| std::fs::metadata(source).ok())
                .map(|metadata| metadata.len())
        } else {
            None
        };
        inner.progress.insert(
            job_id.to_string(),
            JobProgress {
                files: HashMap::new(),
                last_time: Instant::now(),
                last_done: 0,
                speed: 0.0,
                total_override,
                cancel: Arc::new(AtomicBool::new(false)),
                phase: job.phase.clone(),
            },
        );
        inner.active = Some(job_id.to_string());
        queue.persist(&root, &inner);
        job
    };
    let root = PathBuf::from(&job.root);
    let locale = resolve_locale(&read_ui_settings(&root).locale);
    let cancel = queue
        .lock()
        .progress
        .get(job_id)
        .map(|progress| progress.cancel.clone())
        .unwrap_or_default();
    let Some(stored) = state
        .credentials
        .lock()
        .ok()
        .and_then(|credentials| credentials.clone())
    else {
        finish_job(
            app,
            job_id,
            Outcome::Failed {
                code: "login_required".into(),
                message: "需要先登录 Telegram".into(),
                result: None,
            },
        );
        return;
    };
    let observer: desktop::Observer = {
        let queue = queue.clone();
        let id = job_id.to_string();
        Arc::new(move |response| queue.observe(&id, response))
    };
    let vault_key = state.vault_key.lock().ok().and_then(|key| *key);
    let outcome = match job.kind.as_str() {
        "upload" => {
            let source_text = job.request["source"]
                .as_str()
                .unwrap_or_default()
                .to_string();
            let source_path = PathBuf::from(&source_text);
            if !source_path.is_file() {
                if let Some(staging) = job.request["staging_path"].as_str() {
                    if let Some(parent) = source_path.parent() {
                        let _ = std::fs::create_dir_all(parent);
                    }
                    if let Ok(engine) = open_engine(&root) {
                        let _ = engine.export_staged(staging, &source_path);
                    }
                }
            }
            let logical = job.request["path"].as_str().unwrap_or_default();
            let part_size = job.request["part_size"].as_u64().unwrap_or(8 * 1024 * 1024);
            let space = root.join("telegram/space.json");
            let catalogue = root.join("telegram/catalogue.json");
            let uploads = root.join("telegram/uploads");
            let _ = std::fs::create_dir_all(&uploads);
            let receipt = uploads.join(format!("{job_id}.json"));
            let upload_result = desktop::store(
                &stored.tdlib_path,
                &root,
                &stored.creds,
                &space,
                &catalogue,
                logical,
                &receipt,
                Path::new(&source_text),
                part_size,
                vault_key.as_ref(),
                locale,
                Some(observer),
                Some(cancel.clone()),
            );
            remove_job_temporary_source(&job.request);
            match upload_result {
                Ok(value) => {
                    if let Some(staging) = job.request["staging_path"].as_str() {
                        let digest = if value["upload"]["encrypted"] == true {
                            value["upload"]["plaintext_sha256"].as_str()
                        } else {
                            value["upload"]["manifest"]["file_sha256"].as_str()
                        };
                        if let Some(digest) = digest {
                            if let Ok(mut engine) = open_engine(&root) {
                                let _ = engine.mark_staged_uploaded(staging, digest);
                            }
                        }
                    }
                    Outcome::Done(value)
                }
                Err(error) => {
                    if let Some(staging) = job.request["staging_path"].as_str() {
                        if let Ok(mut engine) = open_engine(&root) {
                            let code = locale.error_json(error.as_ref())["code"]
                                .as_str()
                                .unwrap_or("error.operation")
                                .to_string();
                            let _ = engine.mark_staged_failed(staging, &code);
                        }
                    }
                    failure_outcome(&cancel, error.as_ref(), locale)
                }
            }
        }
        "download" => {
            let expected = &job.request["expected"];
            let chat = expected["chat_id"].as_i64().unwrap_or(0);
            let message = expected["message_id"].as_i64().unwrap_or(0);
            let sha256 = expected["sha256"].as_str().unwrap_or_default();
            let content_sha256 = expected["content_sha256"].as_str().unwrap_or_default();
            let multipart = expected["multipart"].as_bool().unwrap_or(false);
            let encrypted = expected["encrypted"].as_bool().unwrap_or(false);
            let logical = job.request["path"].as_str().unwrap_or_default();
            let mut destination =
                PathBuf::from(job.request["destination"].as_str().unwrap_or_default());
            if destination.as_os_str().is_empty() {
                destination = root.join("downloads").join(safe_file_name(
                    logical.rsplit('/').next().unwrap_or("download.bin"),
                ));
            }
            if let Some(parent) = destination.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            if destination.exists() {
                if file_sha256(&destination)
                    .ok()
                    .is_some_and(|actual| actual.eq_ignore_ascii_case(content_sha256))
                {
                    if job.open_on_complete {
                        reveal_in_explorer(&destination);
                    }
                    finish_job(
                        app,
                        job_id,
                        Outcome::Done(json!({
                            "status": "verified_existing",
                            "destination": destination,
                            "sha256": content_sha256
                        })),
                    );
                    return;
                } else if job.open_on_complete {
                    destination = unique_destination(&destination);
                } else {
                    finish_job(
                        app,
                        job_id,
                        Outcome::Failed {
                            code: "error.conflict".into(),
                            message: "目标文件已存在，请选择其他位置".into(),
                            result: None,
                        },
                    );
                    return;
                }
            }
            match desktop::download_version(
                &stored.tdlib_path,
                &root,
                &stored.creds,
                chat,
                message,
                sha256,
                content_sha256,
                multipart,
                encrypted,
                vault_key.as_ref(),
                &destination,
                locale,
                Some(observer),
                Some(cancel.clone()),
            ) {
                Ok(mut value) => {
                    value["destination"] = json!(destination);
                    if job.open_on_complete {
                        reveal_in_explorer(&destination);
                    }
                    Outcome::Done(value)
                }
                Err(error) => failure_outcome(&cancel, error.as_ref(), locale),
            }
        }
        "restore" => {
            let package = PathBuf::from(job.request["package"].as_str().unwrap_or_default());
            let destination =
                PathBuf::from(job.request["destination"].as_str().unwrap_or_default());
            match desktop::restore(
                &stored.tdlib_path,
                &root,
                &stored.creds,
                &package,
                &destination,
                vault_key.as_ref(),
                locale,
                Some(observer),
                Some(cancel.clone()),
            ) {
                Ok(value) if value["status"] == "restored" => Outcome::Done(value),
                Ok(value) => Outcome::Failed {
                    code: "error.recovery_partial".into(),
                    message: "部分文件或目录未能恢复，请查看恢复报告".into(),
                    result: Some(value),
                },
                Err(error) => failure_outcome(&cancel, error.as_ref(), locale),
            }
        }
        "sync" => {
            let profile_id = job.request["profile_id"].as_i64().unwrap_or_default();
            let force_mass_delete = job.request["force_mass_delete"].as_bool().unwrap_or(false);
            let part_size = job.request["part_size"].as_u64().unwrap_or(8 * 1024 * 1024);
            match desktop::run_sync(
                &stored.tdlib_path,
                &root,
                &stored.creds,
                profile_id,
                force_mass_delete,
                part_size,
                vault_key.as_ref(),
                locale,
                Some(observer),
                Some(cancel.clone()),
            ) {
                Ok(value) => match value["status"].as_str() {
                    Some("completed") => Outcome::Done(value),
                    Some("needs_confirmation") => Outcome::Failed {
                        code: "error.sync_needs_confirmation".into(),
                        message: "批量删除需要确认".into(),
                        result: Some(value),
                    },
                    _ => Outcome::Failed {
                        code: "error.sync_partial".into(),
                        message: "同步未完全成功".into(),
                        result: Some(value),
                    },
                },
                Err(error) => failure_outcome(&cancel, error.as_ref(), locale),
            }
        }
        "migration" => {
            let bundle_path = job.request["bundle_path"]
                .as_str()
                .unwrap_or_default()
                .to_string();
            let part_size = job.request["part_size"].as_u64().unwrap_or(8 * 1024 * 1024);
            match desktop::run_migration(
                &stored.tdlib_path,
                &root,
                &stored.creds,
                Path::new(&bundle_path),
                part_size,
                vault_key.as_ref(),
                locale,
                Some(observer),
                Some(cancel.clone()),
            ) {
                Ok(value) if value["status"].as_str() == Some("completed") => Outcome::Done(value),
                Ok(value) => Outcome::Failed {
                    code: "error.migration_partial".into(),
                    message: "账号迁移未全部完成，重试会跳过已验证文件并续传".into(),
                    result: Some(value),
                },
                Err(error) => failure_outcome(&cancel, error.as_ref(), locale),
            }
        }
        "snapshot_pull" => {
            let watch_id = job.request["watch_id"].as_i64().unwrap_or_default();
            match desktop::run_snapshot_watch(
                &stored.tdlib_path,
                &root,
                &stored.creds,
                watch_id,
                locale,
                Some(observer),
                Some(cancel.clone()),
            ) {
                Ok(value) => Outcome::Done(value),
                Err(error) => failure_outcome(&cancel, error.as_ref(), locale),
            }
        }
        "backup_audit" => {
            let schedule_id = job.request["schedule_id"].as_i64().unwrap_or_default();
            match desktop::run_audit_schedule(
                &stored.tdlib_path,
                &root,
                &stored.creds,
                schedule_id,
                locale,
                Some(observer),
                Some(cancel.clone()),
            ) {
                Ok(value) => Outcome::Done(value),
                Err(error) => failure_outcome(&cancel, error.as_ref(), locale),
            }
        }
        _ => Outcome::Failed {
            code: "error.operation".into(),
            message: "未知任务类型".into(),
            result: None,
        },
    };
    finish_job(app, job_id, outcome);
}

fn spawn_sync_scheduler(app: tauri::AppHandle) {
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_secs(5));
        let state = app.state::<AppState>();
        let has_credentials = state
            .credentials
            .lock()
            .map(|credentials| credentials.is_some())
            .unwrap_or(false);
        if !has_credentials {
            continue;
        }
        let root = repository_root(None, &app);
        let now = now_ms() / 1000;
        let (profiles, watches, audits) = match open_engine(&root) {
            Ok(engine) => (
                engine.sync_profiles().unwrap_or_default(),
                engine.due_sync_snapshot_watches(now).unwrap_or_default(),
                engine.due_backup_audit_schedules(now).unwrap_or_default(),
            ),
            Err(_) => continue,
        };
        for profile in profiles {
            if !profile.enabled || !tele_drive_core::sync_profile_due(&profile, now) {
                continue;
            }
            let pending = state.queue.snapshot(&root).iter().any(|job| {
                job.kind == "sync"
                    && job.request["profile_id"].as_i64() == Some(profile.id)
                    && matches!(job.state, JobState::Queued | JobState::Running)
            });
            if pending {
                continue;
            }
            let request = json!({
                "profile_id": profile.id,
                "force_mass_delete": false,
                "part_size": 8 * 1024 * 1024,
                "auto": true
            });
            let _ = state
                .queue
                .enqueue(&root, "sync", &profile.name, None, request, false);
        }
        for watch in watches {
            let pending = state.queue.snapshot(&root).iter().any(|job| {
                job.kind == "snapshot_pull"
                    && job.request["watch_id"].as_i64() == Some(watch.id)
                    && matches!(job.state, JobState::Queued | JobState::Running)
            });
            if pending {
                continue;
            }
            let request = json!({
                "watch_id": watch.id,
                "auto": true
            });
            let _ = state
                .queue
                .enqueue(&root, "snapshot_pull", &watch.name, None, request, false);
        }
        for schedule in audits {
            let pending = state.queue.snapshot(&root).iter().any(|job| {
                job.kind == "backup_audit"
                    && job.request["schedule_id"].as_i64() == Some(schedule.id)
                    && matches!(job.state, JobState::Queued | JobState::Running)
            });
            if pending {
                continue;
            }
            let request = json!({
                "schedule_id": schedule.id,
                "auto": true
            });
            let _ =
                state
                    .queue
                    .enqueue(&root, "backup_audit", &schedule.name, None, request, false);
        }
    });
}

fn spawn_job_worker(app: tauri::AppHandle) {
    std::thread::spawn(move || loop {
        let next = {
            let state = app.state::<AppState>();
            let mut inner = state.queue.lock();
            if inner.active.is_some() {
                None
            } else {
                inner.pending.pop_front()
            }
        };
        match next {
            Some(job_id) => run_job(&app, &job_id),
            None => std::thread::sleep(Duration::from_millis(120)),
        }
    });
}

// ---------------------------------------------------------------------------
// Existing local commands
// ---------------------------------------------------------------------------

#[tauri::command]
fn app_info() -> serde_json::Value {
    serde_json::json!({
        "name": "Tele-Drive",
        "version": env!("CARGO_PKG_VERSION"),
        "stage": "m5-release",
        "backend": "rust-core-cli",
        "status": "ready"
    })
}

/// Complete local catalogue payload kept for backward compatibility with older
/// callers. Returning this typed struct lets Tauri serialize it in one pass
/// instead of building an intermediate `serde_json::Value` DOM.
#[derive(Serialize)]
struct LocalCataloguePayload {
    directories: Vec<tele_drive_core::DirectoryEntry>,
    files: Vec<tele_drive_core::FileEntry>,
    staging: Vec<tele_drive_core::StagedFile>,
    tasks: Vec<tele_drive_core::Task>,
}

#[tauri::command]
fn local_catalogue(
    data_dir: Option<String>,
    app: tauri::AppHandle,
) -> Result<LocalCataloguePayload, String> {
    let root = repository_root(data_dir, &app);
    let engine = open_engine(&root)?;
    Ok(LocalCataloguePayload {
        directories: engine.directories().map_err(|error| error.to_string())?,
        files: engine.files().map_err(|error| error.to_string())?,
        staging: engine.workspace().map_err(|error| error.to_string())?,
        tasks: engine.tasks().map_err(|error| error.to_string())?,
    })
}

/// One bounded page of local directory children, queried in SQLite.
#[tauri::command]
fn local_directory_page(
    data_dir: Option<String>,
    app: tauri::AppHandle,
    path: String,
    offset: Option<u32>,
    limit: Option<u32>,
) -> Result<tele_drive_core::DirectoryPage, String> {
    let root = repository_root(data_dir, &app);
    let engine = open_engine(&root)?;
    engine
        .directory_children_page(
            &path,
            offset.unwrap_or(0) as usize,
            limit.unwrap_or(100) as usize,
        )
        .map_err(|error| error.to_string())
}

/// Case-insensitive local filename search returning total matches and a bounded window.
#[tauri::command]
fn local_search_files(
    data_dir: Option<String>,
    app: tauri::AppHandle,
    query: String,
    limit: Option<u32>,
) -> Result<tele_drive_core::FileSearchResult, String> {
    let root = repository_root(data_dir, &app);
    let engine = open_engine(&root)?;
    engine
        .search_files(&query, limit.unwrap_or(50) as usize)
        .map_err(|error| error.to_string())
}

/// Unified paginated search across local, latest remote and imported files.
#[tauri::command]
fn global_search(
    data_dir: Option<String>,
    app: tauri::AppHandle,
    query: String,
    scope: Option<String>,
    offset: Option<u32>,
    limit: Option<u32>,
) -> Result<tele_drive_core::GlobalSearchPage, String> {
    let scope = tele_drive_core::GlobalSearchScope::parse(scope.as_deref().unwrap_or("all"))
        .map_err(|error| error.to_string())?;
    let root = repository_root(data_dir, &app);
    let engine = open_engine(&root)?;
    engine
        .global_search(
            &query,
            scope,
            offset.unwrap_or(0) as usize,
            limit.unwrap_or(50) as usize,
        )
        .map_err(|error| error.to_string())
}

/// One page of persisted recent file activity.
#[tauri::command]
fn recent_files(
    data_dir: Option<String>,
    app: tauri::AppHandle,
    offset: Option<u32>,
    limit: Option<u32>,
) -> Result<tele_drive_core::RecentFilePage, String> {
    let root = repository_root(data_dir, &app);
    let engine = open_engine(&root)?;
    engine
        .recent_files_page(offset.unwrap_or(0) as usize, limit.unwrap_or(50) as usize)
        .map_err(|error| error.to_string())
}

/// Explicitly record a recent file action (for example a media preview).
#[tauri::command]
fn record_recent_file(
    data_dir: Option<String>,
    app: tauri::AppHandle,
    path: String,
    source: String,
    action: String,
) -> Result<Value, String> {
    let root = repository_root(data_dir, &app);
    let mut engine = open_engine(&root)?;
    engine
        .record_recent_file(&path, &source, &action)
        .map_err(|error| error.to_string())?;
    Ok(json!({"status": "recorded"}))
}

/// Clear all persisted recent file activity.
#[tauri::command]
fn clear_recent_files(data_dir: Option<String>, app: tauri::AppHandle) -> Result<Value, String> {
    let root = repository_root(data_dir, &app);
    let mut engine = open_engine(&root)?;
    let removed = engine
        .clear_recent_files()
        .map_err(|error| error.to_string())?;
    Ok(json!({"removed": removed}))
}

fn record_recent_best_effort(root: &Path, path: &str, source: &str, action: &str) {
    if let Ok(mut engine) = tele_drive_core::Engine::open(root) {
        let _ = engine.record_recent_file(path, source, action);
    }
}

/// Version timeline for one virtual path: retained remote versions (newest
/// first), matching file entries in the local recycle bin and any staged draft.
#[tauri::command]
fn file_version_timeline(
    data_dir: Option<String>,
    app: tauri::AppHandle,
    path: String,
) -> Result<Value, String> {
    let root = repository_root(data_dir, &app);
    let engine = open_engine(&root)?;
    let trimmed = path.trim();
    let remote = engine
        .remote_versions_for_path(trimmed)
        .map_err(|error| error.to_string())?;
    let trash = engine
        .trash()
        .map_err(|error| error.to_string())?
        .into_iter()
        .filter(|entry| {
            matches!(entry.kind, tele_drive_core::TrashKind::File)
                && entry.original_path.eq_ignore_ascii_case(trimmed)
        })
        .collect::<Vec<_>>();
    let staged = engine
        .staged_file(trimmed)
        .map_err(|error| error.to_string())?;
    Ok(json!({
        "path": trimmed,
        "remote": remote,
        "trash": trash,
        "staged": staged,
    }))
}

/// Lightweight local catalogue counters plus leading task rows for the UI shell.
#[tauri::command]
fn local_overview(
    data_dir: Option<String>,
    app: tauri::AppHandle,
    task_limit: Option<u32>,
) -> Result<tele_drive_core::CatalogueOverview, String> {
    let root = repository_root(data_dir, &app);
    let engine = open_engine(&root)?;
    engine
        .catalogue_overview(task_limit.unwrap_or(6) as usize)
        .map_err(|error| error.to_string())
}

#[tauri::command]
fn trash_list(
    data_dir: Option<String>,
    app: tauri::AppHandle,
) -> Result<serde_json::Value, String> {
    let root = repository_root(data_dir, &app);
    let engine = open_engine(&root)?;
    serde_json::to_value(engine.trash().map_err(|error| error.to_string())?)
        .map_err(|error| error.to_string())
}

#[tauri::command]
fn trash_restore(
    data_dir: Option<String>,
    app: tauri::AppHandle,
    id: i64,
    destination: Option<String>,
) -> Result<serde_json::Value, String> {
    let root = repository_root(data_dir, &app);
    let mut engine = open_engine(&root)?;
    let outcome = engine
        .restore_trash(id, destination.as_deref())
        .map_err(|error| error.to_string())?;
    serde_json::to_value(outcome).map_err(|error| error.to_string())
}

#[tauri::command]
fn trash_empty(
    data_dir: Option<String>,
    app: tauri::AppHandle,
    id: Option<i64>,
) -> Result<serde_json::Value, String> {
    let root = repository_root(data_dir, &app);
    let mut engine = open_engine(&root)?;
    let removed = engine.empty_trash(id).map_err(|error| error.to_string())?;
    Ok(json!({"removed": removed}))
}

#[tauri::command]
fn imported_list(
    data_dir: Option<String>,
    app: tauri::AppHandle,
) -> Result<serde_json::Value, String> {
    let root = repository_root(data_dir, &app);
    let engine = open_engine(&root)?;
    serde_json::to_value(engine.imported_files().map_err(|error| error.to_string())?)
        .map_err(|error| error.to_string())
}

#[tauri::command]
#[expect(
    clippy::too_many_arguments,
    reason = "Desktop import scan options are explicit"
)]
async fn import_scan(
    data_dir: Option<String>,
    app: tauri::AppHandle,
    chats: Option<Vec<i64>>,
    saved: Option<bool>,
    groups: Option<bool>,
    channels: Option<bool>,
    destination: Option<String>,
    max_chats: Option<u32>,
    max_messages: Option<u32>,
) -> Result<serde_json::Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let root = repository_root(data_dir, &app);
        let stored = require_credentials(&app)?;
        let locale = resolve_locale(&read_ui_settings(&root).locale);
        let chat_ids = chats.unwrap_or_default();
        let saved_flag = saved.unwrap_or(false);
        let groups_flag = groups.unwrap_or(false);
        let channels_flag = channels.unwrap_or(false);
        let any_selected = !chat_ids.is_empty() || saved_flag || groups_flag || channels_flag;
        let request = telegram::ImportRequest {
            chat_ids,
            saved: if any_selected { saved_flag } else { true },
            groups: if any_selected { groups_flag } else { true },
            channels: if any_selected { channels_flag } else { true },
            destination: destination
                .filter(|value| !value.trim().is_empty())
                .unwrap_or_else(|| "/Imported".into()),
            max_chats: max_chats.unwrap_or(20).clamp(1, 100),
            max_messages: max_messages.unwrap_or(200).clamp(1, 1000),
        };
        desktop::scan_imports(
            &stored.tdlib_path,
            &root,
            &stored.creds,
            &request,
            locale,
            None,
            None,
        )
        .map_err(|error| localized_error(error.as_ref(), locale))
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn imported_download(
    data_dir: Option<String>,
    app: tauri::AppHandle,
    id: i64,
    destination: String,
) -> Result<serde_json::Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let root = repository_root(data_dir, &app);
        let stored = require_credentials(&app)?;
        let locale = resolve_locale(&read_ui_settings(&root).locale);
        desktop::download_imported(
            &stored.tdlib_path,
            &root,
            &stored.creds,
            id,
            Path::new(&destination),
            locale,
            None,
            None,
        )
        .map_err(|error| localized_error(error.as_ref(), locale))
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
fn imported_relink(
    data_dir: Option<String>,
    app: tauri::AppHandle,
    id: i64,
    chat_id: i64,
    message_id: i64,
    file_id: i64,
) -> Result<serde_json::Value, String> {
    let root = repository_root(data_dir, &app);
    let mut engine = open_engine(&root)?;
    let updated = engine
        .relink_import(id, chat_id, message_id, file_id)
        .map_err(|error| error.to_string())?;
    serde_json::to_value(updated).map_err(|error| error.to_string())
}

#[tauri::command]
fn reveal_local_path(path: String) -> Result<(), String> {
    let path = Path::new(&path);
    if !path.exists() {
        return Err("file_not_found".into());
    }
    reveal_in_explorer(path);
    Ok(())
}

#[tauri::command]
fn sync_profiles(
    data_dir: Option<String>,
    app: tauri::AppHandle,
) -> Result<serde_json::Value, String> {
    let root = repository_root(data_dir, &app);
    let engine = open_engine(&root)?;
    serde_json::to_value(engine.sync_profiles().map_err(|error| error.to_string())?)
        .map_err(|error| error.to_string())
}

#[tauri::command]
fn sync_profile_save(
    data_dir: Option<String>,
    app: tauri::AppHandle,
    id: Option<i64>,
    input: tele_drive_core::SyncProfileInput,
) -> Result<serde_json::Value, String> {
    let root = repository_root(data_dir, &app);
    let mut engine = open_engine(&root)?;
    let profile = engine
        .save_sync_profile(id, &input)
        .map_err(|error| error.to_string())?;
    serde_json::to_value(profile).map_err(|error| error.to_string())
}

#[tauri::command]
fn sync_profile_delete(
    data_dir: Option<String>,
    app: tauri::AppHandle,
    id: i64,
) -> Result<serde_json::Value, String> {
    let root = repository_root(data_dir, &app);
    let mut engine = open_engine(&root)?;
    engine
        .delete_sync_profile(id)
        .map_err(|error| error.to_string())?;
    Ok(json!({"status": "deleted", "id": id}))
}

#[tauri::command]
fn sync_plan(
    data_dir: Option<String>,
    app: tauri::AppHandle,
    profile_id: i64,
    force_mass_delete: Option<bool>,
) -> Result<serde_json::Value, String> {
    let root = repository_root(data_dir, &app);
    let mut engine = open_engine(&root)?;
    let plan = engine
        .plan_sync(profile_id, force_mass_delete.unwrap_or(false))
        .map_err(|error| error.to_string())?;
    serde_json::to_value(plan).map_err(|error| error.to_string())
}

#[tauri::command]
fn sync_runs(
    data_dir: Option<String>,
    app: tauri::AppHandle,
    profile_id: Option<i64>,
) -> Result<serde_json::Value, String> {
    let root = repository_root(data_dir, &app);
    let engine = open_engine(&root)?;
    serde_json::to_value(
        engine
            .sync_runs(profile_id)
            .map_err(|error| error.to_string())?,
    )
    .map_err(|error| error.to_string())
}

#[tauri::command]
fn sync_run_entries(
    data_dir: Option<String>,
    app: tauri::AppHandle,
    run_id: i64,
) -> Result<serde_json::Value, String> {
    let root = repository_root(data_dir, &app);
    let engine = open_engine(&root)?;
    serde_json::to_value(
        engine
            .sync_run_diffs(run_id)
            .map_err(|error| error.to_string())?,
    )
    .map_err(|error| error.to_string())
}

#[derive(Serialize)]
struct PendingSyncConflict {
    profile_id: i64,
    profile_name: String,
    profile_mode: tele_drive_core::SyncMode,
    run_id: i64,
    planned_at: u64,
    entry: tele_drive_core::SyncDiffEntry,
    resolution: Option<tele_drive_core::SyncConflictResolution>,
    local_modified_at: Option<u64>,
    remote_version: Option<u64>,
}

#[derive(Serialize)]
struct SyncConflictHistoryItem {
    id: i64,
    profile_id: i64,
    profile_name: String,
    kind: String,
    relative_path: Option<String>,
    run_id: Option<i64>,
    details: String,
    created_at: u64,
}

/// Pending two-way conflicts from the latest unexecuted plan per profile plus
/// recorded conflict resolution history.
#[tauri::command]
fn sync_conflict_center(
    data_dir: Option<String>,
    app: tauri::AppHandle,
) -> Result<serde_json::Value, String> {
    let root = repository_root(data_dir, &app);
    let engine = open_engine(&root)?;
    let profiles = engine.sync_profiles().map_err(|error| error.to_string())?;
    let mut pending = Vec::new();
    let mut history = Vec::new();
    for profile in &profiles {
        let resolutions = engine
            .sync_conflict_resolutions(profile.id)
            .map_err(|error| error.to_string())?;
        let runs = engine
            .sync_runs(Some(profile.id))
            .map_err(|error| error.to_string())?;
        if let Some(run) = runs.iter().find(|run| {
            matches!(
                run.status,
                tele_drive_core::SyncRunStatus::Planned
                    | tele_drive_core::SyncRunStatus::NeedsConfirmation
                    | tele_drive_core::SyncRunStatus::Running
            )
        }) {
            let entries = engine
                .sync_run_diffs(run.id)
                .map_err(|error| error.to_string())?;
            let versions = engine
                .latest_remote_versions()
                .map_err(|error| error.to_string())?;
            for entry in entries.into_iter().filter(|entry| {
                entry.action == tele_drive_core::SyncDiffAction::Conflict
                    && matches!(
                        entry.status,
                        tele_drive_core::SyncDiffStatus::Planned
                            | tele_drive_core::SyncDiffStatus::Running
                    )
            }) {
                let resolution = resolutions
                    .iter()
                    .find(|item| {
                        item.relative_path
                            .eq_ignore_ascii_case(&entry.relative_path)
                    })
                    .map(|item| item.resolution);
                let local_modified_at = entry
                    .local_path
                    .as_deref()
                    .and_then(|path| std::fs::metadata(path).ok())
                    .and_then(|metadata| metadata.modified().ok())
                    .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
                    .map(|duration| duration.as_secs());
                let remote_version = entry.remote_content_sha256.as_deref().and_then(|sha| {
                    entry.remote_path.as_deref().and_then(|path| {
                        versions
                            .iter()
                            .find(|version| {
                                version.path.eq_ignore_ascii_case(path)
                                    && version.content_sha256 == sha
                            })
                            .map(|version| version.version)
                    })
                });
                pending.push(PendingSyncConflict {
                    profile_id: profile.id,
                    profile_name: profile.name.clone(),
                    profile_mode: profile.mode,
                    run_id: run.id,
                    planned_at: run.planned_at,
                    entry,
                    resolution,
                    local_modified_at,
                    remote_version,
                });
            }
        }
        for event in engine
            .sync_events(profile.id, 0)
            .map_err(|error| error.to_string())?
        {
            if matches!(
                event.kind.as_str(),
                "conflict_kept_both" | "conflict_resolved" | "content_auto_merged"
            ) {
                history.push(SyncConflictHistoryItem {
                    id: event.id,
                    profile_id: profile.id,
                    profile_name: profile.name.clone(),
                    kind: event.kind,
                    relative_path: event.relative_path,
                    run_id: event.run_id,
                    details: event.details,
                    created_at: event.created_at,
                });
            }
        }
    }
    history.sort_by(|left, right| {
        right
            .created_at
            .cmp(&left.created_at)
            .then_with(|| right.id.cmp(&left.id))
    });
    history.truncate(200);
    Ok(json!({"pending": pending, "history": history}))
}

/// Persist or clear the manual resolution for a pending conflict.
#[tauri::command]
fn sync_conflict_resolve(
    data_dir: Option<String>,
    app: tauri::AppHandle,
    profile_id: i64,
    relative_path: String,
    resolution: Option<String>,
) -> Result<serde_json::Value, String> {
    let root = repository_root(data_dir, &app);
    let mut engine = open_engine(&root)?;
    let parsed = match resolution.as_deref() {
        None | Some("both") => None,
        Some("keep_local") => Some(tele_drive_core::SyncConflictResolution::KeepLocal),
        Some("keep_remote") => Some(tele_drive_core::SyncConflictResolution::KeepRemote),
        Some(_) => return Err("invalid conflict resolution".to_string()),
    };
    engine
        .set_sync_conflict_resolution(profile_id, &relative_path, parsed)
        .map_err(|error| error.to_string())?;
    Ok(json!({
        "status": "updated",
        "profile_id": profile_id,
        "relative_path": relative_path,
        "resolution": parsed
    }))
}

#[tauri::command]
fn sync_snapshot_export(
    data_dir: Option<String>,
    app: tauri::AppHandle,
    destination: String,
) -> Result<serde_json::Value, String> {
    let root = repository_root(data_dir, &app);
    let engine = open_engine(&root)?;
    let snapshot = engine
        .export_sync_snapshot(Path::new(&destination))
        .map_err(|error| error.to_string())?;
    serde_json::to_value(snapshot).map_err(|error| error.to_string())
}

#[tauri::command]
fn sync_snapshot_import(
    data_dir: Option<String>,
    app: tauri::AppHandle,
    source: String,
    local_root: Option<String>,
) -> Result<serde_json::Value, String> {
    let root = repository_root(data_dir, &app);
    let mut engine = open_engine(&root)?;
    let snapshot = engine
        .import_sync_snapshot_with_local_root(
            Path::new(&source),
            local_root.as_deref().map(Path::new),
        )
        .map_err(|error| error.to_string())?;
    serde_json::to_value(snapshot).map_err(|error| error.to_string())
}

#[tauri::command]
async fn sync_snapshot_pull(
    data_dir: Option<String>,
    app: tauri::AppHandle,
    chat: Option<i64>,
    local_root: Option<String>,
    max_pages: Option<u32>,
) -> Result<Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let root = repository_root(data_dir.clone(), &app);
        let stored = require_credentials(&app)?;
        let chat = match chat {
            Some(chat) if chat != 0 => chat,
            _ => {
                let space = read_json(root.join("telegram/space.json"))
                    .ok_or_else(|| "尚未创建存储空间".to_string())?;
                space["chat_id"]
                    .as_str()
                    .and_then(|value| value.parse::<i64>().ok())
                    .ok_or_else(|| "存储空间缺少会话标识".to_string())?
            }
        };
        let locale = resolve_locale(&read_ui_settings(&root).locale);
        desktop::pull_sync_snapshot(
            &stored.tdlib_path,
            &root,
            &stored.creds,
            chat,
            local_root.as_deref().map(Path::new),
            max_pages.unwrap_or(10),
            locale,
            None,
            None,
        )
        .map_err(|error| localized_error(error.as_ref(), locale))
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
fn sync_snapshot_watch_list(
    data_dir: Option<String>,
    app: tauri::AppHandle,
) -> Result<serde_json::Value, String> {
    let root = repository_root(data_dir, &app);
    let engine = open_engine(&root)?;
    serde_json::to_value(
        engine
            .sync_snapshot_watches()
            .map_err(|error| error.to_string())?,
    )
    .map_err(|error| error.to_string())
}

#[tauri::command]
fn sync_snapshot_watch_save(
    data_dir: Option<String>,
    app: tauri::AppHandle,
    id: Option<i64>,
    input: tele_drive_core::SyncSnapshotWatchInput,
) -> Result<serde_json::Value, String> {
    let root = repository_root(data_dir, &app);
    let mut engine = open_engine(&root)?;
    let watch = engine
        .save_sync_snapshot_watch(id, &input)
        .map_err(|error| error.to_string())?;
    serde_json::to_value(watch).map_err(|error| error.to_string())
}

#[tauri::command]
fn sync_snapshot_watch_delete(
    data_dir: Option<String>,
    app: tauri::AppHandle,
    id: i64,
) -> Result<serde_json::Value, String> {
    let root = repository_root(data_dir, &app);
    let mut engine = open_engine(&root)?;
    engine
        .delete_sync_snapshot_watch(id)
        .map_err(|error| error.to_string())?;
    Ok(json!({"status": "deleted", "id": id}))
}

#[tauri::command]
async fn sync_snapshot_watch_run(
    data_dir: Option<String>,
    app: tauri::AppHandle,
    id: i64,
) -> Result<Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let root = repository_root(data_dir.clone(), &app);
        let stored = require_credentials(&app)?;
        let locale = resolve_locale(&read_ui_settings(&root).locale);
        desktop::run_snapshot_watch(
            &stored.tdlib_path,
            &root,
            &stored.creds,
            id,
            locale,
            None,
            None,
        )
        .map_err(|error| localized_error(error.as_ref(), locale))
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
fn backup_audit_schedule_list(
    data_dir: Option<String>,
    app: tauri::AppHandle,
) -> Result<serde_json::Value, String> {
    let root = repository_root(data_dir, &app);
    let engine = open_engine(&root)?;
    serde_json::to_value(
        engine
            .backup_audit_schedules()
            .map_err(|error| error.to_string())?,
    )
    .map_err(|error| error.to_string())
}

#[tauri::command]
fn backup_audit_schedule_save(
    data_dir: Option<String>,
    app: tauri::AppHandle,
    id: Option<i64>,
    input: tele_drive_core::BackupAuditScheduleInput,
) -> Result<serde_json::Value, String> {
    let root = repository_root(data_dir, &app);
    let mut engine = open_engine(&root)?;
    let schedule = engine
        .save_backup_audit_schedule(id, &input)
        .map_err(|error| error.to_string())?;
    serde_json::to_value(schedule).map_err(|error| error.to_string())
}

#[tauri::command]
fn backup_audit_schedule_delete(
    data_dir: Option<String>,
    app: tauri::AppHandle,
    id: i64,
) -> Result<serde_json::Value, String> {
    let root = repository_root(data_dir, &app);
    let mut engine = open_engine(&root)?;
    engine
        .delete_backup_audit_schedule(id)
        .map_err(|error| error.to_string())?;
    Ok(json!({"status": "deleted", "id": id}))
}

#[tauri::command]
async fn backup_audit_schedule_run(
    data_dir: Option<String>,
    app: tauri::AppHandle,
    id: i64,
) -> Result<Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let root = repository_root(data_dir.clone(), &app);
        let stored = require_credentials(&app)?;
        let locale = resolve_locale(&read_ui_settings(&root).locale);
        desktop::run_audit_schedule(
            &stored.tdlib_path,
            &root,
            &stored.creds,
            id,
            locale,
            None,
            None,
        )
        .map_err(|error| localized_error(error.as_ref(), locale))
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
fn backup_audit_history(
    data_dir: Option<String>,
    app: tauri::AppHandle,
    limit: Option<u32>,
) -> Result<serde_json::Value, String> {
    let root = repository_root(data_dir, &app);
    let engine = open_engine(&root)?;
    let limit = u64::from(limit.unwrap_or(20).clamp(1, 1000));
    serde_json::to_value(
        engine
            .backup_audit_runs(limit)
            .map_err(|error| error.to_string())?,
    )
    .map_err(|error| error.to_string())
}

fn vault_status_for(root: &Path, unlocked: bool) -> Result<Value, String> {
    let mut status = tele_drive_cli::encryption::status(root).map_err(|error| error.to_string())?;
    status["unlocked"] = unlocked.into();
    Ok(status)
}

#[tauri::command]
fn vault_status(data_dir: Option<String>, app: tauri::AppHandle) -> Result<Value, String> {
    let root = repository_root(data_dir, &app);
    let state = app.state::<AppState>();
    let unlocked = state
        .vault_key
        .lock()
        .map(|key| key.is_some())
        .unwrap_or(false);
    vault_status_for(&root, unlocked)
}

#[tauri::command]
async fn vault_unlock(
    data_dir: Option<String>,
    app: tauri::AppHandle,
    passphrase: String,
) -> Result<Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let root = repository_root(data_dir.clone(), &app);
        let key = tele_drive_cli::encryption::unlock_with_passphrase(&root, &passphrase)
            .map_err(|error| error.to_string())?
            .ok_or_else(|| "encryption_not_configured".to_string())?;
        let state = app.state::<AppState>();
        *state
            .vault_key
            .lock()
            .map_err(|_| "state busy".to_string())? = Some(key);
        register_vault_key(&root, key);
        vault_status_for(&root, true)
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
fn vault_lock(data_dir: Option<String>, app: tauri::AppHandle) -> Result<Value, String> {
    let root = repository_root(data_dir, &app);
    let state = app.state::<AppState>();
    *state
        .vault_key
        .lock()
        .map_err(|_| "state busy".to_string())? = None;
    unregister_vault_key(&root);
    vault_status_for(&root, false)
}

#[tauri::command]
async fn vault_create_enable(
    data_dir: Option<String>,
    app: tauri::AppHandle,
    passphrase: String,
) -> Result<Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let root = repository_root(data_dir.clone(), &app);
        let (key, _) = tele_drive_cli::encryption::create_and_enable(&root, &passphrase)
            .map_err(|error| error.to_string())?;
        let state = app.state::<AppState>();
        *state
            .vault_key
            .lock()
            .map_err(|_| "state busy".to_string())? = Some(key);
        register_vault_key(&root, key);
        vault_status_for(&root, true)
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
fn migration_jobs(
    data_dir: Option<String>,
    app: tauri::AppHandle,
) -> Result<serde_json::Value, String> {
    let root = repository_root(data_dir, &app);
    tele_drive_cli::migration::jobs(&root).map_err(|error| error.to_string())
}

#[tauri::command]
fn migration_status(
    data_dir: Option<String>,
    app: tauri::AppHandle,
    job_id: i64,
) -> Result<serde_json::Value, String> {
    let root = repository_root(data_dir, &app);
    tele_drive_cli::migration::status(&root, job_id).map_err(|error| error.to_string())
}

/// Validate a migration bundle directory (plaintext or encrypted) against the
/// current target space receipt before enqueueing any remote writes. Returns
/// the resolved bundle directory on success.
fn validate_migration_target(root: &Path, bundle_path: &str) -> Result<PathBuf, String> {
    let trimmed = bundle_path.trim();
    if trimmed.is_empty() {
        return Err("请填写迁移包目录路径".to_string());
    }
    let bundle = PathBuf::from(trimmed);
    if !bundle.is_dir() {
        return Err(format!("迁移包目录不存在: {trimmed}"));
    }
    let canonical_bundle = bundle.canonicalize().map_err(|error| error.to_string())?;
    let canonical_root = root.canonicalize().map_err(|error| error.to_string())?;
    if canonical_bundle.starts_with(&canonical_root) {
        return Err("迁移包目录不能位于当前仓库目录内部".to_string());
    }
    let manifest_bytes = std::fs::read(canonical_bundle.join("migration.json"))
        .map_err(|error| format!("无法读取 migration.json: {error}"))?;
    let manifest: Value = serde_json::from_slice(&manifest_bytes)
        .map_err(|error| format!("migration.json 解析失败: {error}"))?;
    if manifest["format"] != "tele-drive-migration" || manifest["version"] != 1 {
        return Err("目录中的 migration.json 不是受支持的 Tele-Drive 迁移清单".to_string());
    }
    if manifest["path"]
        .as_str()
        .is_some_and(|p| p != "download_reupload")
    {
        return Err("桌面执行器当前仅支持 download_reupload 路径的迁移包".to_string());
    }
    let target_account = manifest["target_account_id"]
        .as_str()
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| "迁移包缺少目标账号 ID".to_string())?;
    let space_bytes = std::fs::read(root.join("telegram/space.json"))
        .map_err(|_| "当前仓库尚未初始化就绪存储空间（缺少 telegram/space.json）".to_string())?;
    let space: Value = serde_json::from_slice(&space_bytes).map_err(|error| error.to_string())?;
    if space["status"] != "ready" {
        return Err("当前存储空间未处于 ready 状态，请先在设置中完成空间初始化".to_string());
    }
    if space["account_id"].as_str() != Some(target_account) {
        return Err("当前登录空间所属账号与迁移包目标账号不一致，已拒绝以防误传".to_string());
    }
    Ok(canonical_bundle)
}

#[tauri::command]
fn migration_run_start(
    data_dir: Option<String>,
    app: tauri::AppHandle,
    bundle_path: String,
    part_size: Option<u64>,
) -> Result<Value, String> {
    require_credentials(&app)?;
    let root = repository_root(data_dir, &app);
    let canonical_bundle = validate_migration_target(&root, &bundle_path)?;
    let encrypted = tele_drive_cli::migration::manifest_encrypted(&canonical_bundle)
        .map_err(|error| error.to_string())?;
    if encrypted {
        let state = app.state::<AppState>();
        let unlocked = state
            .vault_key
            .lock()
            .map(|key| key.is_some())
            .unwrap_or(false);
        if !unlocked {
            return Err(
                "执行加密迁移包前请先在设置中解锁保险库（需与源端相同密钥材料）".to_string(),
            );
        }
    }
    let bundle_text = canonical_bundle.display().to_string();
    let title = canonical_bundle
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "migration".to_string());
    let request = json!({
        "bundle_path": bundle_text,
        "part_size": part_size.unwrap_or(8 * 1024 * 1024),
        "encrypted": encrypted,
    });
    let state = app.state::<AppState>();
    let job = state
        .queue
        .enqueue(&root, "migration", &title, None, request, false)?;
    Ok(json!({"job": job}))
}

/// Export a migration bundle (plaintext or vault-key encrypted file payloads
/// plus account metadata) into a new directory on this machine.
#[tauri::command]
fn migration_bundle_export(
    data_dir: Option<String>,
    app: tauri::AppHandle,
    destination: String,
    source_account: String,
    target_account: String,
    encrypted: Option<bool>,
) -> Result<Value, String> {
    if !destination.trim().is_empty() {
        let root = repository_root(data_dir.clone(), &app);
        let root_canon = root.canonicalize().ok();
        let parent = Path::new(&destination)
            .parent()
            .unwrap_or(Path::new("."))
            .to_path_buf();
        let dest_abs = if parent.is_absolute() {
            parent.join(Path::new(&destination).file_name().unwrap_or_default())
        } else {
            std::env::current_dir()
                .unwrap_or(root.clone())
                .join(&destination)
        };
        if let Some(root_c) = root_canon {
            let mut probe = dest_abs.clone();
            while !probe.exists() {
                if !probe.pop() {
                    break;
                }
            }
            if let Ok(probe_c) = probe.canonicalize() {
                if probe_c.starts_with(&root_c) || dest_abs.starts_with(&root_c) {
                    return Err("迁移包导出目录不能位于当前仓库目录内部".to_string());
                }
            }
        }
    }
    let root = repository_root(data_dir, &app);
    if encrypted.unwrap_or(false) {
        let key = {
            let state = app.state::<AppState>();
            let guard = state
                .vault_key
                .lock()
                .map_err(|_| "state busy".to_string())?;
            (*guard).ok_or_else(|| "导出加密迁移包前请先在设置中解锁保险库".to_string())?
        };
        let chunk_size = tele_drive_cli::encryption::configured_chunk_size(&root)
            .map_err(|error| error.to_string())?
            .unwrap_or(1024 * 1024);
        let mut engine = open_engine(&root)?;
        let report = engine
            .export_encrypted_migration_bundle_with_options(
                Path::new(destination.trim()),
                &source_account,
                &target_account,
                &tele_drive_core::backup::MigrationBundleOptions::default(),
                &key,
                chunk_size,
            )
            .map_err(|error| error.to_string())?;
        return serde_json::to_value(report).map_err(|error| error.to_string());
    }
    let mut engine = open_engine(&root)?;
    let report = engine
        .export_migration_bundle(
            Path::new(destination.trim()),
            &source_account,
            &target_account,
        )
        .map_err(|error| error.to_string())?;
    serde_json::to_value(report).map_err(|error| error.to_string())
}

/// Full third-party license notices bundled into the application binary.
#[tauri::command]
fn third_party_notices() -> String {
    include_str!("../../docs/THIRD-PARTY-NOTICES.md").to_string()
}

#[tauri::command]
#[expect(
    clippy::too_many_arguments,
    reason = "Migration plan inputs mirror the CLI and remain explicit"
)]
fn migration_plan(
    data_dir: Option<String>,
    app: tauri::AppHandle,
    source_account: String,
    target_account: String,
    source_space: Option<String>,
    target_space: Option<String>,
    server_copy_available: Option<bool>,
    bundle: Option<String>,
) -> Result<serde_json::Value, String> {
    let root = repository_root(data_dir, &app);
    tele_drive_cli::migration::plan(
        &root,
        &source_account,
        &target_account,
        source_space.as_deref().map(Path::new),
        target_space.as_deref().map(Path::new),
        server_copy_available.unwrap_or(false),
        bundle.as_deref().map(Path::new),
    )
    .map_err(|error| error.to_string())
}

#[tauri::command]
fn content_backup_export(
    data_dir: Option<String>,
    app: tauri::AppHandle,
    destination: String,
) -> Result<serde_json::Value, String> {
    let root = repository_root(data_dir, &app);
    let mut engine = open_engine(&root)?;
    let report = engine
        .export_content_backup(Path::new(&destination))
        .map_err(|error| error.to_string())?;
    serde_json::to_value(report).map_err(|error| error.to_string())
}

#[tauri::command]
fn content_backup_coverage(
    data_dir: Option<String>,
    app: tauri::AppHandle,
) -> Result<serde_json::Value, String> {
    let root = repository_root(data_dir, &app);
    let engine = open_engine(&root)?;
    let coverage = engine
        .content_backup_coverage()
        .map_err(|error| error.to_string())?;
    serde_json::to_value(coverage).map_err(|error| error.to_string())
}

#[tauri::command]
fn diagnostics_export(
    data_dir: Option<String>,
    app: tauri::AppHandle,
    destination: String,
) -> Result<serde_json::Value, String> {
    let root = repository_root(data_dir, &app);
    let tdlib = detect_bundled_tdlib(&app).map(PathBuf::from);
    tele_drive_cli::diagnostics::export(&root, tdlib.as_deref(), Path::new(&destination))
        .map_err(|error| error.to_string())
}

#[tauri::command]
fn activity_log_tail(
    data_dir: Option<String>,
    app: tauri::AppHandle,
    limit: Option<u32>,
) -> Result<serde_json::Value, String> {
    let root = repository_root(data_dir, &app);
    let entries =
        tele_drive_cli::activity_log::tail(&root, limit.unwrap_or(50).clamp(1, 500) as usize)
            .map_err(|error| error.to_string())?;
    Ok(json!({"entries": entries, "contains_credentials": false}))
}

#[tauri::command]
fn upload_mode_set(
    data_dir: Option<String>,
    app: tauri::AppHandle,
    mode: String,
) -> Result<serde_json::Value, String> {
    let root = repository_root(data_dir, &app);
    let mode = match mode.trim().to_ascii_lowercase().as_str() {
        "staged" => tele_drive_cli::cache::UploadMode::Staged,
        "direct" => tele_drive_cli::cache::UploadMode::Direct,
        _ => return Err("invalid upload mode".into()),
    };
    tele_drive_cli::cache::set_upload_mode(&root, mode).map_err(|error| error.to_string())
}

#[tauri::command]
fn content_backup_verify(directory: String) -> Result<serde_json::Value, String> {
    let report = tele_drive_core::backup::verify_content_backup(Path::new(&directory))
        .map_err(|error| error.to_string())?;
    serde_json::to_value(report).map_err(|error| error.to_string())
}

#[tauri::command]
fn content_backup_restore(
    data_dir: Option<String>,
    app: tauri::AppHandle,
    directory: String,
) -> Result<serde_json::Value, String> {
    let root = repository_root(data_dir, &app);
    let mut engine = open_engine(&root)?;
    let report = engine
        .restore_content_backup(Path::new(&directory))
        .map_err(|error| error.to_string())?;
    serde_json::to_value(report).map_err(|error| error.to_string())
}

#[tauri::command]
fn sync_run_start(
    data_dir: Option<String>,
    app: tauri::AppHandle,
    profile_id: i64,
    force_mass_delete: Option<bool>,
) -> Result<serde_json::Value, String> {
    let root = repository_root(data_dir, &app);
    let profile = {
        let engine = open_engine(&root)?;
        engine
            .sync_profile(profile_id)
            .map_err(|error| error.to_string())?
    };
    let request = json!({
        "profile_id": profile_id,
        "force_mass_delete": force_mass_delete.unwrap_or(false),
        "part_size": 8 * 1024 * 1024
    });
    let state = app.state::<AppState>();
    let job = state
        .queue
        .enqueue(&root, "sync", &profile.name, None, request, false)?;
    Ok(json!({"job": job}))
}

#[tauri::command]
fn create_directory(
    data_dir: Option<String>,
    app: tauri::AppHandle,
    path: String,
) -> Result<serde_json::Value, String> {
    let root = repository_root(data_dir, &app);
    let mut engine = open_engine(&root)?;
    let entry = engine
        .create_directory(&path)
        .map_err(|error| error.to_string())?;
    serde_json::to_value(entry).map_err(|error| error.to_string())
}

#[tauri::command]
fn remote_catalogue(
    data_dir: Option<String>,
    app: tauri::AppHandle,
) -> Result<serde_json::Value, String> {
    let root = repository_root(data_dir, &app);
    let engine = open_engine(&root)?;
    let spaces = engine.remote_spaces().map_err(|error| error.to_string())?;
    let bindings = engine
        .directory_bindings()
        .map_err(|error| error.to_string())?;
    let versions = engine
        .latest_remote_versions()
        .map_err(|error| error.to_string())?;
    serde_json::to_value(
        serde_json::json!({"spaces": spaces, "bindings": bindings, "versions": versions}),
    )
    .map_err(|error| error.to_string())
}

#[tauri::command]
fn enqueue_file(
    data_dir: Option<String>,
    app: tauri::AppHandle,
    source: String,
    path: String,
) -> Result<serde_json::Value, String> {
    let root = repository_root(data_dir, &app);
    let mut engine = open_engine(&root)?;
    let task = engine
        .enqueue(
            std::path::Path::new(&source),
            &path,
            tele_drive_core::DEFAULT_CHUNK_SIZE,
        )
        .map_err(|error| error.to_string())?;
    serde_json::to_value(task).map_err(|error| error.to_string())
}

#[tauri::command]
fn run_task(
    data_dir: Option<String>,
    app: tauri::AppHandle,
    task_id: i64,
) -> Result<serde_json::Value, String> {
    let root = repository_root(data_dir, &app);
    let mut engine = open_engine(&root)?;
    let report = engine
        .run(task_id, None)
        .map_err(|error| error.to_string())?;
    serde_json::to_value(report).map_err(|error| error.to_string())
}

#[tauri::command]
fn cancel_task(
    data_dir: Option<String>,
    app: tauri::AppHandle,
    task_id: i64,
) -> Result<serde_json::Value, String> {
    let root = repository_root(data_dir, &app);
    let mut engine = open_engine(&root)?;
    let task = engine.cancel(task_id).map_err(|error| error.to_string())?;
    serde_json::to_value(task).map_err(|error| error.to_string())
}

// ---------------------------------------------------------------------------
// Controlled local task runs
// ---------------------------------------------------------------------------

/// Chunks processed per repository opening so UI commands can acquire the lock
/// between short background batches.
const LOCAL_RUN_CHUNK_BUDGET: u64 = 4;

fn parse_task_status_filter(
    status: Option<String>,
) -> Result<tele_drive_core::TaskStatusFilter, String> {
    match status.as_deref().unwrap_or("all") {
        "all" => Ok(tele_drive_core::TaskStatusFilter::All),
        "active" => Ok(tele_drive_core::TaskStatusFilter::Active),
        "paused" => Ok(tele_drive_core::TaskStatusFilter::Paused),
        "failed" => Ok(tele_drive_core::TaskStatusFilter::Failed),
        "completed" => Ok(tele_drive_core::TaskStatusFilter::Completed),
        "cancelled" => Ok(tele_drive_core::TaskStatusFilter::Cancelled),
        other => Err(format!("unknown task status filter: {other}")),
    }
}

fn local_run_control(
    app: &tauri::AppHandle,
    task_id: i64,
) -> Result<Option<Arc<LocalRunControl>>, String> {
    let state = app.state::<AppState>();
    let runs = state
        .local_runs
        .lock()
        .map_err(|_| "local run state is unavailable".to_string())?;
    Ok(runs.get(&task_id).cloned())
}

/// Run one bounded batch for a background task worker.
///
/// The engine is opened only for the duration of this call so the process-wide
/// repository lock is released between batches. Returns the latest task
/// snapshot and whether the worker should stop: completed, cancelled and
/// user-paused tasks finish, while a chunk-budget pause is only a batch
/// boundary that leaves the worker running.
fn run_local_task_step(
    root: &Path,
    task_id: i64,
    control: &LocalRunControl,
) -> Result<(tele_drive_core::Task, bool), String> {
    let mut engine = open_engine(root)?;
    if control.cancel.load(Ordering::Relaxed) {
        match engine.cancel(task_id) {
            Ok(_) => {}
            Err(tele_drive_core::Error::Invalid(_)) => {}
            Err(error) => return Err(error.to_string()),
        }
        let task = engine.task(task_id).map_err(|error| error.to_string())?;
        return Ok((task, true));
    }
    if control.pause.load(Ordering::Relaxed) {
        match engine.pause_task(task_id) {
            Ok(task) => return Ok((task, true)),
            Err(tele_drive_core::Error::Invalid(_)) => {
                // A concurrent run may have completed or failed before the
                // pause boundary; report the durable state instead of an error.
                let task = engine.task(task_id).map_err(|error| error.to_string())?;
                return Ok((task, true));
            }
            Err(error) => return Err(error.to_string()),
        }
    }
    let report = engine
        .run_controlled(
            task_id,
            Some(LOCAL_RUN_CHUNK_BUDGET),
            &control.pause,
            &control.cancel,
        )
        .map_err(|error| error.to_string())?;
    let finished = matches!(
        report.task.state,
        tele_drive_core::TaskState::Completed
            | tele_drive_core::TaskState::Cancelled
            | tele_drive_core::TaskState::Failed
    ) || (report.task.state == tele_drive_core::TaskState::Paused
        && control.pause.load(Ordering::Relaxed));
    Ok((report.task, finished))
}

fn spawn_local_task_worker(
    app: tauri::AppHandle,
    root: PathBuf,
    task_id: i64,
    control: Arc<LocalRunControl>,
) {
    std::thread::spawn(move || {
        let final_event = loop {
            match run_local_task_step(&root, task_id, &control) {
                Ok((task, true)) => {
                    break json!({"taskId": task_id, "task": task});
                }
                Ok((task, false)) => {
                    let _ = app.emit(
                        "local-task-updated",
                        json!({"taskId": task_id, "task": task}),
                    );
                }
                Err(error) => {
                    break json!({"taskId": task_id, "error": error});
                }
            }
            std::thread::sleep(Duration::from_millis(15));
        };
        if let Ok(mut runs) = app.state::<AppState>().local_runs.lock() {
            if runs
                .get(&task_id)
                .is_some_and(|current| Arc::ptr_eq(current, &control))
            {
                runs.remove(&task_id);
            }
        }
        let _ = app.emit("local-task-updated", final_event);
    });
}

fn start_local_task(
    app: &tauri::AppHandle,
    root: &Path,
    task_id: i64,
) -> Result<tele_drive_core::Task, String> {
    if local_run_control(app, task_id)?.is_some() {
        let engine = open_engine(root)?;
        return engine.task(task_id).map_err(|error| error.to_string());
    }
    let task = {
        let mut engine = open_engine(root)?;
        let task = engine.task(task_id).map_err(|error| error.to_string())?;
        match task.state {
            tele_drive_core::TaskState::Completed => {
                return Err("completed tasks cannot be started again".into());
            }
            tele_drive_core::TaskState::Failed | tele_drive_core::TaskState::Cancelled => engine
                .retry_task(task_id)
                .map_err(|error| error.to_string())?,
            _ => task,
        }
    };
    let control = Arc::new(LocalRunControl {
        pause: AtomicBool::new(false),
        cancel: AtomicBool::new(false),
    });
    {
        let state = app.state::<AppState>();
        let mut runs = state
            .local_runs
            .lock()
            .map_err(|_| "local run state is unavailable".to_string())?;
        if runs.contains_key(&task_id) {
            drop(runs);
            let engine = open_engine(root)?;
            return engine.task(task_id).map_err(|error| error.to_string());
        }
        runs.insert(task_id, Arc::clone(&control));
    }
    spawn_local_task_worker(app.clone(), root.to_path_buf(), task_id, control);
    Ok(task)
}

/// One filtered page of local transfer tasks plus counters and running ids.
#[tauri::command]
fn task_page(
    data_dir: Option<String>,
    app: tauri::AppHandle,
    status: Option<String>,
    offset: Option<u32>,
    limit: Option<u32>,
) -> Result<Value, String> {
    let root = repository_root(data_dir, &app);
    let filter = parse_task_status_filter(status)?;
    let page = {
        let engine = open_engine(&root)?;
        engine
            .task_page(
                filter,
                offset.unwrap_or(0) as usize,
                limit.unwrap_or(25) as usize,
            )
            .map_err(|error| error.to_string())?
    };
    let running: Vec<i64> = {
        let state = app.state::<AppState>();
        let runs = state
            .local_runs
            .lock()
            .map_err(|_| "local run state is unavailable".to_string())?;
        let mut ids: Vec<i64> = runs.keys().copied().collect();
        ids.sort_unstable();
        ids
    };
    let mut value = serde_json::to_value(page).map_err(|error| error.to_string())?;
    value
        .as_object_mut()
        .ok_or_else(|| "task page did not serialize to an object".to_string())?
        .insert("running".to_string(), json!(running));
    Ok(value)
}

/// Start or resume a local task on a background worker thread.
#[tauri::command]
fn task_start(
    data_dir: Option<String>,
    app: tauri::AppHandle,
    task_id: i64,
) -> Result<Value, String> {
    let root = repository_root(data_dir, &app);
    let task = start_local_task(&app, &root, task_id)?;
    serde_json::to_value(task).map_err(|error| error.to_string())
}

/// Pause a queued or running local task at its next chunk boundary.
#[tauri::command]
fn task_pause(
    data_dir: Option<String>,
    app: tauri::AppHandle,
    task_id: i64,
) -> Result<Value, String> {
    let root = repository_root(data_dir, &app);
    if let Some(control) = local_run_control(&app, task_id)? {
        control.pause.store(true, Ordering::Relaxed);
        let engine = open_engine(&root)?;
        let task = engine.task(task_id).map_err(|error| error.to_string())?;
        return serde_json::to_value(task).map_err(|error| error.to_string());
    }
    let mut engine = open_engine(&root)?;
    let task = engine
        .pause_task(task_id)
        .map_err(|error| error.to_string())?;
    serde_json::to_value(task).map_err(|error| error.to_string())
}

/// Cancel a queued, running or paused local task without publishing its file.
#[tauri::command]
fn task_cancel(
    data_dir: Option<String>,
    app: tauri::AppHandle,
    task_id: i64,
) -> Result<Value, String> {
    let root = repository_root(data_dir, &app);
    if let Some(control) = local_run_control(&app, task_id)? {
        control.cancel.store(true, Ordering::Relaxed);
        let engine = open_engine(&root)?;
        let task = engine.task(task_id).map_err(|error| error.to_string())?;
        return serde_json::to_value(task).map_err(|error| error.to_string());
    }
    let mut engine = open_engine(&root)?;
    let task = engine.cancel(task_id).map_err(|error| error.to_string())?;
    serde_json::to_value(task).map_err(|error| error.to_string())
}

/// Requeue a local task and immediately start it on a background worker.
#[tauri::command]
fn task_retry(
    data_dir: Option<String>,
    app: tauri::AppHandle,
    task_id: i64,
) -> Result<Value, String> {
    let root = repository_root(data_dir, &app);
    if local_run_control(&app, task_id)?.is_some() {
        let engine = open_engine(&root)?;
        let task = engine.task(task_id).map_err(|error| error.to_string())?;
        return serde_json::to_value(task).map_err(|error| error.to_string());
    }
    {
        let mut engine = open_engine(&root)?;
        engine
            .retry_task(task_id)
            .map_err(|error| error.to_string())?;
    }
    let task = start_local_task(&app, &root, task_id)?;
    serde_json::to_value(task).map_err(|error| error.to_string())
}

fn session_summary(app: &tauri::AppHandle) -> Value {
    let state = app.state::<AppState>();
    let credentials = state
        .credentials
        .lock()
        .ok()
        .and_then(|credentials| credentials.clone());
    let logging_in = state
        .login
        .lock()
        .map(|login| login.is_some())
        .unwrap_or(false);
    json!({
        "credentials_loaded": credentials.is_some(),
        "user_id": credentials.as_ref().map(|stored| stored.user_id),
        "tdlib_path": credentials.as_ref().map(|stored| stored.tdlib_path.to_string_lossy().to_string()),
        "logging_in": logging_in
    })
}

fn space_summary(root: &Path) -> Value {
    let Some(space) = read_json(root.join("telegram/space.json")) else {
        return json!({"exists": false});
    };
    let directories: Vec<String> = space["directories"]
        .as_object()
        .map(|map| {
            map.values()
                .filter(|mapping| mapping["status"] == "ready")
                .filter_map(|mapping| mapping["name"].as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    json!({
        "exists": true,
        "status": space["status"],
        "space_id": space["operation_id"].as_str().map(|id| id.chars().take(8).collect::<String>()),
        "chat_id": space["chat_id"],
        "account_id": space["account_id"],
        "directories": directories
    })
}

fn mount_summary(app: &tauri::AppHandle) -> Value {
    let state = app.state::<AppState>();
    let summary = match state.mount.lock() {
        Ok(mount) => match mount.as_ref() {
            Some(info) => json!({"mounted": true, "mountpoint": info.mountpoint}),
            None => json!({"mounted": false, "mountpoint": null}),
        },
        Err(_) => json!({"mounted": false, "mountpoint": null}),
    };
    summary
}

#[tauri::command]
fn desktop_status(
    data_dir: Option<String>,
    app: tauri::AppHandle,
) -> Result<serde_json::Value, String> {
    let root = repository_root(data_dir, &app);
    let cache_policy = read_json(root.join("cache-policy.json")).unwrap_or_else(|| {
        serde_json::json!({
            "download_budget_bytes": null,
            "tdlib_budget_bytes": null,
            "upload_staging_max_age_seconds": null,
            "upload_staging_budget_bytes": null,
            "trash_max_age_seconds": null,
            "trash_max_bytes": null,
            "history_keep_versions": null,
            "refresh_recovery_package": false,
            "upload_mode": "staged"
        })
    });
    let account = read_json(root.join("telegram/account-state.json")).unwrap_or_else(|| {
        serde_json::json!({
            "version": 1,
            "authorization": "unknown",
            "restriction": "unknown",
            "access": "unknown"
        })
    });
    let cache = tele_drive_core::cache::maintain(&root, None)
        .map(|report| serde_json::to_value(report).unwrap_or(serde_json::Value::Null))
        .unwrap_or(serde_json::Value::Null);
    Ok(serde_json::json!({
        "data_dir": root,
        "cache_policy": cache_policy,
        "cache": cache,
        "account": account,
        "network": network_summary(&root),
        "session": session_summary(&app),
        "space": space_summary(&root),
        "mount": mount_summary(&app)
    }))
}

#[tauri::command]
fn save_network_config(
    data_dir: Option<String>,
    app: tauri::AppHandle,
    mode: String,
    server: Option<String>,
    port: Option<u16>,
) -> Result<serde_json::Value, String> {
    let root = repository_root(data_dir, &app);
    write_network_config(&root, &mode, server.as_deref(), port)
}

#[tauri::command]
fn check_network(
    data_dir: Option<String>,
    app: tauri::AppHandle,
) -> Result<serde_json::Value, String> {
    let root = repository_root(data_dir, &app);
    let network = network_summary(&root);
    if network["valid"] == false {
        return Ok(serde_json::json!({"status": "invalid_configuration"}));
    }
    if network["mode"] == "direct" {
        // Direct mode has no local endpoint to probe. Telegram reachability is
        // only observable through the TDLib session.
        return Ok(serde_json::json!({"status": "not_applicable", "mode": "direct"}));
    }
    let server = network["server"]
        .as_str()
        .ok_or_else(|| "代理服务器缺失".to_string())?
        .to_string();
    let port = u16::try_from(
        network["port"]
            .as_u64()
            .ok_or_else(|| "代理端口缺失".to_string())?,
    )
    .map_err(|_| "代理端口无效".to_string())?;
    Ok(probe_endpoint(&server, port, Duration::from_secs(4)))
}

fn probe_endpoint(server: &str, port: u16, timeout: Duration) -> serde_json::Value {
    let started = Instant::now();
    // Name resolution runs off-thread so a stalled resolver cannot block the
    // command longer than the stated timeout.
    let (sender, receiver) = std::sync::mpsc::sync_channel(1);
    let target = server.to_string();
    std::thread::spawn(move || {
        let resolved = (target.as_str(), port)
            .to_socket_addrs()
            .map(|addresses| addresses.collect::<Vec<_>>());
        let _ = sender.send(resolved);
    });
    let addresses = match receiver.recv_timeout(timeout) {
        Ok(Ok(addresses)) if !addresses.is_empty() => addresses,
        Ok(_) => return serde_json::json!({"status": "dns_failed"}),
        Err(_) => return serde_json::json!({"status": "timeout", "stage": "dns"}),
    };
    for address in addresses {
        let Some(remaining) = timeout
            .checked_sub(started.elapsed())
            .filter(|remaining| !remaining.is_zero())
        else {
            break;
        };
        if TcpStream::connect_timeout(&address, remaining).is_ok() {
            return serde_json::json!({
                "status": "reachable",
                "address": address.ip().to_string(),
                "elapsed_ms": started.elapsed().as_millis() as u64
            });
        }
    }
    serde_json::json!({"status": "unreachable", "elapsed_ms": started.elapsed().as_millis() as u64})
}

#[tauri::command]
fn clear_download_cache(
    data_dir: Option<String>,
    app: tauri::AppHandle,
) -> Result<serde_json::Value, String> {
    let root = repository_root(data_dir, &app);
    // The repository lock keeps pruning from racing another writer. Pruning
    // only removes verified manifests and complete part files.
    let _engine = open_engine(&root)?;
    let report =
        tele_drive_core::cache::maintain(&root, Some(0)).map_err(|error| error.to_string())?;
    serde_json::to_value(report).map_err(|error| error.to_string())
}

#[tauri::command]
fn maintenance_run(
    data_dir: Option<String>,
    app: tauri::AppHandle,
) -> Result<serde_json::Value, String> {
    let root = repository_root(data_dir, &app);
    let mut engine = open_engine(&root)?;
    tele_drive_cli::cache::maintain_all(&root, &mut engine).map_err(|error| error.to_string())
}

// ---------------------------------------------------------------------------
// UI settings commands
// ---------------------------------------------------------------------------

#[tauri::command]
fn load_ui_settings(data_dir: Option<String>, app: tauri::AppHandle) -> Result<Value, String> {
    let root = repository_root(data_dir, &app);
    serde_json::to_value(read_ui_settings(&root)).map_err(|error| error.to_string())
}

#[tauri::command]
fn save_ui_settings(
    data_dir: Option<String>,
    app: tauri::AppHandle,
    settings: UiSettings,
) -> Result<Value, String> {
    if !matches!(settings.locale.as_str(), "auto" | "zh-CN" | "en") {
        return Err("不支持的语言".into());
    }
    if !matches!(settings.theme.as_str(), "system" | "light" | "dark") {
        return Err("不支持的主题".into());
    }
    let mut settings = settings;
    settings.mountpoint = validate_mountpoint(&settings.mountpoint)?;
    let root = repository_root(data_dir, &app);
    let previous = read_ui_settings(&root);
    if settings.auto_start != previous.auto_start {
        set_autostart(settings.auto_start)?;
    }
    write_json_atomic(
        &root,
        "ui-settings.json",
        &serde_json::to_value(&settings).map_err(|error| error.to_string())?,
    )?;
    if let Ok(mut ui) = app.state::<AppState>().ui.lock() {
        *ui = settings.clone();
    }
    let locale = resolve_locale(&settings.locale);
    if let Some(tray) = app.tray_by_id("main-tray") {
        if let Ok(menu) = build_tray_menu(&app, locale) {
            let _ = tray.set_menu(Some(menu));
        }
    }
    serde_json::to_value(settings).map_err(|error| error.to_string())
}

// ---------------------------------------------------------------------------
// Login commands
// ---------------------------------------------------------------------------

fn find_bundled_tdlib(
    executable_dir: Option<&Path>,
    resource_dir: Option<&Path>,
) -> Option<PathBuf> {
    let mut candidates = Vec::new();
    if let Some(directory) = executable_dir {
        candidates.push(directory.join("tdjson.dll"));
        candidates.push(directory.join("tdlib").join("tdjson.dll"));
        candidates.push(directory.join("resources").join("tdlib").join("tdjson.dll"));
    }
    if let Some(resources) = resource_dir {
        candidates.push(resources.join("tdlib").join("tdjson.dll"));
        candidates.push(resources.join("resources").join("tdlib").join("tdjson.dll"));
        candidates.push(resources.join("tdjson.dll"));
    }
    candidates.into_iter().find(|path| path.is_file())
}

/// Locate a bundled TDLib next to the executable (portable package) or in
/// Tauri resources (installer package) before asking the user for a path.
fn detect_bundled_tdlib(app: &tauri::AppHandle) -> Option<String> {
    let executable = std::env::current_exe().ok();
    let executable_dir = executable.as_deref().and_then(Path::parent);
    let resources = app.path().resource_dir().ok();
    find_bundled_tdlib(executable_dir, resources.as_deref())
        .map(|path| path.to_string_lossy().to_string())
}

#[tauri::command]
fn login_start(
    data_dir: Option<String>,
    app: tauri::AppHandle,
    phone: bool,
    api_id: Option<i32>,
    api_hash: Option<String>,
    passphrase: String,
    tdlib_path: Option<String>,
) -> Result<Value, String> {
    let state = app.state::<AppState>();
    {
        let login = state.login.lock().map_err(|_| "state busy".to_string())?;
        if login.is_some() {
            return Err("登录已在进行中".into());
        }
    }
    let root = repository_root(data_dir.clone(), &app);
    let ui = read_ui_settings(&root);
    let tdlib = tdlib_path
        .filter(|path| !path.trim().is_empty())
        .or_else(|| Some(ui.tdlib_path.clone()).filter(|path| !path.is_empty()))
        .or_else(|| std::env::var("TELE_DRIVE_TDLIB").ok())
        .or_else(|| detect_bundled_tdlib(&app))
        .ok_or_else(|| "需要提供 TDLib 动态库路径（tdjson.dll）".to_string())?;
    let library = PathBuf::from(tdlib.trim());
    let library = if library.is_absolute() {
        library
    } else {
        std::env::current_dir()
            .map_err(|error| error.to_string())?
            .join(library)
    };
    if !library.is_file() {
        return Err(format!("找不到 TDLib 动态库：{}", library.display()));
    }
    if !missing_vc_runtime_components().is_empty() {
        return Err("vc_runtime_missing".into());
    }
    let api_id = api_id
        .or_else(|| {
            std::env::var("TELE_DRIVE_API_ID")
                .ok()
                .and_then(|value| value.trim().parse::<i32>().ok())
        })
        .ok_or_else(|| "需要 api_id，或在环境变量 TELE_DRIVE_API_ID 中提供".to_string())?;
    let api_hash = api_hash
        .filter(|value| !value.trim().is_empty())
        .or_else(|| std::env::var("TELE_DRIVE_API_HASH").ok())
        .ok_or_else(|| "需要 api_hash，或在环境变量 TELE_DRIVE_API_HASH 中提供".to_string())?;
    let credentials = desktop::Credentials {
        api_id,
        api_hash: api_hash.trim().to_string(),
        passphrase,
    };
    credentials.validate().map_err(|error| error.to_string())?;
    let (sender, receiver) = mpsc::channel::<String>();
    let cancel = Arc::new(AtomicBool::new(false));
    *state.login.lock().map_err(|_| "state busy".to_string())? = Some(LoginControl {
        sender,
        cancel: cancel.clone(),
    });
    let locale = resolve_locale(&ui.locale);
    let app_handle = app.clone();
    let cancel_thread = cancel.clone();
    let credentials_thread = credentials.clone();
    let library_thread = library.clone();
    let root_thread = root.clone();
    std::thread::spawn(move || {
        let app_for_prompt = app_handle.clone();
        let cancel_for_prompt = cancel_thread.clone();
        let prompt = move |kind: &str| -> Result<String, Box<dyn std::error::Error>> {
            let _ = app_for_prompt.emit("login-event", json!({"kind": "prompt", "prompt": kind}));
            loop {
                if cancel_for_prompt.load(Ordering::Relaxed) {
                    return Err(locale_message("error.cancelled").into());
                }
                match receiver.recv_timeout(Duration::from_millis(200)) {
                    Ok(value) => return Ok(value),
                    Err(mpsc::RecvTimeoutError::Timeout) => continue,
                    Err(mpsc::RecvTimeoutError::Disconnected) => {
                        return Err(locale_message("error.cancelled").into());
                    }
                }
            }
        };
        let app_for_qr = app_handle.clone();
        let show_qr = move |link: &str| -> Result<(), Box<dyn std::error::Error>> {
            let svg = telegram::qr_svg(link)?;
            let _ = app_for_qr.emit(
                "login-event",
                json!({"kind": "qr", "link": link, "svg": svg}),
            );
            Ok(())
        };
        let result = desktop::login(
            &library_thread,
            &root_thread,
            phone,
            locale,
            &credentials_thread,
            prompt,
            show_qr,
            Some(cancel_thread.clone()),
        );
        let state = app_handle.state::<AppState>();
        match result {
            Ok(report) => {
                let user_id = report["user_id"].as_i64().unwrap_or(0);
                if let Ok(mut stored) = state.credentials.lock() {
                    *stored = Some(StoredCredentials {
                        creds: credentials_thread,
                        tdlib_path: library_thread,
                        user_id,
                    });
                }
                if let Ok(mut login) = state.login.lock() {
                    *login = None;
                }
                let _ =
                    app_handle.emit("login-event", json!({"kind": "ready", "user_id": user_id}));
            }
            Err(error) => {
                if let Ok(mut login) = state.login.lock() {
                    *login = None;
                }
                let report = locale.error_json(error.as_ref());
                let _ = app_handle.emit(
                    "login-event",
                    json!({
                        "kind": "error",
                        "code": report["code"],
                        "error": report["error"],
                        "details": report["details"]
                    }),
                );
            }
        }
    });
    Ok(json!({"status": "started"}))
}

#[tauri::command]
fn login_submit(app: tauri::AppHandle, value: String) -> Result<(), String> {
    let state = app.state::<AppState>();
    let login = state.login.lock().map_err(|_| "state busy".to_string())?;
    let Some(control) = login.as_ref() else {
        return Err("当前没有进行中的登录".into());
    };
    control
        .sender
        .send(value)
        .map_err(|_| "登录会话已结束".to_string())
}

#[tauri::command]
fn login_cancel(app: tauri::AppHandle) -> Result<(), String> {
    let state = app.state::<AppState>();
    let login = state.login.lock().map_err(|_| "state busy".to_string())?;
    if let Some(control) = login.as_ref() {
        control.cancel.store(true, Ordering::Relaxed);
    }
    Ok(())
}

fn require_credentials(app: &tauri::AppHandle) -> Result<StoredCredentials, String> {
    let state = app.state::<AppState>();
    let stored = state
        .credentials
        .lock()
        .map_err(|_| "state busy".to_string())?
        .clone();
    stored.ok_or_else(|| "login_required: 请先登录 Telegram".to_string())
}

fn localized_error(error: &(dyn std::error::Error + 'static), locale: Locale) -> String {
    let report = locale.error_json(error);
    let text = report["error"].as_str().unwrap_or("操作失败").to_string();
    let code = report["code"].as_str().unwrap_or("error.operation");
    format!("{text} ({code})")
}

// ---------------------------------------------------------------------------
// Space, refresh, admin, recovery commands
// ---------------------------------------------------------------------------

#[tauri::command]
async fn space_create(data_dir: Option<String>, app: tauri::AppHandle) -> Result<Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let root = repository_root(data_dir.clone(), &app);
        let stored = require_credentials(&app)?;
        let locale = resolve_locale(&read_ui_settings(&root).locale);
        let telegram_dir = root.join("telegram");
        std::fs::create_dir_all(&telegram_dir).map_err(|error| error.to_string())?;
        let receipt = telegram_dir.join("space.json");
        let report = desktop::initialize_space(
            &stored.tdlib_path,
            &root,
            &stored.creds,
            &receipt,
            locale,
            None,
            None,
        )
        .map_err(|error| localized_error(error.as_ref(), locale))?;
        if let Ok(bytes) = std::fs::read(&receipt) {
            if let Ok(state) = serde_json::from_slice::<Value>(&bytes) {
                let _ = telegram::sync_receipt_bindings(&root, &state);
            }
        }
        Ok(json!({"space": report}))
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn space_topic_create(
    data_dir: Option<String>,
    app: tauri::AppHandle,
    name: String,
) -> Result<Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let root = repository_root(data_dir.clone(), &app);
        let stored = require_credentials(&app)?;
        let locale = resolve_locale(&read_ui_settings(&root).locale);
        let receipt = root.join("telegram/space.json");
        if !receipt.is_file() {
            return Err("尚未创建存储空间".into());
        }
        let report = desktop::ensure_space_topic(
            &stored.tdlib_path,
            &root,
            &stored.creds,
            &receipt,
            &name,
            locale,
            None,
            None,
        )
        .map_err(|error| localized_error(error.as_ref(), locale))?;
        Ok(json!({"topic": report}))
    })
    .await
    .map_err(|error| error.to_string())?
}

/// Validate a source space receipt before attempting same-group takeover.
/// The current repository receipt is never accepted as its own source.
fn validate_takeover_source(root: &Path, source_space: &str) -> Result<PathBuf, String> {
    let trimmed = source_space.trim();
    if trimmed.is_empty() {
        return Err("请填写源空间回执（space.json）路径".to_string());
    }
    let path = PathBuf::from(trimmed);
    if !path.is_file() {
        return Err(format!("源空间回执不存在: {trimmed}"));
    }
    let canonical = path.canonicalize().map_err(|error| error.to_string())?;
    if let Ok(target) = root.join("telegram/space.json").canonicalize() {
        if target == canonical {
            return Err("源空间回执不能与当前仓库空间回执相同".to_string());
        }
    }
    let bytes =
        std::fs::read(&canonical).map_err(|error| format!("无法读取源空间回执: {error}"))?;
    let value: Value =
        serde_json::from_slice(&bytes).map_err(|error| format!("源空间回执解析失败: {error}"))?;
    let operation_id = value["operation_id"]
        .as_str()
        .filter(|id| id.len() == 64 && id.bytes().all(|byte| byte.is_ascii_hexdigit()));
    let expected_title = operation_id.map(|id| format!("Tele-Drive {}", &id[..24]));
    let valid = value["version"] == 1
        && value["kind"] == "tele-drive-space"
        && value["status"] == "ready"
        && expected_title
            .as_deref()
            .is_some_and(|title| value["title"] == title)
        && value["chat_id"]
            .as_str()
            .and_then(|id| id.parse::<i64>().ok())
            .is_some_and(|id| id < 0)
        && value["account_id"]
            .as_str()
            .and_then(|id| id.parse::<i64>().ok())
            .is_some_and(|id| id > 0)
        && value["directories"].is_object();
    if !valid {
        return Err("源文件不是受支持的已就绪 Tele-Drive 空间回执".to_string());
    }
    Ok(canonical)
}

#[tauri::command]
async fn space_takeover(
    data_dir: Option<String>,
    app: tauri::AppHandle,
    source_space: String,
) -> Result<Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let root = repository_root(data_dir.clone(), &app);
        let source = validate_takeover_source(&root, &source_space)?;
        let stored = require_credentials(&app)?;
        let locale = resolve_locale(&read_ui_settings(&root).locale);
        let telegram_dir = root.join("telegram");
        std::fs::create_dir_all(&telegram_dir).map_err(|error| error.to_string())?;
        let receipt = telegram_dir.join("space.json");
        let report = desktop::takeover_space(
            &stored.tdlib_path,
            &root,
            &stored.creds,
            &source,
            &receipt,
            locale,
            None,
            None,
        )
        .map_err(|error| localized_error(error.as_ref(), locale))?;
        if let Ok(bytes) = std::fs::read(&receipt) {
            if let Ok(state) = serde_json::from_slice::<Value>(&bytes) {
                telegram::sync_receipt_bindings(&root, &state)
                    .map_err(|error| error.to_string())?;
            }
        }
        Ok(json!({"space": report}))
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn remote_refresh(data_dir: Option<String>, app: tauri::AppHandle) -> Result<Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let root = repository_root(data_dir.clone(), &app);
        let mut report = json!({
            "status": "refreshed",
            "bindings_synced": false,
            "catalogue_imported": false,
            "source": "none"
        });
        let Some(space) = read_json(root.join("telegram/space.json")) else {
            return Ok(report);
        };
        telegram::sync_receipt_bindings(&root, &space).map_err(|error| error.to_string())?;
        report["bindings_synced"] = true.into();
        let Some(stored) = app
            .state::<AppState>()
            .credentials
            .lock()
            .ok()
            .and_then(|credentials| credentials.clone())
        else {
            report["network_skipped"] = "login_required".into();
            return Ok(report);
        };
        let locale = resolve_locale(&read_ui_settings(&root).locale);
        let telegram_dir = root.join("telegram");
        std::fs::create_dir_all(&telegram_dir).map_err(|error| error.to_string())?;
        let temporary = tempfile::tempdir_in(&telegram_dir).map_err(|error| error.to_string())?;
        let output = temporary.path().join("catalogue.json");
        let publication = telegram_dir.join("catalogue-publication.json");
        let fetched = if publication.is_file() {
            desktop::fetch_catalogue(
                &stored.tdlib_path,
                &root,
                &stored.creds,
                &publication,
                &output,
                locale,
                None,
                None,
            )
        } else if let Some(chat) = space["chat_id"]
            .as_str()
            .and_then(|value| value.parse::<i64>().ok())
        {
            desktop::discover_catalogue(
                &stored.tdlib_path,
                &root,
                &stored.creds,
                chat,
                &output,
                10,
                locale,
                None,
                None,
            )
        } else {
            Ok(json!({"status": "skipped", "reason": "no_space_chat"}))
        };
        match fetched {
            Ok(value) if output.exists() => {
                let imported = recovery::catalogue_import_local(&output, &root)
                    .map_err(|error| error.to_string())?;
                report["catalogue_imported"] = true.into();
                report["source"] = "telegram_snapshot".into();
                report["catalogue"] = value;
                report["import"] = imported;
            }
            Ok(value) => {
                report["catalogue"] = value;
            }
            Err(error) => {
                report["catalogue_error"] = localized_error(error.as_ref(), locale).into();
            }
        }
        Ok(report)
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn admin_check(
    data_dir: Option<String>,
    app: tauri::AppHandle,
    user_id: i64,
) -> Result<Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let root = repository_root(data_dir.clone(), &app);
        let stored = require_credentials(&app)?;
        let space = read_json(root.join("telegram/space.json"))
            .ok_or_else(|| "尚未创建存储空间".to_string())?;
        let chat = space["chat_id"]
            .as_str()
            .and_then(|value| value.parse::<i64>().ok())
            .ok_or_else(|| "存储空间缺少会话标识".to_string())?;
        let locale = resolve_locale(&read_ui_settings(&root).locale);
        desktop::check_admin(
            &stored.tdlib_path,
            &root,
            &stored.creds,
            chat,
            user_id,
            locale,
            None,
            None,
        )
        .map_err(|error| localized_error(error.as_ref(), locale))
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn recovery_export(
    data_dir: Option<String>,
    app: tauri::AppHandle,
    output: String,
) -> Result<Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let root = repository_root(data_dir.clone(), &app);
        let telegram_dir = root.join("telegram");
        std::fs::create_dir_all(&telegram_dir).map_err(|error| error.to_string())?;
        let temporary = tempfile::tempdir_in(&telegram_dir).map_err(|error| error.to_string())?;
        let catalogue = temporary.path().join("catalogue.json");
        let locale = resolve_locale(&read_ui_settings(&root).locale);
        let exported = recovery::catalogue_export_local(&root, &catalogue)
            .map_err(|error| localized_error(error.as_ref(), locale))?;
        let package = recovery::catalogue_export(&catalogue, Path::new(&output))
            .map_err(|error| localized_error(error.as_ref(), locale))?;
        Ok(json!({"catalogue": exported, "package": package, "output": output}))
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
fn recovery_inspect(path: String) -> Result<Value, String> {
    recovery::inspect(Path::new(&path)).map_err(|error| error.to_string())
}

#[tauri::command]
async fn remote_range_read(
    data_dir: Option<String>,
    app: tauri::AppHandle,
    path: String,
    offset: u64,
    length: u32,
) -> Result<Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let root = repository_root(data_dir.clone(), &app);
        let stored = require_credentials(&app)?;
        let engine = open_engine(&root)?;
        let version = engine
            .latest_remote_versions()
            .map_err(|error| error.to_string())?
            .into_iter()
            .find(|version| version.path.eq_ignore_ascii_case(&path))
            .ok_or_else(|| "远端版本不存在".to_string())?;
        drop(engine);
        let vault_key = app
            .state::<AppState>()
            .vault_key
            .lock()
            .ok()
            .and_then(|key| *key);
        let locale = resolve_locale(&read_ui_settings(&root).locale);
        let result = desktop::remote_range(
            &stored.tdlib_path,
            &root,
            &stored.creds,
            telegram::RemoteRangeRequest {
                chat: version.chat_id,
                message_id: version.message_id,
                sha256: &version.sha256,
                content_sha256: &version.content_sha256,
                multipart: version.multipart,
                encrypted: version.encrypted,
                key: vault_key.as_ref(),
                offset,
                length,
            },
            locale,
            None,
            None,
        )
        .map_err(|error| localized_error(error.as_ref(), locale))?;
        let preview: String = result
            .bytes
            .iter()
            .take(32)
            .map(|byte| format!("{byte:02x}"))
            .collect();
        Ok(json!({"report": result.report, "preview_hex": preview}))
    })
    .await
    .map_err(|error| error.to_string())?
}

fn decode_uri_component(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut output = Vec::with_capacity(bytes.len());
    let mut index = 0_usize;
    while index < bytes.len() {
        if bytes[index] == b'%' && index + 2 < bytes.len() {
            if let Ok(byte) = u8::from_str_radix(&value[index + 1..index + 3], 16) {
                output.push(byte);
                index += 3;
                continue;
            }
        }
        output.push(bytes[index]);
        index += 1;
    }
    String::from_utf8_lossy(&output).into_owned()
}

fn query_parameter(query: &str, name: &str) -> Option<String> {
    for pair in query.split('&') {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        if decode_uri_component(key) == name {
            return Some(decode_uri_component(value));
        }
    }
    None
}

fn media_content_type(path: &str) -> &'static str {
    let extension = path
        .rsplit('.')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    match extension.as_str() {
        "mp4" | "m4v" => "video/mp4",
        "webm" => "video/webm",
        "mov" => "video/quicktime",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        "svg" => "image/svg+xml",
        _ => "application/octet-stream",
    }
}

fn parse_byte_range(
    header: Option<&str>,
    file_size: u64,
    max_chunk: u64,
) -> Result<(u64, u64), ()> {
    if file_size == 0 {
        return Ok((0, 0));
    }
    let Some(header) = header else {
        let end = max_chunk.min(file_size) - 1;
        return Ok((0, end));
    };
    let value = header.trim().strip_prefix("bytes=").ok_or(())?;
    if value.contains(',') {
        return Err(());
    }
    let (start_text, end_text) = value.split_once('-').ok_or(())?;
    let (start, end) = if start_text.is_empty() {
        let suffix = end_text.parse::<u64>().map_err(|_| ())?;
        if suffix == 0 {
            return Err(());
        }
        (file_size.saturating_sub(suffix), file_size - 1)
    } else {
        let start = start_text.parse::<u64>().map_err(|_| ())?;
        if start >= file_size {
            return Err(());
        }
        let end = if end_text.is_empty() {
            file_size - 1
        } else {
            end_text.parse::<u64>().map_err(|_| ())?.min(file_size - 1)
        };
        if end < start {
            return Err(());
        }
        (start, end)
    };
    let end = end.min(start.saturating_add(max_chunk.saturating_sub(1)));
    Ok((start, end))
}

fn stream_size_cache() -> &'static Mutex<HashMap<String, u64>> {
    static SIZES: OnceLock<Mutex<HashMap<String, u64>>> = OnceLock::new();
    SIZES.get_or_init(|| Mutex::new(HashMap::new()))
}

fn cached_stream_size(key: &str) -> Option<u64> {
    stream_size_cache()
        .lock()
        .ok()
        .and_then(|sizes| sizes.get(key).copied())
}

fn remember_stream_size(key: String, size: u64) {
    if let Ok(mut sizes) = stream_size_cache().lock() {
        sizes.insert(key, size);
    }
}

fn retry_stream_request<T>(
    mut request: impl FnMut() -> Result<T, (String, bool)>,
) -> Result<T, String> {
    let mut last_error = String::new();
    for attempt in 0..3 {
        match request() {
            Ok(value) => return Ok(value),
            Err((error, retryable)) => {
                last_error = error;
                if !retryable || attempt == 2 {
                    return Err(last_error);
                }
                std::thread::sleep(Duration::from_millis(120));
            }
        }
    }
    Err(last_error)
}

fn stream_error_retryable(error: &(dyn std::error::Error + 'static)) -> bool {
    let code = Locale::En.error_json(error)["code"]
        .as_str()
        .unwrap_or("error.operation")
        .to_string();
    !matches!(
        code.as_str(),
        "error.integrity"
            | "error.transfer_input"
            | "error.receipt"
            | "error.multipart_receipt"
            | "error.vault_material"
            | "error.authentication_required"
            | "error.login_required"
    )
}

fn resolve_stream_file_size(
    cached: Option<u64>,
    range_request: &mut impl FnMut(u64, u32) -> Result<telegram::RemoteRange, (String, bool)>,
) -> Result<u64, String> {
    if let Some(size) = cached {
        return Ok(size);
    }
    let probe = retry_stream_request(|| range_request(0, 1))?;
    probe.report["file_size"]
        .as_u64()
        .ok_or_else(|| "remote file size missing".to_string())
}

fn stream_response_for_size(
    path: &str,
    range_header: Option<&str>,
    file_size: u64,
    range_request: &mut impl FnMut(u64, u32) -> Result<telegram::RemoteRange, (String, bool)>,
) -> Result<tauri::http::Response<Vec<u8>>, String> {
    use tauri::http::{
        header::{ACCEPT_RANGES, CACHE_CONTROL, CONTENT_LENGTH, CONTENT_RANGE, CONTENT_TYPE},
        Response, StatusCode,
    };
    let content_type = media_content_type(path);
    const MAX_CHUNK: u64 = 4 * 1024 * 1024;
    const MAX_FULL: u64 = 16 * 1024 * 1024;
    if range_header.is_none() && file_size <= MAX_FULL {
        let bytes = if file_size == 0 {
            Vec::new()
        } else {
            let length = file_size as u32;
            let result = retry_stream_request(|| {
                let result = range_request(0, length)?;
                if result.bytes.len() as u64 != file_size {
                    return Err(("remote range length mismatch".into(), true));
                }
                Ok(result)
            })?;
            result.bytes
        };
        return Response::builder()
            .status(StatusCode::OK)
            .header(CONTENT_TYPE, content_type)
            .header(ACCEPT_RANGES, "bytes")
            .header(CONTENT_LENGTH, bytes.len().to_string())
            .header(CACHE_CONTROL, "no-store")
            .body(bytes)
            .map_err(|error| error.to_string());
    }
    let (start, end) = match parse_byte_range(range_header, file_size, MAX_CHUNK) {
        Ok(range) => range,
        Err(()) => {
            return Response::builder()
                .status(StatusCode::RANGE_NOT_SATISFIABLE)
                .header(CONTENT_RANGE, format!("bytes */{file_size}"))
                .header(ACCEPT_RANGES, "bytes")
                .body(Vec::new())
                .map_err(|error| error.to_string());
        }
    };
    let length = if file_size == 0 {
        0
    } else {
        end.saturating_sub(start) + 1
    };
    let bytes = if length == 0 {
        Vec::new()
    } else {
        let result = retry_stream_request(|| {
            let result = range_request(start, length as u32)?;
            if result.bytes.len() as u64 != length {
                return Err(("remote range length mismatch".into(), true));
            }
            Ok(result)
        })?;
        result.bytes
    };
    Response::builder()
        .status(StatusCode::PARTIAL_CONTENT)
        .header(CONTENT_TYPE, content_type)
        .header(ACCEPT_RANGES, "bytes")
        .header(CONTENT_LENGTH, bytes.len().to_string())
        .header(CONTENT_RANGE, format!("bytes {start}-{end}/{file_size}"))
        .header(CACHE_CONTROL, "no-store")
        .body(bytes)
        .map_err(|error| error.to_string())
}

fn stream_remote_response(
    app: &tauri::AppHandle,
    request: &tauri::http::Request<Vec<u8>>,
) -> Result<tauri::http::Response<Vec<u8>>, String> {
    use tauri::http::header::RANGE;
    let raw_path = request.uri().path().trim_start_matches('/');
    let decoded = decode_uri_component(raw_path);
    let query = decoded
        .split_once('?')
        .map(|(_, query)| query.to_string())
        .or_else(|| request.uri().query().map(str::to_string))
        .unwrap_or_default();
    let path = query_parameter(&query, "path").ok_or_else(|| "missing path".to_string())?;
    let data_dir = query_parameter(&query, "dataDir");
    let root = repository_root(data_dir, app);
    // WebView2 cancels and replaces range requests during seeks. Serialize the
    // whole handler, including repository lookup and TDLib access, so a
    // finishing cancelled request cannot race a new one on the exclusive
    // repository/session/part-cache locks or surface a transient error.
    static STREAM_LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    let _guard = STREAM_LOCK
        .get_or_init(|| Mutex::new(()))
        .lock()
        .map_err(|_| "stream lock poisoned".to_string())?;
    let stored = require_credentials(app)?;
    let engine = open_engine(&root)?;
    let version = engine
        .latest_remote_versions()
        .map_err(|error| error.to_string())?
        .into_iter()
        .find(|version| version.path.eq_ignore_ascii_case(&path))
        .ok_or_else(|| "remote version missing".to_string())?;
    drop(engine);
    let vault_key = app
        .state::<AppState>()
        .vault_key
        .lock()
        .ok()
        .and_then(|key| *key);
    let locale = resolve_locale(&read_ui_settings(&root).locale);
    let mut range_request =
        |offset: u64, length: u32| -> Result<telegram::RemoteRange, (String, bool)> {
            desktop::remote_range(
                &stored.tdlib_path,
                &root,
                &stored.creds,
                telegram::RemoteRangeRequest {
                    chat: version.chat_id,
                    message_id: version.message_id,
                    sha256: &version.sha256,
                    content_sha256: &version.content_sha256,
                    multipart: version.multipart,
                    encrypted: version.encrypted,
                    key: vault_key.as_ref(),
                    offset,
                    length,
                },
                locale,
                None,
                None,
            )
            .map_err(|error| {
                let retryable = stream_error_retryable(error.as_ref());
                (localized_error(error.as_ref(), locale), retryable)
            })
        };
    let size_key = format!(
        "{}:{}:{}:{}",
        root.display(),
        version.chat_id,
        version.message_id,
        version.sha256.to_ascii_lowercase()
    );
    let cached_size = cached_stream_size(&size_key);
    let file_size = resolve_stream_file_size(cached_size, &mut range_request)?;
    if cached_size.is_none() {
        remember_stream_size(size_key, file_size);
    }
    let range_header = request
        .headers()
        .get(RANGE)
        .and_then(|value| value.to_str().ok());
    stream_response_for_size(&path, range_header, file_size, &mut range_request)
}

// ---------------------------------------------------------------------------
// Remote job commands
// ---------------------------------------------------------------------------

#[tauri::command]
fn remote_jobs(data_dir: Option<String>, app: tauri::AppHandle) -> Result<Value, String> {
    let root = repository_root(data_dir, &app);
    let state = app.state::<AppState>();
    let jobs = state.queue.snapshot(&root);
    let active = state.queue.lock().active.clone();
    Ok(json!({"jobs": jobs, "active": active}))
}

#[tauri::command]
fn remote_upload_start(
    data_dir: Option<String>,
    app: tauri::AppHandle,
    source: String,
    path: String,
    part_size: Option<u64>,
) -> Result<Value, String> {
    let root = repository_root(data_dir.clone(), &app);
    let source_path = PathBuf::from(&source);
    if !source_path.is_file() {
        return Err("源文件不存在".into());
    }
    let logical = path.trim().to_string();
    let relative = logical.trim_start_matches('/');
    let Some((directory, rest)) = relative.split_once('/') else {
        return Err("上传目标需要是 /目录/文件名".into());
    };
    if directory.is_empty() || rest.is_empty() {
        return Err("上传目标需要是 /目录/文件名".into());
    }
    let space = read_json(root.join("telegram/space.json"))
        .ok_or_else(|| "尚未创建存储空间，请先在存储空间对话框中新建空间".to_string())?;
    if space["status"] != "ready"
        || space["directories"][directory.to_lowercase()]["status"] != "ready"
    {
        return Err(format!("目录话题 {directory} 尚未映射，请先创建目录话题"));
    }
    let part_size = part_size
        .unwrap_or(8 * 1024 * 1024)
        .clamp(1024 * 1024, 1024 * 1024 * 1024);
    let title = source_path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("upload.bin")
        .to_string();
    let request = json!({
        "source": source,
        "path": logical,
        "part_size": part_size,
        "data_dir": data_dir
    });
    let state = app.state::<AppState>();
    let job = state
        .queue
        .enqueue(&root, "upload", &title, Some(logical), request, false)?;
    Ok(json!({"job": job}))
}

fn resolve_latest_version(
    root: &Path,
    path: &str,
) -> Result<tele_drive_core::RemoteVersion, String> {
    let engine = open_engine(root)?;
    engine
        .latest_remote_versions()
        .map_err(|error| error.to_string())?
        .into_iter()
        .find(|version| version.path.eq_ignore_ascii_case(path))
        .ok_or_else(|| "远端版本不存在".to_string())
}

#[tauri::command]
fn pending_upload_start(
    data_dir: Option<String>,
    app: tauri::AppHandle,
    path: String,
    part_size: Option<u64>,
) -> Result<Value, String> {
    let root = repository_root(data_dir.clone(), &app);
    let mut engine = open_engine(&root)?;
    let staged = engine
        .staged_file(&path)
        .map_err(|error| error.to_string())?
        .ok_or_else(|| "暂存文件不存在".to_string())?;
    if staged.state == tele_drive_core::StagingState::Uploaded
        && staged.sha256.is_some()
        && staged.sha256 == staged.uploaded_sha256
    {
        return Err("already_uploaded: 该暂存文件已上传".into());
    }
    if staged.state == tele_drive_core::StagingState::Dirty || staged.sha256.is_none() {
        engine
            .flush_staged(&staged.path)
            .map_err(|error| error.to_string())?;
    }
    let staged = engine
        .staged_file(&staged.path)
        .map_err(|error| error.to_string())?
        .ok_or_else(|| "暂存文件不存在".to_string())?;
    let temporary_root = root.join("telegram").join("uploads").join("tmp");
    std::fs::create_dir_all(&temporary_root).map_err(|error| error.to_string())?;
    let temporary_directory = tempfile::Builder::new()
        .prefix("tele-drive-upload-")
        .tempdir_in(&temporary_root)
        .map_err(|error| error.to_string())?
        .keep();
    let source = temporary_directory.join("upload.bin");
    if let Err(error) = engine.export_staged(&staged.path, &source) {
        let _ = std::fs::remove_dir_all(&temporary_directory);
        return Err(error.to_string());
    }
    drop(engine);
    let logical = staged.path.clone();
    let relative = logical.trim_start_matches('/');
    let Some((directory, rest)) = relative.split_once('/') else {
        return Err("待上传路径需要位于顶层目录话题下".into());
    };
    if directory.is_empty() || rest.is_empty() {
        return Err("待上传路径需要位于顶层目录话题下".into());
    }
    let space = read_json(root.join("telegram/space.json")).ok_or_else(|| {
        "space_missing: 尚未创建存储空间，请先在存储空间对话框中新建空间".to_string()
    })?;
    if space["status"] != "ready"
        || space["directories"][directory.to_lowercase()]["status"] != "ready"
    {
        return Err(format!(
            "topic_missing: 目录话题 {directory} 尚未映射，请先创建目录话题"
        ));
    }
    let part_size = part_size
        .unwrap_or(8 * 1024 * 1024)
        .clamp(1024 * 1024, 1024 * 1024 * 1024);
    let title = logical
        .rsplit('/')
        .next()
        .unwrap_or("upload.bin")
        .to_string();
    let request = json!({
        "source": source.to_string_lossy(),
        "path": logical,
        "part_size": part_size,
        "data_dir": data_dir,
        "staging_path": staged.path,
        "temporary_source_dir": temporary_directory
    });
    let state = app.state::<AppState>();
    let job = state
        .queue
        .enqueue(&root, "upload", &title, Some(staged.path), request, false)?;
    Ok(json!({"job": job}))
}

#[tauri::command]
fn remote_download_start(
    data_dir: Option<String>,
    app: tauri::AppHandle,
    path: String,
    destination: Option<String>,
    version: Option<u64>,
) -> Result<Value, String> {
    let root = repository_root(data_dir.clone(), &app);
    let version = match version {
        Some(number) => {
            let engine = open_engine(&root)?;
            engine
                .remote_versions_for_path(&path)
                .map_err(|error| error.to_string())?
                .into_iter()
                .find(|item| item.version == number)
                .ok_or_else(|| format!("remote version {number} not found for {path}"))?
        }
        None => resolve_latest_version(&root, &path)?,
    };
    let destination = destination.unwrap_or_default();
    let request = json!({
        "path": version.path,
        "destination": destination,
        "expected": {
            "chat_id": version.chat_id,
            "message_id": version.message_id,
            "sha256": version.sha256,
            "content_sha256": version.content_sha256,
            "multipart": version.multipart,
            "encrypted": version.encrypted
        },
        "data_dir": data_dir
    });
    let title = version
        .path
        .rsplit('/')
        .next()
        .unwrap_or("download.bin")
        .to_string();
    let state = app.state::<AppState>();
    let job = state.queue.enqueue(
        &root,
        "download",
        &title,
        Some(version.path.clone()),
        request,
        false,
    )?;
    record_recent_best_effort(&root, &version.path, "remote", "download");
    Ok(json!({"job": job}))
}

#[tauri::command]
fn remote_open_start(
    data_dir: Option<String>,
    app: tauri::AppHandle,
    path: String,
) -> Result<Value, String> {
    let root = repository_root(data_dir.clone(), &app);
    let version = resolve_latest_version(&root, &path)?;
    let downloads = root.join("downloads");
    std::fs::create_dir_all(&downloads).map_err(|error| error.to_string())?;
    let name = version.path.rsplit('/').next().unwrap_or("download.bin");
    let destination = downloads.join(safe_file_name(name));
    let request = json!({
        "path": version.path,
        "destination": destination,
        "expected": {
            "chat_id": version.chat_id,
            "message_id": version.message_id,
            "sha256": version.sha256,
            "content_sha256": version.content_sha256,
            "multipart": version.multipart,
            "encrypted": version.encrypted
        },
        "data_dir": data_dir
    });
    let title = name.to_string();
    let state = app.state::<AppState>();
    let job = state.queue.enqueue(
        &root,
        "download",
        &title,
        Some(version.path.clone()),
        request,
        true,
    )?;
    record_recent_best_effort(&root, &version.path, "remote", "open");
    Ok(json!({"job": job}))
}

#[tauri::command]
fn open_local_in_explorer(
    data_dir: Option<String>,
    app: tauri::AppHandle,
    path: String,
) -> Result<Value, String> {
    let root = repository_root(data_dir, &app);
    let engine = open_engine(&root)?;
    let downloads = root.join("downloads");
    std::fs::create_dir_all(&downloads).map_err(|error| error.to_string())?;
    let name = safe_file_name(path.rsplit('/').next().unwrap_or("download.bin"));
    let destination = downloads.join(name);
    if destination.exists() {
        reveal_in_explorer(&destination);
        record_recent_best_effort(&root, &path, "local", "open");
        return Ok(json!({"status": "existing", "destination": destination}));
    }
    if engine
        .staged_file(&path)
        .map_err(|error| error.to_string())?
        .is_some()
    {
        engine
            .export_staged(&path, &destination)
            .map_err(|error| error.to_string())?;
        reveal_in_explorer(&destination);
        record_recent_best_effort(&root, &path, "local", "open");
        return Ok(json!({"status": "exported_staging", "destination": destination}));
    }
    let report = engine
        .export(&path, &destination)
        .map_err(|error| error.to_string())?;
    reveal_in_explorer(&destination);
    record_recent_best_effort(&root, &path, "local", "open");
    Ok(json!({"status": "exported", "destination": destination, "file": report}))
}

#[tauri::command]
fn remote_restore_start(
    data_dir: Option<String>,
    app: tauri::AppHandle,
    package: String,
    destination: String,
) -> Result<Value, String> {
    let root = repository_root(data_dir.clone(), &app);
    let package_path = PathBuf::from(&package);
    if !package_path.is_file() {
        return Err("恢复包不存在".into());
    }
    if destination.trim().is_empty() {
        return Err("需要选择恢复目标目录".into());
    }
    let title = package_path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("recovery.json")
        .to_string();
    let request = json!({
        "package": package,
        "destination": destination,
        "data_dir": data_dir
    });
    let state = app.state::<AppState>();
    let job = state
        .queue
        .enqueue(&root, "restore", &title, None, request, false)?;
    Ok(json!({"job": job}))
}

#[tauri::command]
fn remote_cancel(app: tauri::AppHandle, job_id: String) -> Result<Value, String> {
    let state = app.state::<AppState>();
    let job = state.queue.cancel(&job_id)?;
    Ok(json!({"job": job}))
}

#[tauri::command]
fn remote_retry(app: tauri::AppHandle, job_id: String) -> Result<Value, String> {
    let state = app.state::<AppState>();
    let job = state.queue.retry(&job_id)?;
    Ok(json!({"job": job}))
}

// ---------------------------------------------------------------------------
// WinFsp status and mount commands
// ---------------------------------------------------------------------------

#[tauri::command]
fn vc_runtime_status() -> Value {
    let missing = missing_vc_runtime_components();
    json!({
        "installed": missing.is_empty(),
        "missing": missing,
    })
}

#[tauri::command]
fn dependency_status() -> Value {
    json!({
        "vc_runtime": {
            "installed": missing_vc_runtime_components().is_empty(),
            "download_url": VC_RUNTIME_DOWNLOAD_URL,
        },
        "webview2": {
            // The calling Windows webview is itself a running WebView2 instance.
            "installed": cfg!(windows),
            "download_url": WEBVIEW2_DOWNLOAD_URL,
        },
        "winfsp": {
            "installed": winfsp_runtime_installed(),
            "download_url": WINFSP_DOWNLOAD_URL,
        },
    })
}

#[tauri::command]
fn winfsp_status() -> Value {
    json!({
        "installed": winfsp_runtime_installed(),
        "download_url": WINFSP_DOWNLOAD_URL,
    })
}

#[tauri::command]
fn open_winfsp_repository() -> Result<(), String> {
    open_external_url(WINFSP_REPOSITORY_URL)
}

#[tauri::command]
fn open_winfsp_site() -> Result<(), String> {
    open_external_url(WINFSP_DOWNLOAD_URL)
}

#[tauri::command]
fn open_dependency_download(component: String) -> Result<(), String> {
    let url = match component.as_str() {
        "vc_runtime" => VC_RUNTIME_DOWNLOAD_URL,
        "webview2" => WEBVIEW2_DOWNLOAD_URL,
        "winfsp" => WINFSP_DOWNLOAD_URL,
        _ => return Err("dependency_unknown".into()),
    };
    open_external_url(url)
}

fn start_mount(
    app: &tauri::AppHandle,
    data_dir: Option<String>,
    mountpoint: String,
) -> Result<Value, String> {
    let state = app.state::<AppState>();
    let mountpoint = validate_mountpoint(&mountpoint)?;
    if !winfsp_runtime_installed() {
        return Err("winfsp_missing".into());
    }
    let mut mount = state.mount.lock().map_err(|_| "state busy".to_string())?;
    if mount.is_some() {
        return Err("已有一个只读盘正在挂载".into());
    }
    let root = repository_root(data_dir, app);
    let engine = open_engine(&root)?;
    let stop = Arc::new(AtomicBool::new(false));
    let stop_thread = stop.clone();
    let mountpoint_thread = mountpoint.clone();
    let app_thread = app.clone();
    let stop_identity = stop.clone();
    let (ready_tx, ready_rx) = mpsc::sync_channel::<Result<(), String>>(1);
    std::thread::spawn(move || {
        let result = tele_drive_cli::mount::serve_until(
            engine,
            &mountpoint_thread,
            || {
                let _ = ready_tx.send(Ok(()));
            },
            || stop_thread.load(Ordering::Relaxed),
        );
        if let Err(error) = result {
            let _ = ready_tx.send(Err(error.to_string()));
        }
        let state = app_thread.state::<AppState>();
        let result = state.mount.lock();
        if let Ok(mut mount) = result {
            let same = mount
                .as_ref()
                .is_some_and(|info| Arc::ptr_eq(&info.stop, &stop_identity));
            if same {
                *mount = None;
            }
        }
    });
    match ready_rx.recv_timeout(Duration::from_secs(20)) {
        Ok(Ok(())) => {
            *mount = Some(MountInfo {
                mountpoint: mountpoint.clone(),
                stop,
            });
            Ok(json!({"status": "mounted", "mountpoint": mountpoint}))
        }
        Ok(Err(error)) => Err(error),
        Err(_) => {
            stop.store(true, Ordering::Relaxed);
            Err("挂载只读盘超时".into())
        }
    }
}

fn stop_mount(app: &tauri::AppHandle) -> Result<Value, String> {
    let state = app.state::<AppState>();
    let stop = {
        let mount = state.mount.lock().map_err(|_| "state busy".to_string())?;
        match mount.as_ref() {
            Some(info) => info.stop.clone(),
            None => return Err("当前没有挂载只读盘".into()),
        }
    };
    stop.store(true, Ordering::Relaxed);
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let still_mounted = state
            .mount
            .lock()
            .map(|mount| mount.is_some())
            .unwrap_or(false);
        if !still_mounted {
            return Ok(json!({"status": "unmounted"}));
        }
        if Instant::now() >= deadline {
            return Err("卸载只读盘超时".into());
        }
        std::thread::sleep(Duration::from_millis(80));
    }
}

#[tauri::command]
async fn mount_start(
    data_dir: Option<String>,
    app: tauri::AppHandle,
    mountpoint: String,
) -> Result<Value, String> {
    tauri::async_runtime::spawn_blocking(move || start_mount(&app, data_dir, mountpoint))
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn mount_stop(app: tauri::AppHandle) -> Result<Value, String> {
    tauri::async_runtime::spawn_blocking(move || stop_mount(&app))
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
fn mount_status(app: tauri::AppHandle) -> Value {
    mount_summary(&app)
}

// ---------------------------------------------------------------------------
// Tray and window lifecycle
// ---------------------------------------------------------------------------

fn build_tray_menu(app: &tauri::AppHandle, locale: Locale) -> tauri::Result<Menu<tauri::Wry>> {
    let zh = matches!(locale, Locale::ZhCn);
    let show = MenuItem::with_id(
        app,
        "show",
        if zh {
            "显示主窗口"
        } else {
            "Show Tele-Drive"
        },
        true,
        None::<&str>,
    )?;
    let mount = MenuItem::with_id(
        app,
        "mount",
        if zh {
            "挂载只读盘"
        } else {
            "Mount read-only drive"
        },
        true,
        None::<&str>,
    )?;
    let unmount = MenuItem::with_id(
        app,
        "unmount",
        if zh {
            "卸载只读盘"
        } else {
            "Unmount drive"
        },
        true,
        None::<&str>,
    )?;
    let quit = MenuItem::with_id(
        app,
        "quit",
        if zh {
            "退出 Tele-Drive"
        } else {
            "Quit Tele-Drive"
        },
        true,
        None::<&str>,
    )?;
    Menu::with_items(app, &[&show, &mount, &unmount, &quit])
}

fn show_main_window(app: &tauri::AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let result = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .register_asynchronous_uri_scheme_protocol("teledrive", |ctx, request, responder| {
            let app = ctx.app_handle().clone();
            std::thread::spawn(move || {
                let response = match stream_remote_response(&app, &request) {
                    Ok(response) => response,
                    Err(error) => tauri::http::Response::builder()
                        .status(tauri::http::StatusCode::INTERNAL_SERVER_ERROR)
                        .header(
                            tauri::http::header::CONTENT_TYPE,
                            "text/plain; charset=utf-8",
                        )
                        .body(error.into_bytes())
                        .unwrap_or_else(|_| tauri::http::Response::new(Vec::new())),
                };
                responder.respond(response);
            });
        })
        .setup(|app| {
            let root = repository_root(None, app.handle());
            let ui = read_ui_settings(&root);
            app.manage(AppState {
                credentials: Mutex::new(None),
                login: Mutex::new(None),
                queue: Arc::new(JobQueue::default()),
                mount: Mutex::new(None),
                ui: Mutex::new(ui.clone()),
                vault_key: Mutex::new(None),
                local_runs: Mutex::new(HashMap::new()),
            });
            let locale = resolve_locale(&ui.locale);
            let menu = build_tray_menu(app.handle(), locale)?;
            let icon = tauri::image::Image::from_bytes(include_bytes!("../icons/icon.ico"))?;
            TrayIconBuilder::with_id("main-tray")
                .icon(icon)
                .menu(&menu)
                .tooltip("Tele-Drive")
                .on_menu_event(|app, event| match event.id().as_ref() {
                    "show" => show_main_window(app),
                    "mount" => {
                        let root = repository_root(None, app);
                        let mountpoint = read_ui_settings(&root).mountpoint;
                        match start_mount(app, None, mountpoint.clone()) {
                            Ok(_) => {
                                let _ = app.emit(
                                    "desktop-notice",
                                    json!({"code": "mount_started", "mountpoint": mountpoint}),
                                );
                            }
                            Err(error) => {
                                let _ = app.emit(
                                    "desktop-notice",
                                    json!({"code": "mount_failed", "message": error}),
                                );
                            }
                        }
                    }
                    "unmount" => {
                        if let Err(error) = stop_mount(app) {
                            let _ = app.emit(
                                "desktop-notice",
                                json!({"code": "unmount_failed", "message": error}),
                            );
                        } else {
                            let _ = app.emit("desktop-notice", json!({"code": "unmounted"}));
                        }
                    }
                    "quit" => app.exit(0),
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        show_main_window(tray.app_handle());
                    }
                })
                .build(app)?;
            if ui.auto_start {
                let _ = set_autostart(true);
            }
            spawn_job_worker(app.handle().clone());
            spawn_sync_scheduler(app.handle().clone());
            if ui.auto_mount {
                let app_handle = app.handle().clone();
                let mountpoint = ui.mountpoint.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_millis(600));
                    match start_mount(&app_handle, None, mountpoint.clone()) {
                        Ok(_) => {
                            let _ = app_handle.emit(
                                "desktop-notice",
                                json!({"code": "mount_started", "mountpoint": mountpoint}),
                            );
                        }
                        Err(error) => {
                            let _ = app_handle.emit(
                                "desktop-notice",
                                json!({"code": "mount_failed", "message": error}),
                            );
                        }
                    }
                });
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                let state = window.state::<AppState>();
                let close_to_tray = state.ui.lock().map(|ui| ui.close_to_tray).unwrap_or(false);
                if close_to_tray {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            app_info,
            local_catalogue,
            local_directory_page,
            local_search_files,
            global_search,
            recent_files,
            record_recent_file,
            clear_recent_files,
            file_version_timeline,
            local_overview,
            trash_list,
            trash_restore,
            trash_empty,
            imported_list,
            import_scan,
            imported_download,
            imported_relink,
            reveal_local_path,
            sync_profiles,
            sync_profile_save,
            sync_profile_delete,
            sync_plan,
            sync_runs,
            sync_run_entries,
            sync_conflict_center,
            sync_conflict_resolve,
            sync_snapshot_export,
            sync_snapshot_import,
            sync_snapshot_pull,
            sync_snapshot_watch_list,
            sync_snapshot_watch_save,
            sync_snapshot_watch_delete,
            sync_snapshot_watch_run,
            backup_audit_schedule_list,
            backup_audit_schedule_save,
            backup_audit_schedule_delete,
            backup_audit_schedule_run,
            backup_audit_history,
            vault_status,
            vault_unlock,
            vault_lock,
            vault_create_enable,
            migration_jobs,
            migration_status,
            migration_plan,
            migration_run_start,
            migration_bundle_export,
            third_party_notices,
            content_backup_export,
            content_backup_coverage,
            diagnostics_export,
            activity_log_tail,
            upload_mode_set,
            content_backup_verify,
            content_backup_restore,
            sync_run_start,
            remote_catalogue,
            create_directory,
            enqueue_file,
            run_task,
            cancel_task,
            task_page,
            task_start,
            task_pause,
            task_cancel,
            task_retry,
            desktop_status,
            save_network_config,
            check_network,
            clear_download_cache,
            maintenance_run,
            load_ui_settings,
            save_ui_settings,
            login_start,
            login_submit,
            login_cancel,
            space_create,
            space_topic_create,
            space_takeover,
            remote_refresh,
            admin_check,
            recovery_export,
            recovery_inspect,
            remote_range_read,
            remote_jobs,
            remote_upload_start,
            pending_upload_start,
            remote_download_start,
            remote_open_start,
            open_local_in_explorer,
            remote_restore_start,
            remote_cancel,
            remote_retry,
            vc_runtime_status,
            dependency_status,
            winfsp_status,
            open_dependency_download,
            open_winfsp_repository,
            open_winfsp_site,
            mount_start,
            mount_stop,
            mount_status
        ])
        .run(tauri::generate_context!());
    if let Err(error) = result {
        eprintln!("error while running Tele-Drive desktop application: {error}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn windows_autostart_value_registers_and_removes_cleanly(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let value_name = format!("TeleDriveDesktopTest{}", std::process::id());
        set_windows_autostart_value(&value_name, true)?;
        let key = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
        let query = Command::new("reg")
            .args(["query", key, "/v", &value_name])
            .output()?;
        assert!(query.status.success());
        set_windows_autostart_value(&value_name, false)?;
        let query = Command::new("reg")
            .args(["query", key, "/v", &value_name])
            .output()?;
        assert!(!query.status.success());
        Ok(())
    }

    #[test]
    fn upload_temporary_plaintext_dirs_are_cleaned_unless_active(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let directory = tempfile::tempdir()?;
        let root = directory.path();
        let temporary_root = root.join("telegram").join("uploads").join("tmp");
        let active = temporary_root.join("active");
        let stale = temporary_root.join("stale");
        std::fs::create_dir_all(&active)?;
        std::fs::create_dir_all(&stale)?;
        std::fs::write(active.join("upload.bin"), b"active")?;
        std::fs::write(stale.join("upload.bin"), b"stale")?;
        let mut active_set = HashSet::new();
        active_set.insert(active.clone());
        cleanup_upload_temporary_dirs(root, &active_set);
        assert!(active.join("upload.bin").exists());
        assert!(!stale.exists());
        cleanup_upload_temporary_dirs(root, &HashSet::new());
        assert!(!active.exists());
        remove_job_temporary_source(&json!({"temporary_source_dir": active}));
        Ok(())
    }

    #[test]
    fn desktop_engine_registry_unlocks_encrypted_local_staging(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let directory = tempfile::tempdir()?;
        let root = directory.path().join("repository");
        std::fs::create_dir_all(&root)?;
        let (key, _) =
            tele_drive_cli::encryption::create_and_enable(&root, "desktop staging passphrase")?;
        register_vault_key(&root, key);
        assert!(tele_drive_core::has_local_key(&root));
        {
            let mut engine = open_engine(&root)?;
            engine.create_staged_file("/Docs/desktop.bin")?;
            engine.write_staged("/Docs/desktop.bin", 0, b"desktop encrypted staging")?;
            let flushed = engine.flush_staged("/Docs/desktop.bin")?;
            assert_eq!(flushed.size, 25);
            let raw = std::fs::read(root.join("staging").join(format!("{}.bin", flushed.id)))?;
            assert!(raw.starts_with(b"TDTSTG01"));
            assert!(!raw.windows(8).any(|window| window == b"desktop "));
            let exported = directory.path().join("exported.bin");
            engine.export_staged("/Docs/desktop.bin", &exported)?;
            assert_eq!(std::fs::read(exported)?, b"desktop encrypted staging");
        }
        // Direct Engine::open paths used by telegram::multipart_upload_to and
        // recovery::catalogue_import_local must see the same unlocked key.
        {
            let mut direct = tele_drive_core::Engine::open(&root)?;
            direct.create_staged_file("/Docs/direct.bin")?;
            direct.write_staged("/Docs/direct.bin", 0, b"direct encrypted path")?;
            direct.flush_staged("/Docs/direct.bin")?;
        }
        unregister_vault_key(&root);
        assert!(!tele_drive_core::has_local_key(&root));
        {
            let engine = open_engine(&root)?;
            assert!(engine.read_writable("/Docs/desktop.bin", 0, 100).is_err());
        }
        {
            let mut direct = tele_drive_core::Engine::open(&root)?;
            assert!(
                direct.create_staged_file("/Docs/locked.bin").is_err()
                    || direct
                        .write_staged("/Docs/locked.bin", 0, b"blocked")
                        .is_err()
            );
        }
        register_vault_key(&root, key);
        {
            let engine = open_engine(&root)?;
            assert_eq!(
                engine.read_writable("/Docs/desktop.bin", 0, 100)?,
                b"desktop encrypted staging"
            );
        }
        unregister_vault_key(&root);
        Ok(())
    }

    #[test]
    fn dependency_download_rejects_unlisted_targets() {
        assert_eq!(
            open_dependency_download("https://example.invalid".into()),
            Err("dependency_unknown".into())
        );
    }

    #[test]
    fn vc_runtime_detection_checks_system32_and_executable_directory(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let directory = tempfile::tempdir()?;
        let system32 = directory.path().join("system32");
        let executable = directory.path().join("app");
        std::fs::create_dir_all(&system32)?;
        std::fs::create_dir_all(&executable)?;
        assert_eq!(
            missing_vc_runtime_in(&system32, Some(&executable)),
            VC_RUNTIME_DLLS.map(String::from).to_vec()
        );
        std::fs::write(executable.join("msvcp140.dll"), b"runtime")?;
        assert_eq!(
            missing_vc_runtime_in(&system32, Some(&executable)),
            vec![
                "vcruntime140.dll".to_string(),
                "vcruntime140_1.dll".to_string()
            ]
        );
        std::fs::write(system32.join("vcruntime140.dll"), b"runtime")?;
        std::fs::write(system32.join("vcruntime140_1.dll"), b"runtime")?;
        assert!(missing_vc_runtime_in(&system32, Some(&executable)).is_empty());
        Ok(())
    }

    #[test]
    fn bundled_tdlib_prefers_executable_directory_then_resources(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let directory = tempfile::tempdir()?;
        let exe = directory.path().join("exe");
        let resources = directory.path().join("resources-root");
        std::fs::create_dir_all(exe.join("tdlib"))?;
        std::fs::create_dir_all(resources.join("tdlib"))?;
        assert!(find_bundled_tdlib(Some(&exe), Some(&resources)).is_none());

        let resource_dll = resources.join("tdlib").join("tdjson.dll");
        std::fs::write(&resource_dll, b"resource tdlib")?;
        assert_eq!(
            find_bundled_tdlib(Some(&exe), Some(&resources)).as_deref(),
            Some(resource_dll.as_path())
        );

        let exe_tdlib = exe.join("tdlib").join("tdjson.dll");
        std::fs::write(&exe_tdlib, b"installer tdlib")?;
        assert_eq!(
            find_bundled_tdlib(Some(&exe), Some(&resources)).as_deref(),
            Some(exe_tdlib.as_path())
        );

        let portable_dll = exe.join("tdjson.dll");
        std::fs::write(&portable_dll, b"portable tdlib")?;
        assert_eq!(
            find_bundled_tdlib(Some(&exe), Some(&resources)).as_deref(),
            Some(portable_dll.as_path())
        );
        Ok(())
    }

    #[test]
    fn network_config_rejects_invalid_input_and_keeps_previous_settings(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let directory = tempfile::tempdir()?;
        let root = directory.path();
        assert_eq!(network_summary(root)["mode"], "direct");
        assert!(!root.join("network.json").exists());

        let saved = write_network_config(root, "socks5", Some("127.0.0.1"), Some(10808))?;
        assert_eq!(saved["configured"], true);
        assert_eq!(saved["mode"], "socks5");
        assert_eq!(saved["server"], "127.0.0.1");
        assert_eq!(saved["port"], 10808);
        assert!(!root.join("metadata.db").exists());

        for (mode, server, port) in [
            ("invalid", None, None),
            ("socks5", None, Some(1080)),
            ("socks5", Some("user:secret@host"), Some(1080)),
            ("socks5", Some("host"), Some(0)),
            ("http", Some("host"), None),
            ("socks5", Some("::1x"), Some(1080)),
        ] {
            assert!(write_network_config(root, mode, server, port).is_err());
        }
        let preserved = network_summary(root);
        assert_eq!(preserved["mode"], "socks5");
        assert_eq!(preserved["port"], 10808);

        let direct = write_network_config(root, "direct", None, None)?;
        assert_eq!(direct["mode"], "direct");
        assert_eq!(direct["configured"], true);
        let raw: serde_json::Value =
            serde_json::from_slice(&std::fs::read(root.join("network.json"))?)?;
        assert_eq!(raw, serde_json::json!({"mode": "direct"}));
        Ok(())
    }

    #[test]
    fn summary_marks_malformed_network_file_without_echoing_contents(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let directory = tempfile::tempdir()?;
        let root = directory.path();
        std::fs::write(root.join("network.json"), br#"{"mode":"private-secret"}"#)?;
        let summary = network_summary(root);
        assert_eq!(summary["valid"], false);
        assert!(!summary.to_string().contains("private-secret"));
        Ok(())
    }

    #[test]
    fn endpoint_probe_reports_reachability_without_claiming_telegram_access(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let listener = std::net::TcpListener::bind("127.0.0.1:0")?;
        let port = listener.local_addr()?.port();
        let reachable = probe_endpoint("127.0.0.1", port, Duration::from_secs(1));
        assert_eq!(reachable["status"], "reachable");
        assert!(reachable.get("telegram").is_none());
        drop(listener);
        let unreachable = probe_endpoint("127.0.0.1", port, Duration::from_secs(1));
        assert_eq!(unreachable["status"], "unreachable");
        Ok(())
    }

    #[test]
    fn job_queue_tracks_progress_persists_and_marks_interrupted_jobs(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let directory = tempfile::tempdir()?;
        let root = directory.path();
        std::fs::create_dir_all(root.join("telegram"))?;
        let queue = JobQueue::default();
        let job = queue.enqueue(
            root,
            "upload",
            "file.bin",
            Some("/Docs/file.bin".into()),
            json!({"source": "file.bin"}),
            false,
        )?;
        assert_eq!(job.state, JobState::Queued);
        {
            let mut inner = queue.lock();
            inner.progress.insert(
                job.id.clone(),
                JobProgress {
                    files: HashMap::new(),
                    last_time: Instant::now(),
                    last_done: 0,
                    speed: 0.0,
                    total_override: Some(100),
                    cancel: Arc::new(AtomicBool::new(false)),
                    phase: "preparing".into(),
                },
            );
        }
        queue.observe(
            &job.id,
            &json!({"@type":"updateFile","file":{"id":7,"size":100,"remote":{"uploaded_size":40}}}),
        );
        let snapshot = queue.snapshot(root);
        assert_eq!(snapshot.len(), 1);
        assert_eq!(snapshot[0].bytes_done, 40);
        assert_eq!(snapshot[0].bytes_total, 100);
        assert_eq!(snapshot[0].phase, "uploading");
        // Simulate an unclean exit with the job still running.
        let mut stored: Vec<Value> =
            serde_json::from_slice(&std::fs::read(JobQueue::jobs_path(root))?)?;
        stored[0]["state"] = json!("running");
        std::fs::write(JobQueue::jobs_path(root), serde_json::to_vec(&stored)?)?;
        let reloaded = JobQueue::default();
        let snapshot = reloaded.snapshot(root);
        assert_eq!(snapshot[0].state, JobState::Failed);
        assert_eq!(snapshot[0].error_code.as_deref(), Some("interrupted"));
        let retried = reloaded.retry(&snapshot[0].id)?;
        assert_eq!(retried.state, JobState::Queued);
        assert_eq!(retried.attempts, 1);
        let cancelled = reloaded.cancel(&retried.id)?;
        assert_eq!(cancelled.state, JobState::Cancelled);
        Ok(())
    }

    #[test]
    fn download_file_names_and_unique_destinations_are_safe(
    ) -> Result<(), Box<dyn std::error::Error>> {
        assert_eq!(safe_file_name("report:final?.pdf"), "report_final_.pdf");
        assert_eq!(safe_file_name(".."), "download.bin");
        assert_eq!(safe_file_name("  "), "download.bin");
        let directory = tempfile::tempdir()?;
        let first = directory.path().join("clip.mp4");
        std::fs::write(&first, b"a")?;
        let second = unique_destination(&first);
        assert_eq!(
            second.file_name().and_then(|name| name.to_str()),
            Some("clip-2.mp4")
        );
        assert!(!second.exists());
        Ok(())
    }

    #[test]
    fn ui_settings_validate_locale_theme_and_mountpoint() -> Result<(), Box<dyn std::error::Error>>
    {
        let directory = tempfile::tempdir()?;
        let root = directory.path();
        let defaults = read_ui_settings(root);
        assert_eq!(defaults.locale, "auto");
        assert_eq!(defaults.mountpoint, "T:");
        assert!(defaults.close_to_tray);
        assert_eq!(validate_mountpoint("t:"), Ok("T:".to_string()));
        assert!(validate_mountpoint("TT").is_err());
        assert!(validate_mountpoint("1:").is_err());
        assert!(validate_mountpoint("T:\\").is_err());
        Ok(())
    }

    #[test]
    fn stream_protocol_decodes_query_and_clamps_byte_ranges() {
        let decoded = decode_uri_component(
            "stream%3Fpath%3D%2FDocs%2Fvideo%2520one.mp4%26dataDir%3DC%253A%255Crepo",
        );
        assert!(decoded.starts_with("stream?path="));
        let query = decoded
            .split_once('?')
            .map(|(_, query)| query)
            .unwrap_or("");
        assert_eq!(
            query_parameter(query, "path").as_deref(),
            Some("/Docs/video one.mp4")
        );
        assert_eq!(
            query_parameter(query, "dataDir").as_deref(),
            Some("C:\\repo")
        );
        assert_eq!(media_content_type("/Docs/v.mp4"), "video/mp4");
        assert_eq!(media_content_type("/Docs/p.PNG"), "image/png");
        const CHUNK: u64 = 1000;
        assert_eq!(parse_byte_range(None, 10_000, CHUNK), Ok((0, 999)));
        assert_eq!(
            parse_byte_range(Some("bytes=0-"), 10_000, CHUNK),
            Ok((0, 999))
        );
        assert_eq!(
            parse_byte_range(Some("bytes=500-1499"), 10_000, CHUNK),
            Ok((500, 1499))
        );
        assert_eq!(
            parse_byte_range(Some("bytes=9500-"), 10_000, CHUNK),
            Ok((9500, 9999))
        );
        assert_eq!(
            parse_byte_range(Some("bytes=-250"), 10_000, CHUNK),
            Ok((9750, 9999))
        );
        assert_eq!(
            parse_byte_range(Some("bytes=0-1,2-3"), 10_000, CHUNK),
            Err(())
        );
        assert_eq!(
            parse_byte_range(Some("bytes=10000-"), 10_000, CHUNK),
            Err(())
        );
        assert_eq!(parse_byte_range(Some("bytes=5-2"), 10_000, CHUNK), Err(()));
        assert_eq!(parse_byte_range(Some("items=0-"), 10_000, CHUNK), Err(()));
    }

    #[test]
    fn stream_retry_retries_transient_failures_only() {
        let mut attempts = 0;
        let result = retry_stream_request(|| {
            attempts += 1;
            if attempts < 3 {
                Err(("session busy".into(), true))
            } else {
                Ok(42)
            }
        });
        assert_eq!(result, Ok(42));
        assert_eq!(attempts, 3);

        let mut attempts = 0;
        let result: Result<(), String> = retry_stream_request(|| {
            attempts += 1;
            Err(("integrity".into(), false))
        });
        assert_eq!(result, Err("integrity".to_string()));
        assert_eq!(attempts, 1);

        let mut attempts = 0;
        let result: Result<(), String> = retry_stream_request(|| {
            attempts += 1;
            Err(("timeout".into(), true))
        });
        assert_eq!(result, Err("timeout".to_string()));
        assert_eq!(attempts, 3);

        remember_stream_size("unit-test-size-key".into(), 1234);
        assert_eq!(cached_stream_size("unit-test-size-key"), Some(1234));
        assert_eq!(cached_stream_size("unit-test-size-missing"), None);
    }

    #[test]
    fn stream_error_mapping_keeps_integrity_non_retryable_and_lock_errors_retryable() {
        assert!(stream_error_retryable(&locale_message(
            "error.transfer_response"
        )));
        assert!(stream_error_retryable(&locale_message(
            "error.session_busy"
        )));
        assert!(stream_error_retryable(&locale_message(
            "error.receipt_busy"
        )));
        assert!(!stream_error_retryable(&locale_message("error.integrity")));
        assert!(!stream_error_retryable(&locale_message(
            "error.transfer_input"
        )));
        assert!(!stream_error_retryable(&tele_drive_core::Error::Integrity(
            "corrupt part".into()
        )));
        assert!(stream_error_retryable(&std::io::Error::other(
            "transient io"
        )));
    }

    #[test]
    fn stream_cold_tail_fallback_retries_transient_error_and_returns_complete_range(
    ) -> Result<(), String> {
        let mut attempts = 0;
        let mut request =
            |offset: u64, length: u32| -> Result<telegram::RemoteRange, (String, bool)> {
                attempts += 1;
                assert_eq!((offset, length), (12, 4));
                if attempts == 1 {
                    Err((
                        "Telegram request failed with code 500 (error.transfer_response)".into(),
                        true,
                    ))
                } else {
                    Ok(telegram::RemoteRange {
                        bytes: vec![10, 11, 12, 13],
                        report: json!({"file_size": 16}),
                    })
                }
            };
        let response =
            stream_response_for_size("/Docs/video.mp4", Some("bytes=12-15"), 16, &mut request)?;
        assert_eq!(response.status(), tauri::http::StatusCode::PARTIAL_CONTENT);
        assert_eq!(
            response
                .headers()
                .get(tauri::http::header::CONTENT_RANGE)
                .and_then(|value| value.to_str().ok()),
            Some("bytes 12-15/16")
        );
        assert_eq!(
            response
                .headers()
                .get(tauri::http::header::CONTENT_LENGTH)
                .and_then(|value| value.to_str().ok()),
            Some("4")
        );
        assert_eq!(response.body(), &vec![10, 11, 12, 13]);
        assert_eq!(attempts, 2);
        Ok(())
    }

    #[test]
    fn stream_range_length_mismatch_retries_and_rejects_persistent_short_reads(
    ) -> Result<(), String> {
        let mut attempts = 0;
        let mut request =
            |_offset: u64, _length: u32| -> Result<telegram::RemoteRange, (String, bool)> {
                attempts += 1;
                let bytes = if attempts == 1 {
                    vec![1, 2]
                } else {
                    vec![1, 2, 3, 4]
                };
                Ok(telegram::RemoteRange {
                    bytes,
                    report: json!({"file_size": 16}),
                })
            };
        let response =
            stream_response_for_size("/Docs/video.mp4", Some("bytes=12-15"), 16, &mut request)?;
        assert_eq!(response.body(), &vec![1, 2, 3, 4]);
        assert_eq!(attempts, 2);

        let mut attempts = 0;
        let mut short =
            |_offset: u64, _length: u32| -> Result<telegram::RemoteRange, (String, bool)> {
                attempts += 1;
                Ok(telegram::RemoteRange {
                    bytes: vec![1, 2],
                    report: json!({"file_size": 16}),
                })
            };
        let error = match stream_response_for_size(
            "/Docs/video.mp4",
            Some("bytes=12-15"),
            16,
            &mut short,
        ) {
            Ok(_) => return Err("persistent short read must fail".into()),
            Err(error) => error,
        };
        assert!(error.contains("length mismatch"));
        assert_eq!(attempts, 3);
        Ok(())
    }

    #[test]
    fn stream_file_size_probe_retries_transient_error_and_non_retryable_errors_stop() {
        let mut attempts = 0;
        let mut probe =
            |offset: u64, length: u32| -> Result<telegram::RemoteRange, (String, bool)> {
                attempts += 1;
                assert_eq!((offset, length), (0, 1));
                if attempts == 1 {
                    Err(("session busy".into(), true))
                } else {
                    Ok(telegram::RemoteRange {
                        bytes: vec![0],
                        report: json!({"file_size": 30_257_970_u64}),
                    })
                }
            };
        assert_eq!(
            resolve_stream_file_size(None, &mut probe),
            Ok(30_257_970_u64)
        );
        assert_eq!(attempts, 2);

        let mut attempts = 0;
        let mut failed =
            |_offset: u64, _length: u32| -> Result<telegram::RemoteRange, (String, bool)> {
                attempts += 1;
                Err(("corrupt part".into(), false))
            };
        let response =
            stream_response_for_size("/Docs/video.mp4", Some("bytes=0-3"), 16, &mut failed);
        assert!(response.is_err());
        assert_eq!(attempts, 1);
    }

    #[test]
    fn open_engine_waits_for_brief_in_process_busy_lock() -> Result<(), Box<dyn std::error::Error>>
    {
        let directory = tempfile::tempdir()?;
        let root = directory.path().join("repository");
        let held = tele_drive_core::Engine::open(&root)?;
        let thread_root = root.clone();
        let handle = std::thread::spawn(move || {
            open_engine(&thread_root).map(|engine| {
                drop(engine);
            })
        });
        std::thread::sleep(Duration::from_millis(35));
        drop(held);
        handle.join().map_err(|_| "open_engine thread panicked")??;

        let held = tele_drive_core::Engine::open(&root)?;
        match open_engine(&root) {
            Err(message) => assert!(message.starts_with("repository_busy")),
            Ok(_) => return Err("expected repository_busy while engine is held".into()),
        }
        drop(held);
        Ok(())
    }

    #[test]
    fn task_status_filter_parses_known_values_and_rejects_unknown(
    ) -> Result<(), Box<dyn std::error::Error>> {
        assert_eq!(
            parse_task_status_filter(None)?,
            tele_drive_core::TaskStatusFilter::All
        );
        for (raw, expected) in [
            ("all", tele_drive_core::TaskStatusFilter::All),
            ("active", tele_drive_core::TaskStatusFilter::Active),
            ("paused", tele_drive_core::TaskStatusFilter::Paused),
            ("failed", tele_drive_core::TaskStatusFilter::Failed),
            ("completed", tele_drive_core::TaskStatusFilter::Completed),
            ("cancelled", tele_drive_core::TaskStatusFilter::Cancelled),
        ] {
            assert_eq!(parse_task_status_filter(Some(raw.to_string()))?, expected);
        }
        for invalid in ["", "running", "queued", "ALL", "unknown"] {
            match parse_task_status_filter(Some(invalid.to_string())) {
                Err(message) => assert!(message.contains("unknown task status filter")),
                Ok(_) => return Err(format!("filter {invalid:?} must be rejected").into()),
            }
        }
        Ok(())
    }

    #[test]
    fn local_task_step_batches_pause_cancel_and_retry() -> Result<(), Box<dyn std::error::Error>> {
        let directory = tempfile::tempdir()?;
        let root = directory.path().join("repository");
        let source = directory.path().join("source.bin");
        let bytes: Vec<u8> = (0..10_240_u32).map(|index| (index % 251) as u8).collect();
        std::fs::write(&source, &bytes)?;
        let (paused_id, cancelled_id, completed_id) = {
            let mut engine = tele_drive_core::Engine::open(&root)?;
            let paused = engine.enqueue(&source, "/Batch/paused.bin", 1024)?;
            let cancelled = engine.enqueue(&source, "/Batch/cancelled.bin", 1024)?;
            let completed = engine.enqueue(&source, "/Batch/completed.bin", 1024)?;
            (paused.id, cancelled.id, completed.id)
        };

        // A pause request before the first batch finishes the worker in
        // `paused` without retaining the repository lock.
        let pause_control = LocalRunControl {
            pause: AtomicBool::new(true),
            cancel: AtomicBool::new(false),
        };
        let (paused, finished) = run_local_task_step(&root, paused_id, &pause_control)?;
        assert!(finished);
        assert_eq!(paused.state, tele_drive_core::TaskState::Paused);
        assert_eq!(paused.completed_chunks, 0);
        drop(tele_drive_core::Engine::open(&root)?);

        // A cancel request is terminal and leaves no published file behind.
        let cancel_control = LocalRunControl {
            pause: AtomicBool::new(false),
            cancel: AtomicBool::new(true),
        };
        let (cancelled, finished) = run_local_task_step(&root, cancelled_id, &cancel_control)?;
        assert!(finished);
        assert_eq!(cancelled.state, tele_drive_core::TaskState::Cancelled);
        {
            let engine = tele_drive_core::Engine::open(&root)?;
            assert!(!engine
                .files()?
                .iter()
                .any(|file| file.path == "/Batch/cancelled.bin"));
        }

        // Retry the cancelled task, then drive it with fresh controls. A chunk
        // budget pause is only a batch boundary, so the worker keeps going.
        {
            let mut engine = tele_drive_core::Engine::open(&root)?;
            let retried = engine.retry_task(cancelled_id)?;
            assert_eq!(retried.state, tele_drive_core::TaskState::Queued);
        }
        let control = LocalRunControl {
            pause: AtomicBool::new(false),
            cancel: AtomicBool::new(false),
        };
        let mut batches = 0_usize;
        let mut saw_unfinished_pause = false;
        loop {
            let (task, finished) = run_local_task_step(&root, cancelled_id, &control)?;
            batches += 1;
            if finished {
                assert_eq!(task.state, tele_drive_core::TaskState::Completed);
                assert_eq!(task.completed_chunks, 10);
                break;
            }
            saw_unfinished_pause = true;
            assert_eq!(task.state, tele_drive_core::TaskState::Paused);
            assert!(task.completed_chunks < 10);
            assert!(batches < 20, "background batches did not converge");
        }
        assert!(saw_unfinished_pause);
        assert_eq!(batches, 3);
        {
            let engine = tele_drive_core::Engine::open(&root)?;
            let exported = directory.path().join("cancelled-export.bin");
            engine.export("/Batch/cancelled.bin", &exported)?;
            assert_eq!(std::fs::read(exported)?, bytes);
        }

        // A pause between batches stops the worker after the progress event.
        let batch_control = LocalRunControl {
            pause: AtomicBool::new(false),
            cancel: AtomicBool::new(false),
        };
        let (progress, finished) = run_local_task_step(&root, completed_id, &batch_control)?;
        assert!(!finished);
        assert_eq!(progress.state, tele_drive_core::TaskState::Paused);
        assert_eq!(progress.completed_chunks, 4);
        batch_control.pause.store(true, Ordering::Relaxed);
        let (paused, finished) = run_local_task_step(&root, completed_id, &batch_control)?;
        assert!(finished);
        assert_eq!(paused.state, tele_drive_core::TaskState::Paused);
        assert_eq!(paused.completed_chunks, 4);
        batch_control.pause.store(false, Ordering::Relaxed);
        let mut batches = 0_usize;
        loop {
            let (task, finished) = run_local_task_step(&root, completed_id, &batch_control)?;
            batches += 1;
            if finished {
                assert_eq!(task.state, tele_drive_core::TaskState::Completed);
                assert_eq!(task.completed_chunks, 10);
                break;
            }
            assert!(batches < 20, "background batches did not converge");
        }
        assert_eq!(batches, 2);
        {
            let engine = tele_drive_core::Engine::open(&root)?;
            let exported = directory.path().join("completed-export.bin");
            engine.export("/Batch/completed.bin", &exported)?;
            assert_eq!(std::fs::read(exported)?, bytes);
        }
        Ok(())
    }

    #[test]
    fn migration_target_validation_enforces_bundle_and_account_boundaries(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let directory = tempfile::tempdir()?;
        let root = directory.path().join("repo");
        std::fs::create_dir_all(root.join("telegram"))?;
        std::fs::write(
            root.join("telegram/space.json"),
            json!({"status":"ready","account_id":"222","chat_id":"-1009","operation_id":"a".repeat(64)})
                .to_string(),
        )?;
        let bundle = directory.path().join("bundle");
        std::fs::create_dir_all(&bundle)?;
        let manifest = |target: &str, encrypted: bool, path: &str| {
            json!({
                "format": "tele-drive-migration",
                "version": 1,
                "source_account_id": "111",
                "target_account_id": target,
                "encrypted": encrypted,
                "path": path,
            })
            .to_string()
        };
        let write_manifest = |text: &str| std::fs::write(bundle.join("migration.json"), text);
        let bundle_text = bundle.display().to_string();

        write_manifest(&manifest("111", false, "download_reupload"))?;
        assert!(validate_migration_target(&root, &bundle_text).is_err());
        write_manifest(&manifest("111", true, "download_reupload"))?;
        assert!(validate_migration_target(&root, &bundle_text).is_err());
        write_manifest(&manifest("222", false, "same_group_takeover"))?;
        assert!(validate_migration_target(&root, &bundle_text).is_err());

        // Both plaintext and vault-key encrypted download/re-upload bundles are
        // accepted when the target account matches the active space.
        write_manifest(&manifest("222", false, "download_reupload"))?;
        assert!(!tele_drive_cli::migration::manifest_encrypted(&bundle)?);
        assert_eq!(
            validate_migration_target(&root, &bundle_text)?,
            bundle.canonicalize()?
        );
        write_manifest(&manifest("222", true, "download_reupload"))?;
        assert!(tele_drive_cli::migration::manifest_encrypted(&bundle)?);
        assert_eq!(
            validate_migration_target(&root, &bundle_text)?,
            bundle.canonicalize()?
        );

        let inside = root.join("migration-bundle");
        std::fs::create_dir_all(&inside)?;
        std::fs::write(
            inside.join("migration.json"),
            manifest("222", false, "download_reupload"),
        )?;
        assert!(validate_migration_target(&root, &inside.display().to_string()).is_err());
        Ok(())
    }

    #[test]
    fn takeover_source_validation_enforces_ready_receipt_and_distinct_path(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let directory = tempfile::tempdir()?;
        let root = directory.path().join("repo");
        std::fs::create_dir_all(root.join("telegram"))?;
        let operation = "a".repeat(64);
        let title = format!("Tele-Drive {}", &operation[..24]);
        let receipt = |title: &str, status: &str| {
            json!({
                "version": 1,
                "kind": "tele-drive-space",
                "operation_id": operation,
                "title": title,
                "account_id": "111",
                "chat_id": "-1009",
                "status": status,
                "directories": {}
            })
            .to_string()
        };
        let source = directory.path().join("old-space.json");
        std::fs::write(&source, receipt(&title, "ready"))?;
        assert_eq!(
            validate_takeover_source(&root, &source.display().to_string())?,
            source.canonicalize()?
        );
        assert!(validate_takeover_source(&root, "   ").is_err());
        assert!(validate_takeover_source(
            &root,
            &directory.path().join("missing.json").display().to_string()
        )
        .is_err());
        std::fs::write(&source, receipt("Other title", "ready"))?;
        assert!(validate_takeover_source(&root, &source.display().to_string()).is_err());
        std::fs::write(&source, receipt(&title, "prepared"))?;
        assert!(validate_takeover_source(&root, &source.display().to_string()).is_err());
        std::fs::write(&source, receipt(&title, "ready"))?;
        let current = root.join("telegram/space.json");
        std::fs::copy(&source, &current)?;
        assert!(validate_takeover_source(&root, &current.display().to_string()).is_err());
        Ok(())
    }

    #[test]
    fn ui_settings_file_view_defaults_to_list_and_round_trips_grid(
    ) -> Result<(), Box<dyn std::error::Error>> {
        assert_eq!(UiSettings::default().file_view, "list");
        let legacy: UiSettings = serde_json::from_value(json!({"locale": "en"}))?;
        assert_eq!(legacy.file_view, "list");
        let grid: UiSettings = serde_json::from_value(json!({"file_view": "grid"}))?;
        assert_eq!(grid.file_view, "grid");
        let encoded = serde_json::to_value(UiSettings {
            file_view: "grid".into(),
            ..UiSettings::default()
        })?;
        assert_eq!(encoded["file_view"], "grid");
        Ok(())
    }
}
