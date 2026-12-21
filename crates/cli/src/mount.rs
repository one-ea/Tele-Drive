use std::{
    collections::BTreeMap,
    error::Error,
    ffi::c_void,
    io,
    sync::{
        Mutex, RwLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};

use crate::i18n::{Locale, message};
use tele_drive_core::{Engine, Error as CoreError, MAX_CHUNK_SIZE};
use winfsp::{
    FspError, U16CStr,
    filesystem::{
        DirInfo, DirMarker, FileInfo, FileSecurity, FileSystemContext, OpenFileInfo, VolumeInfo,
        WideNameInfo,
    },
    host::{FileSystemHost, VolumeParams},
};

// NTSTATUS values from the Windows file system contract.
const NOT_FOUND: i32 = 0xc0000034_u32 as i32;
const NOT_DIRECTORY: i32 = 0xc0000103_u32 as i32;
const IS_DIRECTORY: i32 = 0xc00000ba_u32 as i32;
const IO_ERROR: i32 = 0xc0000185_u32 as i32;
const OBJECT_NAME_COLLISION: i32 = 0xc0000035_u32 as i32;
const INVALID_PARAMETER: i32 = 0xc000000d_u32 as i32;
const ACCESS_DENIED: i32 = 0xc0000022_u32 as i32;

const FILE_DIRECTORY_FILE: u32 = 0x0000_0001;
const FILE_NON_DIRECTORY_FILE: u32 = 0x0000_0040;
const FILE_DELETE_ON_CLOSE: u32 = 0x0000_1000;
const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x10;

fn map_error(error: CoreError) -> FspError {
    match error {
        CoreError::NotFound(_) => FspError::NTSTATUS(NOT_FOUND),
        CoreError::Conflict(_) => FspError::NTSTATUS(OBJECT_NAME_COLLISION),
        CoreError::Invalid(_) => FspError::NTSTATUS(INVALID_PARAMETER),
        _ => FspError::NTSTATUS(IO_ERROR),
    }
}

fn virtual_path(name: &U16CStr) -> String {
    let raw = name.to_string_lossy();
    let trimmed = raw.trim_end_matches(['\\', '/']);
    if trimmed.is_empty() {
        return "/".into();
    }
    let normalized = trimmed.replace('\\', "/");
    if normalized.starts_with('/') {
        normalized
    } else {
        format!("/{normalized}")
    }
}

fn key_of(name: &U16CStr) -> String {
    virtual_path(name).to_lowercase()
}

fn parent_key(key: &str) -> Option<String> {
    if key == "/" {
        return None;
    }
    match key.rsplit_once('/') {
        Some(("", _)) => Some("/".into()),
        Some((parent, _)) => Some(parent.to_string()),
        None => Some("/".into()),
    }
}

fn now_filetime() -> u64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| {
            (duration.as_secs().saturating_add(11_644_473_600)) * 10_000_000
                + u64::from(duration.subsec_nanos()) / 100
        })
        .unwrap_or(0)
}

#[derive(Clone)]
struct Node {
    path: String,
    size: u64,
    directory: bool,
    index: u64,
    creation_time: u64,
    last_access_time: u64,
    last_write_time: u64,
    change_time: u64,
}

impl Node {
    fn info(&self) -> FileInfo {
        FileInfo {
            file_attributes: if self.directory {
                FILE_ATTRIBUTE_DIRECTORY
            } else {
                0x20
            },
            file_size: self.size,
            allocation_size: self.size.div_ceil(4096) * 4096,
            index_number: self.index,
            creation_time: self.creation_time,
            last_access_time: self.last_access_time,
            last_write_time: self.last_write_time,
            change_time: self.change_time,
            ..Default::default()
        }
    }
}

struct Handle {
    path: Mutex<String>,
    is_dir: bool,
    delete_on_close: AtomicBool,
    deleted: AtomicBool,
}

impl Handle {
    fn path(&self) -> String {
        self.path
            .lock()
            .map(|path| path.clone())
            .unwrap_or_else(|error| error.into_inner().clone())
    }

    fn key(&self) -> String {
        self.path().to_lowercase()
    }
}

struct DriveFs {
    engine: Mutex<Engine>,
    nodes: RwLock<BTreeMap<String, Node>>,
    total_size: AtomicU64,
}

impl DriveFs {
    fn new(engine: Engine) -> Result<Self, Box<dyn Error>> {
        let nodes = Self::build_nodes(&engine)?;
        let total_size = Self::sum_sizes(&nodes);
        Ok(Self {
            engine: Mutex::new(engine),
            nodes: RwLock::new(nodes),
            total_size: AtomicU64::new(total_size),
        })
    }

    fn build_nodes(engine: &Engine) -> Result<BTreeMap<String, Node>, Box<dyn Error>> {
        let timestamps: BTreeMap<String, tele_drive_core::FileTimestamps> = engine
            .file_timestamps()?
            .into_iter()
            .map(|entry| (entry.path.to_lowercase(), entry))
            .collect();
        let default_time = now_filetime();
        let make_node = |path: &str, size: u64, directory: bool, index: u64| -> Node {
            let times = timestamps.get(&path.to_lowercase());
            Node {
                path: path.to_string(),
                size,
                directory,
                index,
                creation_time: times.map_or(default_time, |value| value.creation_time),
                last_access_time: times.map_or(default_time, |value| value.last_access_time),
                last_write_time: times.map_or(default_time, |value| value.last_write_time),
                change_time: times.map_or(default_time, |value| value.change_time),
            }
        };
        let mut nodes = BTreeMap::new();
        let mut next_index = 1_u64;
        nodes.insert("/".into(), make_node("/", 0, true, next_index));
        next_index += 1;
        let ensure_parents =
            |nodes: &mut BTreeMap<String, Node>, next_index: &mut u64, path: &str| {
                let parts: Vec<_> = path.trim_start_matches('/').split('/').collect();
                let mut current = String::new();
                for part in parts.iter().take(parts.len().saturating_sub(1)) {
                    current.push('/');
                    current.push_str(part);
                    let key = current.to_lowercase();
                    if let std::collections::btree_map::Entry::Vacant(vacant) = nodes.entry(key) {
                        vacant.insert(make_node(&current, 0, true, *next_index));
                        *next_index += 1;
                    }
                }
            };
        for entry in engine.directories()? {
            let key = entry.path.to_lowercase();
            if key == "/" {
                continue;
            }
            ensure_parents(&mut nodes, &mut next_index, &entry.path);
            nodes.insert(key, make_node(&entry.path, 0, true, next_index));
            next_index += 1;
        }
        for entry in engine.files()? {
            let key = entry.path.to_lowercase();
            ensure_parents(&mut nodes, &mut next_index, &entry.path);
            nodes.insert(key, make_node(&entry.path, entry.size, false, next_index));
            next_index += 1;
        }
        for entry in engine.workspace()? {
            let key = entry.path.to_lowercase();
            ensure_parents(&mut nodes, &mut next_index, &entry.path);
            match nodes.entry(key) {
                std::collections::btree_map::Entry::Occupied(mut occupied) => {
                    let index = occupied.get().index;
                    occupied.insert(make_node(&entry.path, entry.size, false, index));
                }
                std::collections::btree_map::Entry::Vacant(vacant) => {
                    let index = next_index;
                    next_index += 1;
                    vacant.insert(make_node(&entry.path, entry.size, false, index));
                }
            }
        }
        Ok(nodes)
    }

    fn sum_sizes(nodes: &BTreeMap<String, Node>) -> u64 {
        nodes
            .values()
            .filter(|node| !node.directory)
            .map(|node| node.size)
            .sum()
    }

    fn refresh_locked(&self, engine: &Engine) {
        if let Ok(nodes) = Self::build_nodes(engine) {
            let total = Self::sum_sizes(&nodes);
            if let Ok(mut guard) = self.nodes.write() {
                *guard = nodes;
            }
            self.total_size.store(total, Ordering::Relaxed);
        }
    }

    fn node(&self, key: &str) -> winfsp::Result<Node> {
        self.nodes
            .read()
            .map_err(|_| FspError::NTSTATUS(IO_ERROR))?
            .get(key)
            .cloned()
            .ok_or(FspError::NTSTATUS(NOT_FOUND))
    }

    fn current_size(&self, key: &str) -> u64 {
        self.nodes
            .read()
            .ok()
            .and_then(|nodes| nodes.get(key).map(|node| node.size))
            .unwrap_or(0)
    }

    fn touch_write(&self, engine: &mut Engine, path: &str) -> winfsp::Result<()> {
        let key = path.to_lowercase();
        let existing = self
            .nodes
            .read()
            .ok()
            .and_then(|nodes| nodes.get(&key).cloned());
        let now = now_filetime();
        let creation = existing.as_ref().map_or(now, |node| node.creation_time);
        let access = existing.as_ref().map_or(now, |node| node.last_access_time);
        engine
            .set_file_timestamps(path, creation, access, now, now)
            .map_err(map_error)?;
        Ok(())
    }
}

impl FileSystemContext for DriveFs {
    type FileContext = Handle;

    fn get_security_by_name(
        &self,
        name: &U16CStr,
        _: Option<&mut [c_void]>,
        _: impl FnOnce(&U16CStr) -> Option<FileSecurity>,
    ) -> winfsp::Result<FileSecurity> {
        let node = self.node(&key_of(name))?;
        Ok(FileSecurity {
            reparse: false,
            sz_security_descriptor: 0,
            attributes: node.info().file_attributes,
        })
    }

    fn open(
        &self,
        name: &U16CStr,
        create_options: u32,
        _: u32,
        info: &mut OpenFileInfo,
    ) -> winfsp::Result<Handle> {
        let node = self.node(&key_of(name))?;
        if create_options & FILE_DIRECTORY_FILE != 0 && !node.directory {
            return Err(FspError::NTSTATUS(NOT_DIRECTORY));
        }
        if create_options & FILE_NON_DIRECTORY_FILE != 0 && node.directory {
            return Err(FspError::NTSTATUS(IS_DIRECTORY));
        }
        *info.as_mut() = node.info();
        Ok(Handle {
            path: Mutex::new(node.path.clone()),
            is_dir: node.directory,
            delete_on_close: AtomicBool::new(false),
            deleted: AtomicBool::new(false),
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn create(
        &self,
        name: &U16CStr,
        create_options: u32,
        _: u32,
        file_attributes: u32,
        _: Option<&[c_void]>,
        _: u64,
        _: Option<&[u8]>,
        _: bool,
        info: &mut OpenFileInfo,
    ) -> winfsp::Result<Handle> {
        let path = virtual_path(name);
        let key = path.to_lowercase();
        let directory = create_options & FILE_DIRECTORY_FILE != 0
            || file_attributes & FILE_ATTRIBUTE_DIRECTORY != 0;
        let mut engine = self
            .engine
            .lock()
            .map_err(|_| FspError::NTSTATUS(IO_ERROR))?;
        if directory {
            engine
                .create_directory(&path)
                .map_err(|error| match error {
                    CoreError::Conflict(_) => FspError::NTSTATUS(OBJECT_NAME_COLLISION),
                    other => map_error(other),
                })?;
        } else {
            engine
                .create_staged_file(&path)
                .map_err(|error| match error {
                    CoreError::Conflict(_) => FspError::NTSTATUS(OBJECT_NAME_COLLISION),
                    other => map_error(other),
                })?;
        }
        let now = now_filetime();
        engine
            .set_file_timestamps(&path, now, now, now, now)
            .map_err(map_error)?;
        self.refresh_locked(&engine);
        let node = self.node(&key)?;
        *info.as_mut() = node.info();
        Ok(Handle {
            path: Mutex::new(node.path.clone()),
            is_dir: directory,
            delete_on_close: AtomicBool::new(create_options & FILE_DELETE_ON_CLOSE != 0),
            deleted: AtomicBool::new(false),
        })
    }

    fn close(&self, _: Handle) {}

    fn cleanup(&self, context: &Handle, _: Option<&U16CStr>, _: u32) {
        if !context.delete_on_close.load(Ordering::Relaxed)
            || context.deleted.swap(true, Ordering::Relaxed)
        {
            return;
        }
        let path = context.path();
        if let Ok(mut engine) = self.engine.lock() {
            if engine.delete_writable(&path).is_ok() {
                let _ = engine.remove_file_timestamps_tree(&path);
            }
            self.refresh_locked(&engine);
        }
    }

    fn flush(&self, context: Option<&Handle>, _: &mut FileInfo) -> winfsp::Result<()> {
        let Some(context) = context else {
            return Ok(());
        };
        if context.is_dir {
            return Ok(());
        }
        let path = context.path();
        let mut engine = self
            .engine
            .lock()
            .map_err(|_| FspError::NTSTATUS(IO_ERROR))?;
        if engine.staged_file(&path).map_err(map_error)?.is_some() {
            engine.flush_staged(&path).map_err(map_error)?;
            self.refresh_locked(&engine);
        }
        Ok(())
    }

    fn get_file_info(&self, context: &Handle, info: &mut FileInfo) -> winfsp::Result<()> {
        *info = self.node(&context.key())?.info();
        Ok(())
    }

    fn get_volume_info(&self, info: &mut VolumeInfo) -> winfsp::Result<()> {
        let used = self.total_size.load(Ordering::Relaxed);
        let free = 1_u64 << 30;
        info.total_size = used.saturating_add(free).max(4096);
        info.free_size = free;
        info.set_volume_label("Tele-Drive");
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn set_basic_info(
        &self,
        context: &Handle,
        _: u32,
        creation_time: u64,
        last_access_time: u64,
        last_write_time: u64,
        change_time: u64,
        info: &mut FileInfo,
    ) -> winfsp::Result<()> {
        let key = context.key();
        let node = self.node(&key)?;
        let creation_time = if creation_time == 0 {
            node.creation_time
        } else {
            creation_time
        };
        let last_access_time = if last_access_time == 0 {
            node.last_access_time
        } else {
            last_access_time
        };
        let last_write_time = if last_write_time == 0 {
            node.last_write_time
        } else {
            last_write_time
        };
        let change_time = if change_time == 0 {
            node.change_time
        } else {
            change_time
        };
        let mut engine = self
            .engine
            .lock()
            .map_err(|_| FspError::NTSTATUS(IO_ERROR))?;
        engine
            .set_file_timestamps(
                &node.path,
                creation_time,
                last_access_time,
                last_write_time,
                change_time,
            )
            .map_err(map_error)?;
        self.refresh_locked(&engine);
        *info = self.node(&key)?.info();
        Ok(())
    }

    fn set_delete(&self, context: &Handle, _: &U16CStr, delete_file: bool) -> winfsp::Result<()> {
        context
            .delete_on_close
            .store(delete_file, Ordering::Relaxed);
        Ok(())
    }

    fn set_file_size(
        &self,
        context: &Handle,
        new_size: u64,
        set_allocation_size: bool,
        info: &mut FileInfo,
    ) -> winfsp::Result<()> {
        if context.is_dir {
            return Err(FspError::NTSTATUS(INVALID_PARAMETER));
        }
        // Windows may truncate an existing file on CREATE_ALWAYS by setting
        // the allocation size to zero; a smaller allocation shrinks the file,
        // while a larger preallocation leaves the content length unchanged.
        let should_truncate = !set_allocation_size || new_size < self.current_size(&context.key());
        if should_truncate {
            let path = context.path();
            let mut engine = self
                .engine
                .lock()
                .map_err(|_| FspError::NTSTATUS(IO_ERROR))?;
            engine.truncate_staged(&path, new_size).map_err(map_error)?;
            self.touch_write(&mut engine, &path)?;
            self.refresh_locked(&engine);
        }
        *info = self.node(&context.key())?.info();
        Ok(())
    }

    fn overwrite(
        &self,
        context: &Handle,
        _: u32,
        _: bool,
        _: u64,
        _: Option<&[u8]>,
        info: &mut FileInfo,
    ) -> winfsp::Result<()> {
        if context.is_dir {
            return Err(FspError::NTSTATUS(INVALID_PARAMETER));
        }
        let path = context.path();
        let mut engine = self
            .engine
            .lock()
            .map_err(|_| FspError::NTSTATUS(IO_ERROR))?;
        engine.overwrite_staged(&path).map_err(map_error)?;
        self.touch_write(&mut engine, &path)?;
        self.refresh_locked(&engine);
        *info = self.node(&context.key())?.info();
        Ok(())
    }

    fn rename(
        &self,
        context: &Handle,
        _: &U16CStr,
        new_file_name: &U16CStr,
        replace_if_exists: bool,
    ) -> winfsp::Result<()> {
        let source = context.path();
        let destination = virtual_path(new_file_name);
        let mut engine = self
            .engine
            .lock()
            .map_err(|_| FspError::NTSTATUS(IO_ERROR))?;
        if context.is_dir {
            engine
                .rename_directory(&source, &destination)
                .map_err(|error| match error {
                    CoreError::Conflict(_) => FspError::NTSTATUS(OBJECT_NAME_COLLISION),
                    other => map_error(other),
                })?;
        } else {
            engine
                .rename_writable(&source, &destination, replace_if_exists)
                .map_err(|error| match error {
                    CoreError::Conflict(_) if !replace_if_exists => {
                        FspError::NTSTATUS(OBJECT_NAME_COLLISION)
                    }
                    CoreError::Conflict(_) => FspError::NTSTATUS(ACCESS_DENIED),
                    other => map_error(other),
                })?;
        }
        engine
            .move_file_timestamps_tree(&source, &destination)
            .map_err(map_error)?;
        if let Ok(mut path) = context.path.lock() {
            *path = destination;
        }
        self.refresh_locked(&engine);
        Ok(())
    }

    fn read(&self, context: &Handle, buffer: &mut [u8], offset: u64) -> winfsp::Result<u32> {
        if context.is_dir {
            return Err(FspError::NTSTATUS(IS_DIRECTORY));
        }
        let length = buffer.len().min(MAX_CHUNK_SIZE as usize) as u32;
        let path = context.path();
        let engine = self
            .engine
            .lock()
            .map_err(|_| FspError::NTSTATUS(IO_ERROR))?;
        let bytes = engine
            .read_writable(&path, offset, length)
            .map_err(|_| FspError::NTSTATUS(IO_ERROR))?;
        buffer[..bytes.len()].copy_from_slice(&bytes);
        Ok(bytes.len() as u32)
    }

    fn write(
        &self,
        context: &Handle,
        buffer: &[u8],
        offset: u64,
        write_to_eof: bool,
        _: bool,
        info: &mut FileInfo,
    ) -> winfsp::Result<u32> {
        if context.is_dir {
            return Err(FspError::NTSTATUS(INVALID_PARAMETER));
        }
        let path = context.path();
        let key = context.key();
        let write_offset = if write_to_eof {
            self.current_size(&key)
        } else {
            offset
        };
        let mut engine = self
            .engine
            .lock()
            .map_err(|_| FspError::NTSTATUS(IO_ERROR))?;
        engine
            .write_staged(&path, write_offset, buffer)
            .map_err(map_error)?;
        self.touch_write(&mut engine, &path)?;
        self.refresh_locked(&engine);
        *info = self.node(&key)?.info();
        Ok(buffer.len() as u32)
    }

    fn read_directory(
        &self,
        context: &Handle,
        _: Option<&U16CStr>,
        marker: DirMarker<'_>,
        buffer: &mut [u8],
    ) -> winfsp::Result<u32> {
        let key = context.key();
        let nodes = self
            .nodes
            .read()
            .map_err(|_| FspError::NTSTATUS(IO_ERROR))?;
        let node = nodes.get(&key).ok_or(FspError::NTSTATUS(NOT_FOUND))?;
        if !node.directory {
            return Err(FspError::NTSTATUS(NOT_DIRECTORY));
        }
        let mut entries = Vec::new();
        if key != "/" {
            entries.push((".".to_owned(), node.info()));
            let parent = parent_key(&key).unwrap_or_else(|| "/".into());
            entries.push((
                "..".to_owned(),
                nodes
                    .get(&parent)
                    .ok_or(FspError::NTSTATUS(IO_ERROR))?
                    .info(),
            ));
        }
        for (child_key, child) in nodes.iter() {
            if child_key == "/" {
                continue;
            }
            if parent_key(child_key).as_deref() == Some(key.as_str()) {
                let name = child.path.rsplit('/').next().unwrap_or_default();
                entries.push((name.to_owned(), child.info()));
            }
        }
        entries.sort_by_cached_key(|(name, _)| name.to_lowercase());
        let marker = marker
            .inner_as_cstr()
            .map(|name| name.to_string_lossy().to_lowercase());
        let mut cursor = 0;
        let mut info = DirInfo::<255>::new();
        for (name, file_info) in entries {
            if marker
                .as_ref()
                .is_some_and(|marker| name.to_lowercase() <= *marker)
            {
                continue;
            }
            info.reset();
            *info.file_info_mut() = file_info;
            info.set_name_raw(name.encode_utf16().collect::<Vec<_>>().as_slice())?;
            if !info.append_to_buffer(buffer, &mut cursor) {
                return Ok(cursor);
            }
        }
        DirInfo::<255>::finalize_buffer(buffer, &mut cursor);
        Ok(cursor)
    }
}

pub fn serve(engine: Engine, mountpoint: &str, locale: Locale) -> Result<(), Box<dyn Error>> {
    serve_inner(
        engine,
        mountpoint,
        || {
            println!(
                "{}",
                serde_json::json!({"mounted": mountpoint, "backend": "local-development", "read_only": false, "writable_staging": true, "stop": locale.text("mount.stop")})
            );
        },
        || {
            let mut line = String::new();
            let result = io::stdin().read_line(&mut line);
            result?;
            Ok(())
        },
    )
}

/// Mount the drive until `stop` returns true. `ready` is invoked after the
/// drive is mounted and before waiting for the stop signal.
pub fn serve_until(
    engine: Engine,
    mountpoint: &str,
    ready: impl FnOnce(),
    stop: impl Fn() -> bool,
) -> Result<(), Box<dyn Error>> {
    serve_inner(engine, mountpoint, ready, || {
        while !stop() {
            std::thread::sleep(std::time::Duration::from_millis(120));
        }
        Ok(())
    })
}

fn serve_inner(
    engine: Engine,
    mountpoint: &str,
    ready: impl FnOnce(),
    wait: impl FnOnce() -> Result<(), Box<dyn Error>>,
) -> Result<(), Box<dyn Error>> {
    if mountpoint.len() != 2
        || !mountpoint.as_bytes()[0].is_ascii_alphabetic()
        || !mountpoint.ends_with(':')
    {
        return Err(message("error.mountpoint").into());
    }
    let root =
        std::env::var_os("ProgramFiles(x86)").ok_or_else(|| message("error.program_files"))?;
    let library = std::path::PathBuf::from(root).join("WinFsp/bin/winfsp-x64.dll");
    if !library.is_file() {
        return Err(message("error.winfsp_missing").into());
    }
    // SAFETY: Load the installed WinFsp runtime from an absolute system path.
    // Keep the library alive until after the host and all callbacks stop.
    let _runtime = unsafe { libloading::Library::new(library)? };
    let _initialization = winfsp::winfsp_init().map_err(|_| message("error.winfsp"))?;
    let mut params = VolumeParams::new();
    params
        .filesystem_name("TeleDrive")
        .sector_size(512)
        .sectors_per_allocation_unit(8)
        .max_component_length(255)
        .case_sensitive_search(false)
        .case_preserved_names(true)
        .unicode_on_disk(true)
        .read_only_volume(false)
        .file_info_timeout(1000);
    let mut host = FileSystemHost::<DriveFs>::new(params, DriveFs::new(engine)?)?;
    host.mount(mountpoint)?;
    host.start()?;
    ready();
    let result = wait();
    host.stop();
    host.unmount();
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn set_basic_info_persists_timestamps_across_remount() -> Result<(), Box<dyn Error>> {
        let directory = tempfile::tempdir()?;
        let root = directory.path().join("repository");
        let mut engine = Engine::open(&root)?;
        engine.create_directory("/Docs")?;
        engine.create_staged_file("/Docs/file.txt")?;
        engine.write_staged("/Docs/file.txt", 0, b"timestamp content")?;
        engine.flush_staged("/Docs/file.txt")?;
        let fs = DriveFs::new(engine)?;
        let handle = Handle {
            path: Mutex::new("/Docs/file.txt".into()),
            is_dir: false,
            delete_on_close: AtomicBool::new(false),
            deleted: AtomicBool::new(false),
        };
        let mut info = FileInfo::default();
        fs.set_basic_info(&handle, 0, 111, 222, 333, 444, &mut info)?;
        assert_eq!(info.creation_time, 111);
        assert_eq!(info.last_access_time, 222);
        assert_eq!(info.last_write_time, 333);
        assert_eq!(info.change_time, 444);
        drop(fs);
        let engine = Engine::open(&root)?;
        let stored = engine
            .file_timestamps()?
            .into_iter()
            .find(|entry| entry.path == "/Docs/file.txt")
            .ok_or("missing persisted timestamps")?;
        assert_eq!(stored.creation_time, 111);
        assert_eq!(stored.last_write_time, 333);
        let fs = DriveFs::new(engine)?;
        let info = fs.node("/docs/file.txt")?.info();
        assert_eq!(info.creation_time, 111);
        assert_eq!(info.change_time, 444);
        Ok(())
    }
}
