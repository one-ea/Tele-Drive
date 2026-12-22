import './styles.css'
import {
  detectSystemLocale,
  errorMessage,
  formatBytes,
  formatDuration,
  formatSpeed,
  getLocale,
  setLocale,
  t,
  type LocaleTag,
} from './i18n'

type Invoke = <T>(command: string, args?: Record<string, unknown>) => Promise<T>
type OpenDialog = (options?: { multiple?: boolean; directory?: boolean; defaultPath?: string }) => Promise<string | string[] | null>
type SaveDialog = (options?: { defaultPath?: string }) => Promise<string | null>
type Listen = <T>(event: string, handler: (event: { payload: T }) => void) => Promise<() => void>

let invoke: Invoke | undefined
let openFiles: OpenDialog | undefined
let saveFile: SaveDialog | undefined
let appDataDir: (() => Promise<string>) | undefined
let listenEvent: Listen | undefined
let convertFileSrc: ((path: string, protocol?: string) => string) | undefined
try {
  const core = await import('@tauri-apps/api/core')
  if (core.isTauri()) {
    invoke = core.invoke
    convertFileSrc = core.convertFileSrc
    const dialog = await import('@tauri-apps/plugin-dialog')
    openFiles = dialog.open as OpenDialog
    saveFile = dialog.save as SaveDialog
    ;({ appDataDir } = await import('@tauri-apps/api/path'))
    const event = await import('@tauri-apps/api/event')
    listenEvent = event.listen as Listen
  }
} catch {
  // Browser preview stays read-only: every IPC call is skipped below.
}

type IconName =
  | 'brand'
  | 'files'
  | 'clock'
  | 'transfer'
  | 'users'
  | 'settings'
  | 'search'
  | 'chevron'
  | 'upload'
  | 'download'
  | 'folder'
  | 'file'
  | 'video'
  | 'grid'
  | 'list'
  | 'more'
  | 'pause'
  | 'close'
  | 'check'

type FileRow = {
  name: string
  path: string
  kind: 'folder' | 'file' | 'video'
  modified: string
  size: string
  status: 'synced' | 'empty' | 'remote' | 'pending' | 'failed'
  remote?: boolean
  stagingState?: string
}

type StagedEntry = { id: number; path: string; size: number; sha256?: string | null; state: string; last_error?: string | null; uploaded_sha256?: string | null; updated_at: number }
type TrashEntry = { id: number; original_path: string; name: string; kind: 'file' | 'directory'; size: number; sha256?: string | null; deleted_at: number }
type ImportedFile = {
  id: number
  source_kind: 'saved' | 'group' | 'channel'
  source_title: string
  chat_id: number
  message_id: number
  file_id: number
  original_name: string
  mapped_path: string
  size: number
  source_date?: number | null
  status: 'available' | 'missing' | 'inaccessible'
  last_error?: string | null
  imported_at: number
  checked_at: number
  content_sha256?: string | null
  downloaded_at?: number | null
}

type SyncProfile = {
  id: number
  name: string
  local_root: string
  destination_root: string
  mode: 'backup' | 'mirror' | 'two_way'
  allow_delete: boolean
  allow_mass_delete: boolean
  interval_seconds?: number | null
  schedule_time?: string | null
  schedule_cron?: string | null
  include_patterns?: string[]
  exclude_patterns?: string[]
  enabled: boolean
  created_at: number
  updated_at: number
  last_run_at?: number | null
  last_status?: string | null
}

type SyncSnapshotWatch = {
  id: number
  name: string
  chat_id: number
  local_root?: string | null
  interval_seconds: number
  max_pages: number
  enabled: boolean
  created_at: number
  updated_at: number
  last_pull_at?: number | null
  last_status?: string | null
  last_error?: string | null
  last_message_id?: string | null
  last_snapshot_sha256?: string | null
}

type BackupAuditSchedule = {
  id: number
  name: string
  chat_id: number
  user_id: number
  interval_seconds: number
  enabled: boolean
  created_at: number
  updated_at: number
  last_run_at?: number | null
  last_status?: string | null
  last_error?: string | null
  last_coverage_basis_points?: number | null
  last_alert_count?: number | null
}

type BackupAuditAlert = {
  code: string
  severity: string
  message: string
}

type BackupAuditRun = {
  id: number
  schedule_id?: number | null
  checked_at: number
  status: string
  local_files: number
  local_bytes: number
  directories: number
  remote_references: number
  remote_covered: number
  remote_only: number
  coverage_basis_points: number
  second_admin_checked: boolean
  can_manage_space?: boolean | null
  alerts: BackupAuditAlert[]
}

type SyncRun = {
  id: number
  profile_id: number
  mode: 'backup' | 'mirror' | 'two_way'
  status: string
  planned_at: number
  started_at?: number | null
  finished_at?: number | null
  local_files: number
  remote_files: number
  uploads: number
  downloads: number
  deletes_remote: number
  deletes_local: number
  conflicts: number
  error?: string | null
}

type SyncDiffEntry = {
  id: number
  run_id: number
  action: 'upload' | 'download' | 'delete_remote' | 'delete_local' | 'conflict' | 'skip'
  relative_path: string
  local_path?: string | null
  remote_path?: string | null
  reason: string
  size?: number | null
  status: string
  error?: string | null
}

type LocalTask = { id: number; path: string; size: number; state: string; completed_chunks: number; last_error?: string | null }

type RemoteSpace = { space_id: string; account_id: number; chat_id: number; directory_count: number }
type DirectoryBinding = { space_id: string; directory_id: string; name: string; logical_path: string; chat_id: number; topic_id: number; account_id: number }
type RemoteVersion = { path: string; version: number; chat_id: number; message_id: number; sha256: string; content_sha256: string; multipart: boolean }

type UiSettings = {
  locale: 'auto' | 'zh-CN' | 'en'
  theme: 'system' | 'light' | 'dark'
  close_to_tray: boolean
  mountpoint: string
  tdlib_path: string
  update_manifest: string
  update_public_key: string
  auto_start: boolean
  auto_mount: boolean
}

type RemoteJob = {
  id: string
  kind: 'upload' | 'download' | 'restore' | string
  title: string
  path?: string | null
  state: 'queued' | 'running' | 'completed' | 'failed' | 'cancelled'
  phase: string
  bytes_done: number
  bytes_total: number
  speed_bps: number
  eta_seconds?: number | null
  error_code?: string | null
  error?: string | null
  created_at: number
  updated_at: number
  attempts: number
  open_on_complete: boolean
  result?: unknown
}

type DesktopStatus = {
  data_dir?: string
  cache_policy?: {
    download_budget_bytes?: number | null
    tdlib_budget_bytes?: number | null
    upload_staging_max_age_seconds?: number | null
    upload_staging_budget_bytes?: number | null
    trash_max_age_seconds?: number | null
    trash_max_bytes?: number | null
    upload_mode?: 'staged' | 'direct'
  }
  cache?: { status?: string; bytes?: number; removed_bytes?: number; busy_workspaces?: number } | null
  account?: { authorization?: string; restriction?: string; access?: string }
  network?: {
    configured?: boolean
    valid?: boolean
    mode?: string
    server?: string | null
    port?: number | null
    authentication?: boolean
  }
  session?: { credentials_loaded?: boolean; user_id?: number | null; tdlib_path?: string | null; logging_in?: boolean }
  space?: { exists?: boolean; status?: string; space_id?: string | null; chat_id?: string | null; account_id?: string | null; directories?: string[] }
  mount?: { mounted?: boolean; mountpoint?: string | null }
}

type WinfspStatus = {
  installed?: boolean
}

type VcRuntimeStatus = {
  installed?: boolean
  missing?: string[]
}

type DependencyState = {
  installed?: boolean
  download_url?: string
}

type DependencyStatus = {
  vc_runtime?: DependencyState
  webview2?: DependencyState
  winfsp?: DependencyState
}

type LoginState = {
  active: boolean
  mode: 'qr' | 'phone'
  prompt?: string
  qrLink?: string
  qrSvg?: string
  error?: string
  cancelled?: boolean
}

const defaultUiSettings: UiSettings = {
  locale: 'auto',
  theme: 'system',
  close_to_tray: true,
  mountpoint: 'T:',
  tdlib_path: '',
  update_manifest: '',
  update_public_key: '',
  auto_start: false,
  auto_mount: false,
}

let uiSettings: UiSettings = { ...defaultUiSettings }
let currentLocale: LocaleTag = 'zh-CN'
let bannerDismissed = false
let bannerKey = ''
let loginState: LoginState = { active: false, mode: 'qr' }
let rangeTarget: FileRow | undefined
let syncProfiles: SyncProfile[] = []
let snapshotWatches: SyncSnapshotWatch[] = []
let auditSchedules: BackupAuditSchedule[] = []
let winfspStatus: WinfspStatus = {}
let vcRuntimeStatus: VcRuntimeStatus = {}
let dependencyStatus: DependencyStatus = {}
let dependencyNoticeDismissed = false
let dependencyNoticeSignature = ''

let localTasks: LocalTask[] = []
let jobs: RemoteJob[] = []
let desktopStatus: DesktopStatus = {}
let remoteSpaces: RemoteSpace[] = []
let remoteBindings: DirectoryBinding[] = []
let remoteVersions: RemoteVersion[] = []
let activeSpaceId: string | undefined
// Local rows and remote rows are kept apart so switching spaces never destroys
// the local catalogue loaded from SQLite.
let localRows: FileRow[] = []
let remoteRows: FileRow[] = []
let currentPath = '/'
let previousJobStates = new Map<string, string>()
let statusPollCounter = 0

const icons: Record<IconName, string> = {
  brand: '<path fill="#eff4f8" stroke="#112b45" stroke-width="1" stroke-linejoin="round" d="M2.2 10 5.6 6.5h8.7l3.4 3.5v6.3l-.9 1H3.1l-.9-1z"/><path fill="#c3cfdb" d="M2.8 10h14.1v1H2.8z"/><path fill="#71879d" stroke="#112b45" stroke-width=".7" d="M2.5 11h14.5v5.2l-1 1H3.5l-1-1z"/><path fill="#d9e3eb" stroke="none" d="M3.1 11.4h13.2v4.6l-.7.6H3.1z"/><path fill="#173752" stroke="none" d="M4.2 13h6.8v2H4.2z"/><path fill="#99aebe" stroke="none" d="M4.2 15.3H11v.4H4.2z"/><path fill="#293f4f" stroke="none" d="M12.3 12.8H15v2.7h-2.7z"/><path fill="#39c456" stroke="none" d="M12.9 13.4h1.5v1.5h-1.5z"/><path fill="#a3ed7b" stroke="none" d="M12.9 13.4h1.5V14h-1.5z"/><path fill="#112b45" stroke="none" d="m3.3 7.2 14-4-4.3 8.2-3.6-1.5-3 2.1-.6-3z"/><path fill="#fff" stroke="none" d="m3.3 7.2 14-4-4.3 8.2-3.6-1.5-3 2.1-.6-3z"/><path fill="#8dd8f7" stroke="none" d="m3.6 7.2 11.8-3.3-9.1 4.5z"/><path fill="#c9edfb" stroke="none" d="m3.6 7.2 7.9-2.4-5.2 3.3z"/><path fill="#237fc9" stroke="none" d="m6.3 8.4 9.1-4.5L13 11.5l-3.6-1.5z"/><path fill="#16589e" stroke="none" d="m8.4 8.7 7-4.8-2.4 7.6-3.6-1.5z"/><path fill="#fff" stroke="none" d="m6.3 8.4 9.1-4.5-7 5.2-1.5 1.8z"/><path fill="none" stroke="#d4f2ff" stroke-width=".4" d="m3.9 7.2 10.3-3"/><path fill="none" stroke="#0d447b" stroke-width=".45" d="m6.3 8.4 6.7 2.7"/>',
  files: '<path d="M4 5.5A1.5 1.5 0 0 1 5.5 4h5l2 2h6A1.5 1.5 0 0 1 20 7.5v10a1.5 1.5 0 0 1-1.5 1.5h-13A1.5 1.5 0 0 1 4 17.5z"/><path d="M4 8h16"/>',
  clock: '<circle cx="12" cy="12" r="8.5"/><path d="M12 7v5l3 2"/>',
  transfer: '<path d="M7 7h10l-3-3"/><path d="m17 7-3 3"/><path d="M17 17H7l3 3"/><path d="m7 17 3-3"/>',
  users: '<circle cx="9" cy="8" r="2.5"/><path d="M4.5 18a4.5 4.5 0 0 1 9 0"/><path d="M15 6.5a2.5 2.5 0 0 1 0 5M16 14a4 4 0 0 1 3.5 4"/>',
  settings: '<path d="M12 8.5a3.5 3.5 0 1 0 0 7 3.5 3.5 0 0 0 0-7Z"/><path d="m19 13 1.2 1-.9 1.8-1.6-.2a7.6 7.6 0 0 1-1.4 1.4l.2 1.6-1.8.9-1-1.2a7.6 7.6 0 0 1-2 .3l-1 1.2-1.8-.9.2-1.6A7.6 7.6 0 0 1 7.7 17l-1.6.2-.9-1.8 1.2-1a7.6 7.6 0 0 1-.3-2l-1.2-1 .9-1.8 1.6.2a7.6 7.6 0 0 1 1.4-1.4L8.6 6.8l1.8-.9 1 1.2a7.6 7.6 0 0 1 2-.3l1-1.2 1.8.9-.2 1.6a7.6 7.6 0 0 1 1.4 1.4l1.6-.2.9 1.8-1.2 1a7.6 7.6 0 0 1 .3 2Z"/>',
  search: '<circle cx="10.8" cy="10.8" r="5.8"/><path d="m15.2 15.2 4 4"/>',
  chevron: '<path d="m8 10 4 4 4-4"/>',
  upload: '<path d="M12 16V4"/><path d="m7 9 5-5 5 5"/><path d="M5 18.5h14"/>',
  download: '<path d="M12 4v12"/><path d="m7 11 5 5 5-5"/><path d="M5 19.5h14"/>',
  folder: '<path d="M3.5 7A1.5 1.5 0 0 1 5 5.5h4l1.6 2H19A1.5 1.5 0 0 1 20.5 9v7.5A1.5 1.5 0 0 1 19 18H5a1.5 1.5 0 0 1-1.5-1.5z"/>',
  file: '<path d="M6 3.5h7l5 5v12H6z"/><path d="M13 3.5v5h5"/>',
  video: '<rect x="3.5" y="5.5" width="12" height="13" rx="2"/><path d="m15.5 10 5-3v10l-5-3z"/>',
  grid: '<rect x="4" y="4" width="6" height="6" rx="1"/><rect x="14" y="4" width="6" height="6" rx="1"/><rect x="4" y="14" width="6" height="6" rx="1"/><rect x="14" y="14" width="6" height="6" rx="1"/>',
  list: '<path d="M5 6h14M5 12h14M5 18h14"/>',
  more: '<circle cx="6" cy="12" r="1" fill="currentColor" stroke="none"/><circle cx="12" cy="12" r="1" fill="currentColor" stroke="none"/><circle cx="18" cy="12" r="1" fill="currentColor" stroke="none"/>',
  pause: '<path d="M9 5v14M15 5v14"/>',
  close: '<path d="m6 6 12 12M18 6 6 18"/>',
  check: '<path d="m5 12 4 4L19 6"/>',
}

function icon(name: IconName, label = '') {
  return `<svg class="icon" aria-hidden="true" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round">${icons[name]}</svg>${label}`
}

// The desktop shell reads real data from SQLite. Browser preview starts empty
// and says so, instead of showing invented files that look real.
let visibleRows: FileRow[] = []

function fileName(path: string) {
  return path.split('/').filter(Boolean).pop() ?? path
}

// Remote names come from Telegram and can contain markup characters, so every
// interpolated value is escaped before it reaches innerHTML.
function escapeHtml(value: string) {
  return value.replace(/[&<>"']/g, (character) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' })[character] ?? character)
}

function setText(selector: string, text: string) {
  const element = document.querySelector<HTMLElement>(selector)
  if (element) element.textContent = text
}

function resolveLocale(tag: string): LocaleTag {
  if (tag === 'zh-CN' || tag === 'en') return tag
  return detectSystemLocale()
}

function applyDocumentLocale() {
  document.documentElement.lang = currentLocale
  document.title = t('app.title')
  const skip = document.querySelector<HTMLAnchorElement>('.skip-link')
  if (skip) skip.textContent = t('skip')
}

function applyTheme() {
  const prefersDark = window.matchMedia?.('(prefers-color-scheme: dark)').matches ?? false
  const resolved = uiSettings.theme === 'system' ? (prefersDark ? 'dark' : 'light') : uiSettings.theme
  document.documentElement.dataset.theme = resolved
  document.querySelector('meta[name="theme-color"]')?.setAttribute('content', resolved === 'dark' ? '#0b1220' : '#f8fafc')
}

function friendlyError(error: unknown): string {
  const text = String(error)
  if (text.includes('vc_runtime_missing')) return t('error.vc_runtime_missing')
  if (text.includes('winfsp_missing') || text.includes('error.winfsp')) return t('error.winfsp_missing')
  if (text.includes('login_required')) return t('error.login_required')
  if (text.includes('repository_busy')) return t('error.repository_busy')
  return text
}

function isMounted() {
  return desktopStatus.mount?.mounted === true
}

async function repositoryRoot() {
  return appDataDir ? `${await appDataDir()}/repository` : '.tele-drive'
}

// ---------------------------------------------------------------------------
// UI settings
// ---------------------------------------------------------------------------

async function loadUiSettings() {
  if (!invoke) {
    try {
      const raw = localStorage.getItem('tele-drive-ui')
      if (raw) uiSettings = { ...defaultUiSettings, ...(JSON.parse(raw) as Partial<UiSettings>) }
    } catch {
      uiSettings = { ...defaultUiSettings }
    }
    return
  }
  try {
    const loaded = await invoke<Partial<UiSettings> | null>('load_ui_settings', { dataDir: await repositoryRoot() })
    if (loaded) uiSettings = { ...defaultUiSettings, ...loaded }
  } catch {
    // Keep defaults when the settings file cannot be read.
  }
}

async function persistUiSettings(): Promise<boolean> {
  if (!invoke) {
    localStorage.setItem('tele-drive-ui', JSON.stringify(uiSettings))
    return true
  }
  try {
    await invoke('save_ui_settings', { dataDir: await repositoryRoot(), settings: uiSettings })
    return true
  } catch (error) {
    showNotice(t('notice.settingsFailed', { error: friendlyError(error) }))
    return false
  }
}

// ---------------------------------------------------------------------------
// Data loading
// ---------------------------------------------------------------------------

async function loadLocalCatalogue(quiet = false) {
  if (!invoke) {
    localRows = []
    applyDirectoryFilter()
    setText('[data-page-summary]', t('summary.preview'))
    return
  }
  const dataDir = await repositoryRoot()
  try {
    const local = await invoke<{ directories: Array<{ path: string }>; files: Array<{ path: string; size: number }>; tasks: LocalTask[]; staging?: StagedEntry[] }>('local_catalogue', { dataDir })
    localTasks = local.tasks
    const staging = local.staging ?? []
    if (local.files.length === 0 && local.directories.length === 0 && staging.length === 0) {
      localRows = []
      if (activeSpaceId) updateRows()
      else {
        visibleRows = []
        updateRows()
      }
      if (!quiet) showNotice(t('notice.localEmpty'))
      return
    }
    const rows = new Map<string, FileRow>()
    for (const directory of local.directories) {
      rows.set(directory.path.toLowerCase(), { name: fileName(directory.path), path: directory.path, kind: 'folder', modified: t('table.localDir'), size: t('table.sizeUnknown'), status: 'synced' })
    }
    for (const file of local.files) {
      rows.set(file.path.toLowerCase(), { name: fileName(file.path), path: file.path, kind: file.path.toLowerCase().endsWith('.mp4') ? 'video' : 'file', modified: t('table.localFile'), size: formatBytes(file.size), status: 'synced' })
    }
    for (const entry of staging) {
      const status = entry.state === 'failed' ? 'failed' : entry.state === 'uploaded' ? 'synced' : 'pending'
      rows.set(entry.path.toLowerCase(), {
        name: fileName(entry.path),
        path: entry.path,
        kind: entry.path.toLowerCase().endsWith('.mp4') ? 'video' : 'file',
        modified: stagedLabel(entry.state),
        size: formatBytes(entry.size),
        status,
        stagingState: entry.state,
      })
    }
    localRows = [...rows.values()]
    if (activeSpaceId) updateRows()
    else applyDirectoryFilter()
    if (!quiet) showNotice(t('notice.localLoaded', { files: local.files.length, dirs: local.directories.length, tasks: local.tasks.length }))
  } catch (error) {
    if (!quiet) showNotice(t('notice.localError', { error: friendlyError(error) }))
  }
}

function stagedLabel(state: string) {
  const key = `table.staged${state.charAt(0).toUpperCase()}${state.slice(1)}` as Parameters<typeof t>[0]
  const label = t(key)
  return label === key ? state : label
}

function childrenOf(path: string) {
  const source = activeSpaceId ? remoteRows : localRows
  const intermediate = activeSpaceId
    ? { modified: t('table.remoteDir'), status: 'remote' as const, remote: true }
    : { modified: t('table.localDir'), status: 'synced' as const }
  const prefix = path === '/' ? '/' : `${path}/`
  const children = new Map<string, FileRow>()
  for (const row of source) {
    if (!row.path.startsWith(prefix)) continue
    const rest = row.path.slice(prefix.length)
    if (!rest) continue
    const [first, ...others] = rest.split('/')
    if (others.length > 0) {
      // Intermediate directories may not be stored as their own row.
      const childPath = `${prefix}${first}`
      if (!children.has(childPath)) {
        children.set(childPath, { name: first, path: childPath, kind: 'folder', size: t('table.sizeUnknown'), ...intermediate })
      }
      continue
    }
    children.set(row.path, row)
  }
  return [...children.values()].sort((left, right) => {
    if (left.kind === 'folder' && right.kind !== 'folder') return -1
    if (right.kind === 'folder' && left.kind !== 'folder') return 1
    return left.name.localeCompare(right.name, getLocale())
  })
}

function applyDirectoryFilter() {
  visibleRows = childrenOf(currentPath)
  updateViewMode()
  updateRows()
  renderBreadcrumb()
}

function currentBinding() {
  return remoteBindings.find((binding) => binding.space_id === activeSpaceId && binding.logical_path === currentPath)
}

// The remote view mirrors the space index and allows remote uploads into a
// mapped topic; local folder creation is disabled there. While a read-only
// drive is mounted the repository lock blocks writes.
function updateViewMode() {
  const remote = activeSpaceId !== undefined
  const mounted = isMounted()
  const newFolder = document.querySelector<HTMLButtonElement>('#new-folder-button')
  const upload = document.querySelector<HTMLButtonElement>('#upload-button')
  const uploadLabel = document.querySelector<HTMLElement>('[data-upload-label]')
  const refresh = document.querySelector<HTMLButtonElement>('#refresh-remote-button')
  if (newFolder) {
    newFolder.hidden = remote
    newFolder.disabled = mounted
    newFolder.title = mounted ? t('notice.mountBlocksWrites') : ''
  }
  if (refresh) {
    refresh.hidden = !remote
    refresh.disabled = mounted
    refresh.title = mounted ? t('notice.mountBlocksWrites') : ''
  }
  if (upload) {
    const canRemoteUpload = remote && currentBinding() !== undefined
    upload.disabled = mounted || (remote && !canRemoteUpload)
    upload.title = mounted
      ? t('notice.mountBlocksWrites')
      : remote && !canRemoteUpload
        ? t('notice.remoteUploadNeedsTopic')
        : ''
  }
  if (uploadLabel) uploadLabel.textContent = remote ? t('actions.uploadRemote') : t('actions.uploadLocal')
}

function renderBreadcrumb() {
  const container = document.querySelector<HTMLElement>('[data-breadcrumb]')
  if (!container) return
  const segments = currentPath.split('/').filter(Boolean)
  const root = activeSpaceId ? t('breadcrumb.remoteRoot') : t('breadcrumb.localRoot')
  const parts = [`<a href="#" data-crumb="/">${escapeHtml(root)}</a>`]
  let accumulated = ''
  for (const segment of segments) {
    accumulated += `/${segment}`
    parts.push(`<span>/</span><button type="button" class="crumb-button" data-crumb="${escapeHtml(accumulated)}">${escapeHtml(segment)}</button>`)
  }
  container.innerHTML = parts.join('')
  container.querySelectorAll<HTMLElement>('[data-crumb]').forEach((element) => element.addEventListener('click', (event) => {
    event.preventDefault()
    navigateTo(element.dataset.crumb ?? '/')
  }))
  setText('[data-page-title]', segments.at(-1) ?? root)
}

function navigateTo(path: string) {
  currentPath = path === '' ? '/' : path
  applyDirectoryFilter()
}

async function loadRemoteCatalogue() {
  if (!invoke) {
    renderSpaceSwitcher()
    return
  }
  try {
    const remote = await invoke<{ spaces: RemoteSpace[]; bindings: DirectoryBinding[]; versions: RemoteVersion[] }>('remote_catalogue', { dataDir: await repositoryRoot() })
    remoteSpaces = remote.spaces
    remoteBindings = remote.bindings
    remoteVersions = remote.versions
    if (activeSpaceId && !remoteSpaces.some((space) => space.space_id === activeSpaceId)) activeSpaceId = undefined
    renderSpaceSwitcher()
    if (activeSpaceId) applyRemoteRows()
  } catch (error) {
    if (isMounted()) return
    showNotice(t('notice.remoteError', { error: friendlyError(error) }))
  }
}

function renderSpaceSwitcher() {
  const label = document.querySelector<HTMLElement>('[data-space-label]')
  if (!label) return
  const space = remoteSpaces.find((candidate) => candidate.space_id === activeSpaceId)
  label.textContent = space
    ? t('topbar.spaceLabel', { id: space.space_id.slice(0, 8), count: space.directory_count })
    : t('topbar.mySpace')
}

function applyRemoteRows() {
  if (!activeSpaceId) return
  const bindings = remoteBindings.filter((binding) => binding.space_id === activeSpaceId)
  const versions = remoteVersions.filter((version) => bindings.some((binding) => version.path === binding.logical_path || version.path.startsWith(`${binding.logical_path}/`)))
  const directories: FileRow[] = bindings.map((binding) => ({
    name: binding.name,
    path: binding.logical_path,
    kind: 'folder',
    modified: t('table.topic', { id: binding.topic_id }),
    size: t('table.sizeUnknown'),
    status: 'remote',
    remote: true,
  }))
  const files: FileRow[] = versions.map((version) => ({
    name: fileName(version.path),
    path: version.path,
    kind: version.path.toLowerCase().endsWith('.mp4') ? 'video' : 'file',
    modified: t('table.remoteVersion', { version: version.version }),
    size: version.multipart ? t('table.multipart') : t('table.sizeUnknown'),
    status: 'remote',
    remote: true,
  }))
  remoteRows = [...directories, ...files]
  applyDirectoryFilter()
}

async function loadDesktopStatus() {
  if (!invoke) {
    markStatusUnavailable()
    return
  }
  try {
    desktopStatus = await invoke<DesktopStatus>('desktop_status', { dataDir: await repositoryRoot() })
    renderStatus()
  } catch (error) {
    markStatusUnavailable()
    showNotice(t('notice.statusError', { error: friendlyError(error) }))
  }
}

async function loadJobs() {
  if (!invoke) {
    jobs = []
    updateTransfers()
    return
  }
  try {
    const result = await invoke<{ jobs: RemoteJob[]; active?: string | null }>('remote_jobs', { dataDir: await repositoryRoot() })
    const next = result.jobs ?? []
    let refreshRemote = false
    for (const job of next) {
      const previous = previousJobStates.get(job.id)
      if (previous && previous !== job.state) {
        if (job.state === 'completed') {
          showNotice(t('notice.jobCompleted', { name: job.title }))
          if (job.kind === 'upload' || job.kind === 'restore') refreshRemote = true
        } else if (job.state === 'failed') {
          showNotice(t('notice.jobFailed', { name: job.title }))
        } else if (job.state === 'cancelled') {
          showNotice(t('notice.jobCancelled', { name: job.title }))
        }
      }
      previousJobStates.set(job.id, job.state)
    }
    jobs = next
    updateTransfers()
    if (refreshRemote) {
      await loadRemoteCatalogue()
      await loadLocalCatalogue(true)
      await loadDesktopStatus()
    }
  } catch {
    // Polling failures are transient; keep the last known job list.
  }
}

// ---------------------------------------------------------------------------
// Status rendering
// ---------------------------------------------------------------------------

function accountLabel(account: NonNullable<DesktopStatus['account']>) {
  if (account.restriction === 'frozen') return t('account.frozen')
  if (account.restriction === 'deactivated') return t('account.deactivated')
  if (account.authorization === 'authentication_required') return t('account.authRequired')
  if (account.authorization === 'logging_out') return t('account.loggingOut')
  if (account.authorization === 'ready') return t('account.normal')
  return t('account.unknown')
}

function proxyLabel(network: NonNullable<DesktopStatus['network']>) {
  if (!network.configured || network.mode === 'direct') return t('settings.proxy.none')
  if (!network.valid) return t('settings.proxy.invalid')
  const mode = network.mode === 'socks5' ? 'SOCKS5' : network.mode === 'http' ? 'HTTP CONNECT' : (network.mode?.toUpperCase() ?? 'Proxy')
  return t('settings.proxy.active', {
    mode,
    server: network.server ?? '',
    port: network.port ?? '',
    auth: network.authentication ? t('settings.proxy.auth') : '',
  })
}

function spaceStatusLabel() {
  const space = desktopStatus.space
  if (!space?.exists) return t('settings.space.none')
  if (space.status === 'ready') {
    return t('settings.space.ready', { id: space.space_id ?? '—', count: space.directories?.length ?? 0 })
  }
  return t('settings.space.pending', { status: space.status ?? 'unknown' })
}

function renderStatus() {
  const account = desktopStatus.account ?? {}
  const network = desktopStatus.network ?? {}
  const session = desktopStatus.session ?? {}
  const cacheBytes = desktopStatus.cache?.bytes
  const signedIn = session.credentials_loaded === true
  setText('[data-setting-account]', accountLabel(account))
  setText(
    '[data-setting-session]',
    signedIn ? t('settings.session.ready', { id: session.user_id ?? '—' }) : t('settings.session.missing'),
  )
  setText('[data-setting-cache]', cacheBytes === undefined ? t('settings.cache.auto') : t('settings.cache.used', { bytes: formatBytes(cacheBytes) }))
  setText('[data-setting-proxy]', proxyLabel(network))
  setText('[data-setting-space]', spaceStatusLabel())
  const mounted = desktopStatus.mount?.mounted === true
  const drive = desktopStatus.mount?.mountpoint ?? ''
  setText('[data-setting-mount]', mounted ? t('settings.mount.mounted', { drive }) : t('settings.mount.unmounted'))

  const connectionLabel = !invoke
    ? t('connection.noService')
    : network.valid === false
      ? t('connection.proxyInvalid')
      : signedIn
        ? t('connection.connected')
        : t('connection.login')
  setText('[data-connection-label]', connectionLabel)
  document.querySelector<HTMLElement>('[data-connection]')?.classList.toggle('warn', !invoke || network.valid === false || !signedIn || account.restriction === 'frozen' || account.restriction === 'deactivated')

  const loginTrigger = document.querySelector<HTMLButtonElement>('[data-open-login]')
  if (loginTrigger) {
    loginTrigger.hidden = !invoke || signedIn
    loginTrigger.textContent = signedIn ? t('topbar.relogin') : t('topbar.login')
  }
  const mountChip = document.querySelector<HTMLElement>('[data-mount-chip]')
  if (mountChip) {
    mountChip.hidden = !mounted
    mountChip.textContent = mounted ? t('topbar.mounted', { drive }) : ''
  }

  if (cacheBytes !== undefined) {
    setText('[data-storage-value]', formatBytes(cacheBytes))
    const budget = desktopStatus.cache_policy?.download_budget_bytes
    const bar = document.querySelector<HTMLElement>('[data-storage-bar]')
    if (bar) bar.style.width = `${budget ? Math.min(100, Math.round((cacheBytes / budget) * 100)) : 0}%`
    setText(
      '[data-storage-note]',
      budget
        ? `${t('settings.cache.budget', { bytes: formatBytes(budget) })}${desktopStatus.cache?.busy_workspaces ? ` · ${desktopStatus.cache.busy_workspaces}` : ''}`
        : t('settings.cache.sub'),
    )
  } else {
    setText('[data-storage-value]', '—')
    setText('[data-storage-note]', invoke ? t('settings.cache.sub') : t('notice.browserPreview'))
  }
  renderAccountBanner()
  updateViewMode()
  applySettingsValues()
}

function renderAccountBanner() {
  const banner = document.querySelector<HTMLElement>('[data-account-banner]')
  if (!banner) return
  const restriction = desktopStatus.account?.restriction
  const key = restriction === 'frozen' || restriction === 'deactivated' ? restriction : ''
  if (key !== bannerKey) {
    bannerKey = key
    bannerDismissed = false
  }
  if (!key || bannerDismissed) {
    banner.hidden = true
    return
  }
  banner.hidden = false
  banner.dataset.kind = key
  setText('[data-account-banner-title]', t(key === 'frozen' ? 'banner.frozen.title' : 'banner.deactivated.title'))
  setText('[data-account-banner-body]', t(key === 'frozen' ? 'banner.frozen.body' : 'banner.deactivated.body'))
}

function markStatusUnavailable() {
  setText('[data-connection-label]', t('connection.noService'))
  document.querySelector<HTMLElement>('[data-connection]')?.classList.add('warn')
  setText('[data-setting-account]', t('account.unreadable'))
  setText('[data-setting-session]', t('account.unreadable'))
  setText('[data-setting-cache]', t('account.unreadable'))
  setText('[data-setting-space]', t('space.status.none'))
  setText('[data-setting-mount]', t('settings.mount.unmounted'))
  setText('[data-storage-value]', '—')
  setText('[data-storage-note]', t('notice.browserPreview'))
  const trigger = document.querySelector<HTMLButtonElement>('[data-open-login]')
  if (trigger) trigger.hidden = true
  const mountChip = document.querySelector<HTMLElement>('[data-mount-chip]')
  if (mountChip) mountChip.hidden = true
}

function updateRows() {
  const body = document.querySelector<HTMLTableSectionElement>('tbody')
  if (!body) return
  const emptyMarkup = activeSpaceId
    ? `<tr class="empty-row"><td colspan="5"><div class="empty-state"><span class="empty-state-icon">${icon('files')}</span><strong>${escapeHtml(t('table.emptyRemote.title'))}</strong><span>${escapeHtml(t('table.emptyRemote.body'))}</span></div></td></tr>`
    : `<tr class="empty-row"><td colspan="5"><div class="empty-state"><span class="empty-state-icon">${icon('files')}</span><strong>${escapeHtml(t('table.empty.title'))}</strong><span>${escapeHtml(t('table.empty.body'))}</span></div></td></tr>`
  body.innerHTML = visibleRows.length === 0 ? emptyMarkup : renderRows()
  const summary = document.querySelector<HTMLElement>('[data-page-summary]')
  if (summary) {
    summary.textContent = activeSpaceId
      ? t('summary.remote', { count: visibleRows.length })
      : t('summary.local', { count: visibleRows.length, completed: localTasks.filter((task) => task.state === 'completed').length })
  }
  updateSelection()
  updateTransfers()
}

function updateSelection() {
  const checkboxes = [...document.querySelectorAll<HTMLInputElement>('tbody .file-name input[type="checkbox"]')]
  const selected = checkboxes.filter((box) => box.checked).length
  setText('#selection-count', t('table.selected', { count: selected }))
  const all = document.querySelector<HTMLInputElement>('#select-all')
  if (all) {
    all.checked = checkboxes.length > 0 && selected === checkboxes.length
    all.indeterminate = selected > 0 && selected < checkboxes.length
  }
  setText('#nav-task-count', String(localTasks.length + jobs.length))
}

function phaseLabel(phase: string) {
  const key = `transfers.phase.${phase}` as Parameters<typeof t>[0]
  const translated = t(key)
  return translated === key ? phase : translated
}

function jobStateLabel(job: RemoteJob) {
  return t(`transfers.state.${job.state}` as Parameters<typeof t>[0])
}

function renderRemoteJob(job: RemoteJob) {
  const total = job.bytes_total
  const done = job.bytes_done
  const percent = total > 0 ? Math.min(100, Math.round((done / total) * 100)) : 0
  const running = job.state === 'running'
  const progressText = total > 0 ? t('transfers.progress', { done: formatBytes(done), total: formatBytes(total) }) : `${formatBytes(done)}`
  const speedText = running && job.speed_bps > 0 ? t('transfers.speed', { speed: formatSpeed(job.speed_bps) }) : ''
  const etaText = running
    ? job.eta_seconds != null
      ? t('transfers.eta', { time: formatDuration(job.eta_seconds) })
      : total > 0
        ? t('transfers.etaUnknown')
        : ''
    : ''
  const reason = job.error_code || job.error ? errorMessage(job.error_code, job.error) : ''
  const action = job.state === 'queued' || job.state === 'running'
    ? `<button class="task-action" type="button" data-cancel-job="${escapeHtml(job.id)}">${escapeHtml(t('transfers.cancel'))}</button>`
    : job.state === 'failed' || job.state === 'cancelled'
      ? `<button class="task-action" type="button" data-retry-job="${escapeHtml(job.id)}">${escapeHtml(t('transfers.retry'))}</button>`
      : ''
  const kind = t(`transfers.kind.${job.kind}` as Parameters<typeof t>[0])
  const phase = phaseLabel(job.phase)
  const attempt = job.attempts > 0 ? ` · ${t('transfers.attempts', { count: job.attempts })}` : ''
  return `<div class="remote-job ${job.state}" data-job-id="${escapeHtml(job.id)}">
    <div class="job-head"><span class="job-kind">${escapeHtml(kind)}</span><strong>${escapeHtml(job.title)}</strong><span class="job-state">${escapeHtml(jobStateLabel(job))}</span></div>
    <div class="progress-track ${running && total === 0 ? 'indeterminate' : ''}"><span style="width:${percent}%"></span></div>
    <div class="job-meta"><span>${escapeHtml(phase)}${escapeHtml(attempt)}</span><span>${escapeHtml(progressText)}</span><span>${escapeHtml(speedText)}</span><span>${escapeHtml(etaText)}</span>${action}</div>
    ${reason ? `<p class="job-error">${escapeHtml(t('transfers.error', { reason }))}</p>` : ''}
  </div>`
}

function renderLocalTask(task: LocalTask) {
  const stateKey = `localState.${task.state}` as Parameters<typeof t>[0]
  const translated = t(stateKey)
  const state = translated === stateKey ? task.state : translated
  const action = task.state === 'queued' || task.state === 'paused' || task.state === 'failed'
    ? `<button class="task-action" data-run-task="${task.id}" type="button">${escapeHtml(t(task.state === 'failed' ? 'localTask.retry' : 'localTask.run'))}</button>`
    : task.state === 'uploading'
      ? `<button class="task-action" data-cancel-task="${task.id}" type="button">${escapeHtml(t('localTask.cancel'))}</button>`
      : ''
  return `<div class="completed-transfer"><span class="completed-check ${task.state === 'failed' ? 'failed' : ''}">${icon(task.state === 'completed' ? 'check' : 'transfer')}</span><div><strong>${escapeHtml(fileName(task.path))}</strong><span>${escapeHtml(state)} · ${formatBytes(task.size)}</span></div>${action}</div>`
}

function updateTransfers() {
  const drawer = document.querySelector<HTMLElement>('.transfer-drawer')
  const count = document.querySelector<HTMLElement>('#transfer-count')
  if (!drawer || !count) return
  count.textContent = t('transfers.count', { local: localTasks.length, remote: jobs.length })
  const localMarkup = localTasks.slice(0, 6).map(renderLocalTask).join('')
  const remoteMarkup = jobs.slice(0, 8).map(renderRemoteJob).join('')
  const sections: string[] = []
  if (remoteMarkup) sections.push(`<p class="drawer-section">${escapeHtml(t('transfers.remoteSection'))}</p>${remoteMarkup}`)
  if (localMarkup) sections.push(`<p class="drawer-section">${escapeHtml(t('transfers.localSection'))}</p>${localMarkup}`)
  const body = drawer.querySelector('.transfer-body')
  if (body) body.innerHTML = sections.join('') || `<div class="drawer-empty"><span class="empty-state-icon">${icon('transfer')}</span><p>${escapeHtml(t('transfers.empty'))}</p></div>`
  body?.querySelectorAll<HTMLButtonElement>('[data-run-task]').forEach((button) => button.addEventListener('click', () => void runTask(Number(button.dataset.runTask))))
  body?.querySelectorAll<HTMLButtonElement>('[data-cancel-task]').forEach((button) => button.addEventListener('click', () => openRiskDialog({
    level: 'yellow',
    title: t('risk.cancelLocal.title'),
    body: t('risk.cancelLocal.body'),
    action: t('risk.cancelLocal.action'),
    risk: t('risk.cancelLocal.level'),
    onConfirm: () => void cancelTask(Number(button.dataset.cancelTask)),
  })))
  body?.querySelectorAll<HTMLButtonElement>('[data-cancel-job]').forEach((button) => button.addEventListener('click', () => openRiskDialog({
    level: 'yellow',
    title: t('risk.cancelRemote.title'),
    body: t('risk.cancelRemote.body'),
    action: t('risk.cancelRemote.action'),
    risk: t('risk.cancelRemote.level'),
    onConfirm: () => void cancelJob(button.dataset.cancelJob ?? ''),
  })))
  body?.querySelectorAll<HTMLButtonElement>('[data-retry-job]').forEach((button) => button.addEventListener('click', () => openRiskDialog({
    level: 'yellow',
    title: t('risk.retryRemote.title'),
    body: t('risk.retryRemote.body'),
    action: t('risk.retryRemote.action'),
    risk: t('risk.retryRemote.level'),
    onConfirm: () => void retryJob(button.dataset.retryJob ?? ''),
  })))
  updateSelection()
}

async function cancelJob(jobId: string) {
  if (!invoke || !jobId) return
  try {
    await invoke('remote_cancel', { jobId })
    showNotice(t('notice.remoteCancelRequested'))
    await loadJobs()
  } catch (error) {
    showNotice(t('notice.remoteActionFailed', { error: friendlyError(error) }))
  }
}

async function retryJob(jobId: string) {
  if (!invoke || !jobId) return
  try {
    await invoke('remote_retry', { jobId })
    showNotice(t('notice.remoteRetryQueued'))
    await loadJobs()
  } catch (error) {
    showNotice(t('notice.remoteActionFailed', { error: friendlyError(error) }))
  }
}

async function runTask(taskId: number) {
  if (!invoke) return
  try {
    await invoke('run_task', { dataDir: await repositoryRoot(), taskId })
    showNotice(t('notice.localTaskDone'))
    await loadLocalCatalogue()
  } catch (error) {
    showNotice(t('notice.localTaskFailed', { error: friendlyError(error) }))
    await loadLocalCatalogue()
  }
}

async function cancelTask(taskId: number) {
  if (!invoke) return
  try {
    await invoke('cancel_task', { dataDir: await repositoryRoot(), taskId })
    showNotice(t('notice.localCancelled'))
    await loadLocalCatalogue()
  } catch (error) {
    showNotice(t('notice.localCancelFailed', { error: friendlyError(error) }))
  }
}

function rowIcon(row: FileRow) {
  return `<span class="file-icon ${row.kind}">${icon(row.kind === 'folder' ? 'folder' : row.kind === 'video' ? 'video' : 'file')}</span>`
}

function renderRows() {
  return visibleRows.map((row) => {
    const name = escapeHtml(row.name)
    const path = escapeHtml(row.path)
    const statusLabel = row.status === 'empty'
      ? t('table.statusEmpty')
      : row.status === 'remote'
        ? t('table.statusRemote')
        : row.status === 'pending'
          ? t('table.statusPending')
          : row.status === 'failed'
            ? t('table.statusFailed')
            : t('table.statusSynced')
    return `<tr data-path="${path}" data-kind="${row.kind}" data-remote="${row.remote ? 'true' : 'false'}">
    <th scope="row"><label class="file-name"><input type="checkbox" aria-label="${escapeHtml(t('actions.selectRow', { name: row.name }))}" />${rowIcon(row)}${row.kind === 'folder' ? `<button class="folder-link" type="button" data-open-folder="${path}" aria-label="${escapeHtml(t('actions.openFolder', { name: row.name }))}">${name}</button>` : `<span>${name}</span>`}</label></th>
    <td data-label="${escapeHtml(t('table.modified'))}">${escapeHtml(row.modified)}</td>
    <td class="numeric" data-label="${escapeHtml(t('table.size'))}">${escapeHtml(row.size)}</td>
    <td data-label="${escapeHtml(t('table.status'))}"><span class="status ${row.status}"><span class="status-dot"></span>${escapeHtml(statusLabel)}</span></td>
    <td class="row-action"><button class="icon-button" type="button" data-row-action="${path}" aria-label="${escapeHtml(t('actions.more', { name: row.name }))}">${icon('more')}</button></td>
  </tr>`
  }).join('')
}

function showNotice(message: string) {
  const notice = document.querySelector<HTMLDivElement>('#notice')
  if (!notice) return
  notice.textContent = message
  notice.classList.add('is-visible')
  window.setTimeout(() => notice.classList.remove('is-visible'), 3200)
}

// ---------------------------------------------------------------------------
// Risk dialog
// ---------------------------------------------------------------------------

type RiskLevel = 'green' | 'yellow' | 'red'
type RiskDialogInput = { label: string; placeholder: string; value?: string; required?: boolean }
type RiskDialogConfig = {
  level: RiskLevel
  title: string
  body: string
  action: string
  risk: string
  badge?: string
  ackText?: string
  input?: RiskDialogInput
  /** Red operations require an explicit acknowledgement checkbox. */
  acknowledge?: boolean
  onConfirm: (value?: string) => void
}

let pendingRiskAction: ((value?: string) => void) | undefined

function openRiskDialog(config: RiskDialogConfig) {
  const dialog = document.querySelector<HTMLDialogElement>('#risk-dialog')
  if (!dialog) return
  const wrap = dialog.querySelector<HTMLElement>('[data-risk-input-wrap]')
  const label = dialog.querySelector<HTMLElement>('[data-risk-input-label]')
  const input = dialog.querySelector<HTMLInputElement>('[data-risk-input]')
  const ackWrap = dialog.querySelector<HTMLElement>('[data-risk-ack-wrap]')
  const ack = dialog.querySelector<HTMLInputElement>('[data-risk-ack]')
  const ackText = dialog.querySelector<HTMLElement>('[data-risk-ack-text]')
  const confirm = dialog.querySelector<HTMLButtonElement>('[data-risk-confirm]')
  if (!wrap || !label || !input || !ackWrap || !ack || !ackText || !confirm) return
  dialog.querySelector<HTMLElement>('[data-risk-badge]')!.textContent = config.badge ?? t(`risk.${config.level}.badge` as Parameters<typeof t>[0])
  dialog.querySelector<HTMLElement>('[data-risk-title]')!.textContent = config.title
  dialog.querySelector<HTMLElement>('[data-risk-body]')!.textContent = config.body
  dialog.querySelector<HTMLElement>('[data-risk-level]')!.textContent = config.risk
  ackText.textContent = config.ackText ?? t('risk.ack')
  dialog.className = `risk-dialog risk-${config.level}`
  confirm.textContent = config.action
  confirm.className = config.level === 'red' ? 'button danger' : config.level === 'yellow' ? 'button warning' : 'button primary'
  if (config.input) {
    wrap.hidden = false
    label.textContent = config.input.label
    input.placeholder = config.input.placeholder
    input.value = config.input.value ?? ''
    input.required = config.input.required ?? false
  } else {
    wrap.hidden = true
    input.value = ''
    input.required = false
  }
  const needsAck = config.acknowledge ?? config.level === 'red'
  ackWrap.hidden = !needsAck
  ack.checked = false
  confirm.disabled = (input.required && input.value.trim().length === 0) || needsAck
  pendingRiskAction = config.onConfirm
  // `returnValue` survives close/showModal, so reset it before every open.
  // Otherwise Escape after an earlier confirmation would replay that action.
  dialog.returnValue = ''
  dialog.showModal()
  if (config.input) input.focus()
  else if (needsAck) ack.focus()
}

// ---------------------------------------------------------------------------
// Remote actions
// ---------------------------------------------------------------------------

function confirmRemoteUpload() {
  if (!invoke) {
    showNotice(t('notice.previewNoUpload'))
    return
  }
  if (isMounted()) {
    showNotice(t('notice.mountBlocksWrites'))
    return
  }
  if (!desktopStatus.session?.credentials_loaded) {
    showNotice(t('notice.remoteUploadNoCredentials'))
    openLoginDialog()
    return
  }
  if (!desktopStatus.space?.exists || desktopStatus.space.status !== 'ready') {
    showNotice(t('notice.remoteUploadNeedsSpace'))
    return
  }
  const binding = currentBinding()
  if (!binding) {
    showNotice(t('notice.remoteUploadNeedsTopic'))
    return
  }
  openRiskDialog({
    level: 'yellow',
    title: t('risk.uploadRemote.title'),
    body: t('risk.uploadRemote.body'),
    action: t('risk.uploadRemote.action'),
    risk: t('risk.uploadRemote.level'),
    onConfirm: () => void pickRemoteFiles(binding),
  })
}

async function pickRemoteFiles(binding: DirectoryBinding) {
  if (!openFiles) {
    showNotice(t('notice.actionUnavailable'))
    return
  }
  const selected = await openFiles({ multiple: true })
  if (!selected) return
  const paths = Array.isArray(selected) ? selected : [selected]
  let queued = 0
  for (const source of paths) {
    const name = source.split(/[\\/]/).pop() ?? source
    try {
      await invoke?.('remote_upload_start', { dataDir: await repositoryRoot(), source, path: `${binding.logical_path}/${name}` })
      queued += 1
    } catch (error) {
      showNotice(t('notice.remoteQueueFailed', { error: friendlyError(error) }))
    }
  }
  if (queued > 0) {
    const first = paths[0]?.split(/[\\/]/).pop() ?? ''
    showNotice(queued === 1 ? t('notice.remoteQueued', { name: first }) : t('notice.remoteQueuedMany', { count: queued }))
  }
  await loadJobs()
}

async function refreshRemote() {
  if (!invoke) {
    showNotice(t('notice.actionUnavailable'))
    return
  }
  if (isMounted()) {
    showNotice(t('notice.mountBlocksWrites'))
    return
  }
  try {
    const report = await invoke<{ bindings_synced?: boolean; catalogue_imported?: boolean; catalogue_error?: string; network_skipped?: string }>('remote_refresh', { dataDir: await repositoryRoot() })
    if (report.catalogue_imported) showNotice(t('notice.refreshCatalogue'))
    else if (report.catalogue_error) showNotice(t('notice.refreshNoSnapshot'))
    else if (report.network_skipped) showNotice(t('notice.refreshBindingsOnly'))
    else if (report.bindings_synced) showNotice(t('notice.refreshDone'))
    else showNotice(t('notice.remoteUploadNeedsSpace'))
    await loadRemoteCatalogue()
    await loadDesktopStatus()
    if (activeSpaceId) applyRemoteRows()
  } catch (error) {
    showNotice(t('notice.refreshFailed', { error: friendlyError(error) }))
  }
}

function confirmCreateSpace() {
  if (!invoke) {
    showNotice(t('notice.actionUnavailable'))
    return
  }
  openRiskDialog({
    level: 'red',
    title: t('risk.newSpace.title'),
    body: t('risk.newSpace.body'),
    action: t('risk.newSpace.action'),
    risk: t('risk.newSpace.level'),
    onConfirm: () => void createSpace(),
  })
}

async function createSpace() {
  if (!invoke) return
  if (!desktopStatus.session?.credentials_loaded) {
    showNotice(t('login.requiredForAction'))
    openLoginDialog()
    return
  }
  showNotice(t('notice.spaceCreating'))
  try {
    await invoke('space_create', { dataDir: await repositoryRoot() })
    showNotice(t('notice.spaceCreated'))
    await loadDesktopStatus()
    await loadRemoteCatalogue()
  } catch (error) {
    showNotice(t('notice.remoteActionFailed', { error: friendlyError(error) }))
  }
}

function confirmCreateTopic() {
  if (!invoke) {
    showNotice(t('notice.actionUnavailable'))
    return
  }
  if (!desktopStatus.space?.exists) {
    showNotice(t('notice.remoteUploadNeedsSpace'))
    return
  }
  openRiskDialog({
    level: 'red',
    title: t('risk.newTopic.title'),
    body: t('risk.newTopic.body'),
    action: t('risk.newTopic.action'),
    risk: t('risk.newTopic.level'),
    input: { label: t('risk.newTopic.label'), placeholder: t('risk.newTopic.placeholder'), required: true },
    onConfirm: (value) => {
      if (value) void createTopic(value)
    },
  })
}

async function createTopic(name: string) {
  if (!invoke) return
  if (!desktopStatus.session?.credentials_loaded) {
    showNotice(t('login.requiredForAction'))
    openLoginDialog()
    return
  }
  showNotice(t('notice.topicCreating'))
  try {
    await invoke('space_topic_create', { dataDir: await repositoryRoot(), name })
    showNotice(t('notice.topicCreated', { name }))
    await loadDesktopStatus()
    await loadRemoteCatalogue()
  } catch (error) {
    showNotice(t('notice.remoteActionFailed', { error: friendlyError(error) }))
  }
}

function confirmDownloadRemote(row: FileRow) {
  if (!invoke || !saveFile) {
    showNotice(t('notice.actionUnavailable'))
    return
  }
  if (isMounted()) {
    showNotice(t('notice.mountBlocksWrites'))
    return
  }
  if (!desktopStatus.session?.credentials_loaded) {
    showNotice(t('login.requiredForAction'))
    openLoginDialog()
    return
  }
  openRiskDialog({
    level: 'yellow',
    title: t('risk.downloadRemote.title'),
    body: t('risk.downloadRemote.body'),
    action: t('risk.downloadRemote.action'),
    risk: t('risk.downloadRemote.level'),
    onConfirm: () => void downloadRemoteTo(row),
  })
}

async function downloadRemoteTo(row: FileRow) {
  if (!invoke || !saveFile) return
  const destination = await saveFile({ defaultPath: row.name })
  if (!destination) return
  try {
    await invoke('remote_download_start', { dataDir: await repositoryRoot(), path: row.path, destination })
    showNotice(t('notice.remoteDownloadQueued', { name: row.name }))
    await loadJobs()
  } catch (error) {
    showNotice(t('notice.remoteActionFailed', { error: friendlyError(error) }))
  }
}

function confirmOpenRemote(row: FileRow) {
  if (!invoke) {
    showNotice(t('notice.actionUnavailable'))
    return
  }
  if (isMounted()) {
    showNotice(t('notice.mountBlocksWrites'))
    return
  }
  if (!desktopStatus.session?.credentials_loaded) {
    showNotice(t('login.requiredForAction'))
    openLoginDialog()
    return
  }
  openRiskDialog({
    level: 'yellow',
    title: t('risk.openRemote.title'),
    body: t('risk.openRemote.body'),
    action: t('risk.openRemote.action'),
    risk: t('risk.openRemote.level'),
    onConfirm: () => void openRemoteInExplorer(row),
  })
}

async function openRemoteInExplorer(row: FileRow) {
  if (!invoke) return
  try {
    await invoke('remote_open_start', { dataDir: await repositoryRoot(), path: row.path })
    showNotice(t('notice.remoteOpenQueued', { name: row.name }))
    await loadJobs()
  } catch (error) {
    showNotice(t('notice.remoteActionFailed', { error: friendlyError(error) }))
  }
}

async function openLocalInExplorer(row: FileRow) {
  if (!invoke) {
    showNotice(t('notice.actionUnavailable'))
    return
  }
  try {
    await invoke('open_local_in_explorer', { dataDir: await repositoryRoot(), path: row.path })
  } catch (error) {
    showNotice(t('notice.remoteActionFailed', { error: friendlyError(error) }))
  }
}

function openFileActions(row: FileRow) {
  const dialog = document.querySelector<HTMLDialogElement>('#actions-dialog')
  if (!dialog) return
  if (row.kind === 'folder') {
    navigateTo(row.path)
    return
  }
  const body = dialog.querySelector<HTMLElement>('[data-actions-body]')
  const title = dialog.querySelector<HTMLElement>('[data-actions-title]')
  if (!body || !title) return
  title.textContent = row.name
  if (row.remote) {
    const kind = previewKind(row.path)
    const previewButton = kind
      ? `<button class="setting-button" type="button" data-file-action="preview">${escapeHtml(t(kind === 'image' ? 'fileActions.previewImage' : 'fileActions.previewVideo'))}<span>${escapeHtml(t(kind === 'image' ? 'fileActions.previewImageSub' : 'fileActions.previewVideoSub'))}</span></button>`
      : ''
    body.innerHTML = `<p class="settings-hint">${escapeHtml(t('fileActions.remoteOnly'))}</p>
      <div class="settings-inline">
        ${previewButton}
        <button class="setting-button" type="button" data-file-action="download">${escapeHtml(t('fileActions.downloadTo'))}<span>${escapeHtml(t('fileActions.downloadToSub'))}</span></button>
        <button class="setting-button" type="button" data-file-action="explorer">${escapeHtml(t('fileActions.openExplorer'))}<span>${escapeHtml(t('fileActions.openExplorerSub'))}</span></button>
        <button class="setting-button" type="button" data-file-action="range">${escapeHtml(t('fileActions.rangeRead'))}<span>${escapeHtml(t('fileActions.rangeReadSub'))}</span></button>
      </div>`
    body.querySelector<HTMLButtonElement>('[data-file-action="preview"]')?.addEventListener('click', () => { dialog.close(); void openPreview(row) })
    body.querySelector<HTMLButtonElement>('[data-file-action="download"]')?.addEventListener('click', () => { dialog.close(); confirmDownloadRemote(row) })
    body.querySelector<HTMLButtonElement>('[data-file-action="explorer"]')?.addEventListener('click', () => { dialog.close(); confirmOpenRemote(row) })
    body.querySelector<HTMLButtonElement>('[data-file-action="range"]')?.addEventListener('click', () => { dialog.close(); openRangeDialog(row) })
  } else {
    const canUpload = row.stagingState !== undefined && row.stagingState !== 'uploaded'
    body.innerHTML = `<div class="settings-inline">
      <button class="setting-button" type="button" data-file-action="local">${escapeHtml(t('fileActions.localOpen'))}<span>${escapeHtml(t('fileActions.localOpenSub'))}</span></button>
      ${canUpload ? `<button class="setting-button" type="button" data-file-action="upload-pending">${escapeHtml(t('fileActions.uploadPending'))}<span>${escapeHtml(t('fileActions.uploadPendingSub'))}</span></button>` : ''}
    </div>`
    body.querySelector<HTMLButtonElement>('[data-file-action="local"]')?.addEventListener('click', () => { dialog.close(); void openLocalInExplorer(row) })
    body.querySelector<HTMLButtonElement>('[data-file-action="upload-pending"]')?.addEventListener('click', () => { dialog.close(); confirmPendingUpload(row) })
  }
  dialog.showModal()
}

function confirmPendingUpload(row: FileRow) {
  if (!invoke) {
    showNotice(t('notice.actionUnavailable'))
    return
  }
  if (isMounted()) {
    showNotice(t('notice.mountBlocksWrites'))
    return
  }
  if (!desktopStatus.session?.credentials_loaded) {
    showNotice(t('login.requiredForAction'))
    openLoginDialog()
    return
  }
  if (!desktopStatus.space?.exists || desktopStatus.space.status !== 'ready') {
    showNotice(t('notice.pendingUploadNeedsSpace'))
    return
  }
  openRiskDialog({
    level: 'yellow',
    title: t('risk.pendingUpload.title'),
    body: t('risk.pendingUpload.body'),
    action: t('risk.pendingUpload.action'),
    risk: t('risk.pendingUpload.level'),
    onConfirm: () => void startPendingUpload(row),
  })
}

async function startPendingUpload(row: FileRow) {
  if (!invoke) return
  try {
    await invoke('pending_upload_start', { dataDir: await repositoryRoot(), path: row.path })
    showNotice(t('notice.pendingUploadQueued', { name: row.name }))
    await loadJobs()
  } catch (error) {
    const text = String(error)
    const message = text.includes('space_missing')
      ? t('notice.pendingUploadNeedsSpace')
      : text.includes('topic_missing')
        ? t('notice.pendingUploadNeedsTopic')
        : friendlyError(error)
    showNotice(t('notice.remoteActionFailed', { error: message }))
  }
}

function previewKind(path: string): 'image' | 'video' | null {
  const extension = path.toLowerCase().split('.').pop() ?? ''
  if (['png', 'jpg', 'jpeg', 'gif', 'webp', 'bmp', 'svg'].includes(extension)) return 'image'
  if (['mp4', 'm4v', 'webm', 'mov'].includes(extension)) return 'video'
  return null
}

function previewStreamUrl(path: string, dataDir: string, attempt: number) {
  if (!convertFileSrc) return ''
  return convertFileSrc(
    `stream?path=${encodeURIComponent(path)}&dataDir=${encodeURIComponent(dataDir)}&attempt=${attempt}`,
    'teledrive',
  )
}

async function openPreview(row: FileRow) {
  const dialog = document.querySelector<HTMLDialogElement>('#preview-dialog')
  const kind = previewKind(row.path)
  if (!dialog || !kind) return
  if (!invoke || !convertFileSrc) {
    showNotice(t('notice.actionUnavailable'))
    return
  }
  if (!desktopStatus.session?.credentials_loaded) {
    showNotice(t('login.requiredForAction'))
    openLoginDialog()
    return
  }
  const title = dialog.querySelector<HTMLElement>('[data-preview-title]')
  const body = dialog.querySelector<HTMLElement>('[data-preview-body]')
  const hint = dialog.querySelector<HTMLElement>('[data-preview-hint]')
  if (title) title.textContent = row.name
  if (hint) hint.textContent = t(kind === 'image' ? 'preview.imageHint' : 'preview.videoHint')
  if (body) body.innerHTML = `<p class="space-empty">${escapeHtml(t('common.loading'))}</p>`
  dialog.showModal()
  const dataDir = await repositoryRoot()
  if (!body) return
  const showFailure = () => {
    if (dialog.open) body.innerHTML = `<p class="space-empty">${escapeHtml(t('preview.failed'))}</p>`
  }
  let retries = 0
  const attachRecovery = (media: HTMLImageElement | HTMLVideoElement) => {
    media.addEventListener('error', () => {
      if (!dialog.open) return
      if (retries >= 1) {
        showFailure()
        return
      }
      retries += 1
      if (media instanceof HTMLVideoElement) {
        const resume = Number.isFinite(media.currentTime) ? media.currentTime : 0
        const resumePlayback = !media.paused
        media.addEventListener('loadedmetadata', () => {
          try {
            const limit = Number.isFinite(media.duration) && media.duration > 0
              ? Math.max(0, media.duration - 0.05)
              : resume
            if (resume > 0) media.currentTime = Math.min(resume, limit)
          } catch {
            // Best-effort resume after a transient range failure.
          }
          if (resumePlayback) void media.play().catch(() => {})
        }, { once: true })
        media.src = previewStreamUrl(row.path, dataDir, retries)
        media.load()
      } else {
        const retry = document.createElement('img')
        retry.alt = row.name
        retry.src = previewStreamUrl(row.path, dataDir, retries)
        retry.addEventListener('error', showFailure, { once: true })
        media.replaceWith(retry)
      }
    })
  }
  const url = previewStreamUrl(row.path, dataDir, 0)
  if (kind === 'image') {
    body.innerHTML = `<img src="${escapeHtml(url)}" alt="${escapeHtml(row.name)}" />`
  } else {
    body.innerHTML = `<video controls preload="metadata" src="${escapeHtml(url)}"></video>`
  }
  const media = body.querySelector<HTMLImageElement | HTMLVideoElement>('img, video')
  if (media) attachRecovery(media)
}

function openRangeDialog(row: FileRow) {
  const dialog = document.querySelector<HTMLDialogElement>('#range-dialog')
  if (!dialog) return
  rangeTarget = row
  setText('[data-range-title]', row.name)
  const result = dialog.querySelector<HTMLElement>('[data-range-result]')
  if (result) result.textContent = ''
  const offset = dialog.querySelector<HTMLInputElement>('#range-offset')
  const length = dialog.querySelector<HTMLInputElement>('#range-length')
  if (offset) offset.value = '0'
  if (length) length.value = '65536'
  dialog.showModal()
}

function confirmRangeRead() {
  const dialog = document.querySelector<HTMLDialogElement>('#range-dialog')
  if (!dialog || !rangeTarget) return
  if (!invoke) {
    showNotice(t('notice.actionUnavailable'))
    return
  }
  if (!desktopStatus.session?.credentials_loaded) {
    showNotice(t('login.requiredForAction'))
    dialog.close()
    openLoginDialog()
    return
  }
  openRiskDialog({
    level: 'yellow',
    title: t('risk.rangeRead.title'),
    body: t('risk.rangeRead.body'),
    action: t('risk.rangeRead.action'),
    risk: t('risk.rangeRead.level'),
    onConfirm: () => void readRange(),
  })
}

async function readRange() {
  const dialog = document.querySelector<HTMLDialogElement>('#range-dialog')
  if (!dialog || !rangeTarget) return
  if (!invoke) {
    showNotice(t('notice.actionUnavailable'))
    return
  }
  const offset = Number(dialog.querySelector<HTMLInputElement>('#range-offset')?.value ?? '0')
  const length = Number(dialog.querySelector<HTMLInputElement>('#range-length')?.value ?? '0')
  const result = dialog.querySelector<HTMLElement>('[data-range-result]')
  if (!Number.isFinite(offset) || offset < 0 || !Number.isFinite(length) || length <= 0) {
    if (result) result.textContent = t('range.failed', { error: t('error.invalid') })
    return
  }
  if (result) result.textContent = t('range.reading')
  try {
    const report = await invoke<{ report: Record<string, unknown>; preview_hex: string }>('remote_range_read', {
      dataDir: await repositoryRoot(),
      path: rangeTarget.path,
      offset: Math.floor(offset),
      length: Math.floor(length),
    })
    const info = report.report
    const whole = info.whole_file_downloaded ? t('range.wholeYes') : t('range.wholeNo')
    const lines = [
      t('range.result', {
        bytes: Number(info.bytes_read ?? 0),
        downloaded: Number(info.parts_downloaded ?? 0),
        reused: Number(info.parts_reused ?? 0),
        whole,
      }),
      t('range.parts', { parts: Array.isArray(info.parts_touched) ? (info.parts_touched as number[]).join(', ') : '—' }),
      t('range.preview', { hex: report.preview_hex || '—' }),
    ]
    if (result) result.textContent = lines.join('\n')
  } catch (error) {
    if (result) result.textContent = t('range.failed', { error: friendlyError(error) })
  }
}

// ---------------------------------------------------------------------------
// Login dialog
// ---------------------------------------------------------------------------

async function refreshVcRuntimeStatus() {
  if (!invoke) return
  try {
    vcRuntimeStatus = (await invoke<VcRuntimeStatus>('vc_runtime_status')) ?? {}
  } catch {
    return
  }
  const missing = vcRuntimeStatus.installed === false
  const hint = document.querySelector<HTMLElement>('[data-login-vc-hint]')
  if (hint) {
    hint.hidden = !missing
    hint.textContent = missing ? t('login.vcRuntimeMissing') : ''
  }
}

const components = [
  { id: 'vc_runtime', key: 'vcRuntime' },
  { id: 'webview2', key: 'webview2' },
  { id: 'winfsp', key: 'winfsp' },
] as const

function renderDependencies() {
  const missing: string[] = []
  const rows: string[] = []
  const alerts: string[] = []
  for (const { id, key } of components) {
    const installed = dependencyStatus[id]?.installed
    const name = t(`dependencies.${key}.name` as const)
    const benefit = t(`dependencies.${key}.benefit` as const)
    const state = installed === true ? t('dependencies.status.installed')
      : installed === false ? t('dependencies.status.missing') : t('dependencies.status.unknown')
    const download = `<button type="button" class="setting-button inline dependency-download" data-dependency-download="${id}" aria-label="${escapeHtml(t('dependencies.download') + ' · ' + name)}">${escapeHtml(t('dependencies.download'))}</button>`
    const copy = `<strong>${escapeHtml(name)}</strong><span>${escapeHtml(benefit)}</span>`
    rows.push(`<li><span>${copy}</span><b>${escapeHtml(state)}</b>${download}</li>`)
    if (installed === false) {
      missing.push(name)
      alerts.push(`<li><span>${copy}</span>${download}</li>`)
    }
  }
  const list = document.querySelector<HTMLElement>('[data-settings-dependencies]')!
  list.innerHTML = rows.join('')
  const banner = document.querySelector<HTMLElement>('[data-dependency-banner]')!
  const signature = components.filter(({ id }) => dependencyStatus[id]?.installed === false).map(({ id }) => id).join(':')
  if (signature !== dependencyNoticeSignature) dependencyNoticeDismissed = false
  dependencyNoticeSignature = signature
  banner.hidden = !signature || dependencyNoticeDismissed
  setText('[data-dependency-banner-title]', t('dependencies.banner.title'))
  banner.querySelector('ul')!.innerHTML = alerts.join('')
  return missing
}

let dependencyCheckPending = false
async function refreshDependencies() {
  if (dependencyCheckPending) return
  const button = document.querySelector<HTMLButtonElement>('[data-settings-action="dependency-check"]')!
  const result = '[data-dependency-check-result]'
  if (!invoke) {
    button.disabled = true
    setText(result, t('notice.browserPreview'))
    return
  }
  dependencyCheckPending = true
  button.disabled = true
  setText(result, t('dependencies.checking'))
  try {
    const status = await invoke<DependencyStatus>('dependency_status')
    if (components.some(({ id }) => typeof status?.[id]?.installed !== 'boolean')) {
      throw new Error(t('dependencies.status.unknown'))
    }
    dependencyStatus = status
    winfspStatus = status.winfsp ?? {}
    applyWinfspStatus()
    const missing = renderDependencies()
    setText(result, missing.length ? t('dependencies.missingResult', { names: missing.join(t('dependencies.listSeparator')) }) : t('dependencies.allReady'))
  } catch (error) {
    dependencyStatus = {}
    renderDependencies()
    setText(result, t('dependencies.checkFailed', { error: friendlyError(error) }))
  } finally {
    dependencyCheckPending = false
    button.disabled = false
  }
}

function handleDependencyDownload(event: Event) {
  const button = event.target instanceof Element ? event.target.closest<HTMLButtonElement>('[data-dependency-download]') : null
  if (!button || !invoke) return
  const component = button.dataset.dependencyDownload
  void invoke('open_dependency_download', { component }).catch((error) => {
    const message = t('notice.openFailed', { error: friendlyError(error) })
    if (button.closest('dialog')) setText('[data-dependency-check-result]', message)
    else showNotice(message)
  })
}

function openLoginDialog() {
  const dialog = document.querySelector<HTMLDialogElement>('#login-dialog')
  if (!dialog) return
  if (!invoke) {
    showNotice(t('login.noService'))
    return
  }
  const tdlib = dialog.querySelector<HTMLInputElement>('#login-tdlib')
  if (tdlib && !tdlib.value) tdlib.value = uiSettings.tdlib_path
  renderLoginState(dialog)
  void refreshVcRuntimeStatus()
  dialog.showModal()
}

function renderLoginState(dialog: HTMLDialogElement) {
  const form = dialog.querySelector<HTMLElement>('[data-login-form]')
  const progress = dialog.querySelector<HTMLElement>('[data-login-progress]')
  const qr = dialog.querySelector<HTMLElement>('[data-login-qr]')
  const qrImage = dialog.querySelector<HTMLImageElement>('[data-login-qr-image]')
  const link = dialog.querySelector<HTMLElement>('[data-login-link]')
  const prompt = dialog.querySelector<HTMLElement>('[data-login-prompt]')
  const promptLabel = dialog.querySelector<HTMLElement>('[data-login-prompt-label]')
  const status = dialog.querySelector<HTMLElement>('[data-login-status]')
  if (!form || !progress || !qr || !prompt || !status) return
  form.hidden = loginState.active
  progress.hidden = !loginState.active && !loginState.error && !loginState.cancelled
  if (qrImage && loginState.qrSvg) {
    qrImage.src = `data:image/svg+xml;charset=utf-8,${encodeURIComponent(loginState.qrSvg)}`
    qrImage.alt = t('login.qrAlt')
  }
  if (link) link.textContent = loginState.qrLink ? t('login.link', { link: loginState.qrLink }) : ''
  if (qr) qr.hidden = !loginState.qrSvg
  if (prompt && promptLabel) {
    prompt.hidden = !loginState.prompt
    if (loginState.prompt) {
      const key = `login.prompt.${loginState.prompt}` as Parameters<typeof t>[0]
      promptLabel.textContent = t(key)
    }
  }
  if (status) {
    status.textContent = loginState.error
      ? t('login.failed', { error: loginState.error })
      : loginState.cancelled
        ? t('login.cancelled')
        : loginState.active
          ? t('login.waiting')
          : ''
  }
  const submitButton = dialog.querySelector<HTMLButtonElement>('[data-login-submit]')
  if (submitButton) submitButton.hidden = !loginState.prompt
  const cancelButton = dialog.querySelector<HTMLButtonElement>('[data-login-cancel]')
  if (cancelButton) cancelButton.hidden = !loginState.active
}

function handleLoginEvent(payload: { kind: string; prompt?: string; link?: string; svg?: string; user_id?: number; code?: string; error?: string }) {
  const dialog = document.querySelector<HTMLDialogElement>('#login-dialog')
  if (payload.kind === 'qr') {
    loginState = { active: true, mode: loginState.mode, qrLink: payload.link, qrSvg: payload.svg }
    if (dialog) renderLoginState(dialog)
  } else if (payload.kind === 'prompt') {
    loginState = { active: true, mode: loginState.mode, prompt: payload.prompt }
    if (dialog) {
      renderLoginState(dialog)
      dialog.querySelector<HTMLInputElement>('[data-login-prompt-input]')?.focus()
    }
  } else if (payload.kind === 'ready') {
    loginState = { active: false, mode: loginState.mode }
    if (dialog?.open) dialog.close()
    showNotice(t('login.success'))
    void loadDesktopStatus()
    void loadRemoteCatalogue()
  } else if (payload.kind === 'error') {
    loginState = { active: false, mode: loginState.mode, error: errorMessage(payload.code, payload.error) }
    if (dialog) renderLoginState(dialog)
    showNotice(t('login.failed', { error: errorMessage(payload.code, payload.error) }))
  }
}

async function startLogin() {
  const dialog = document.querySelector<HTMLDialogElement>('#login-dialog')
  if (!dialog || !invoke) {
    showNotice(t('login.noService'))
    return
  }
  const tdlibPath = dialog.querySelector<HTMLInputElement>('#login-tdlib')?.value.trim() ?? ''
  const apiIdRaw = dialog.querySelector<HTMLInputElement>('#login-api-id')?.value.trim() ?? ''
  const apiHash = dialog.querySelector<HTMLInputElement>('#login-api-hash')?.value.trim() ?? ''
  const passphrase = dialog.querySelector<HTMLInputElement>('#login-passphrase')?.value ?? ''
  const mode = dialog.querySelector<HTMLInputElement>('input[name="login-mode"]:checked')?.value === 'phone' ? 'phone' : 'qr'
  if (tdlibPath && tdlibPath !== uiSettings.tdlib_path) {
    uiSettings.tdlib_path = tdlibPath
    void persistUiSettings()
  }
  loginState = { active: true, mode }
  renderLoginState(dialog)
  try {
    await invoke('login_start', {
      dataDir: await repositoryRoot(),
      phone: mode === 'phone',
      apiId: apiIdRaw ? Number(apiIdRaw) : undefined,
      apiHash: apiHash || undefined,
      passphrase,
      tdlibPath: tdlibPath || undefined,
    })
  } catch (error) {
    loginState = { active: false, mode, error: friendlyError(error) }
    renderLoginState(dialog)
  }
}

async function submitLoginPrompt() {
  const dialog = document.querySelector<HTMLDialogElement>('#login-dialog')
  const input = dialog?.querySelector<HTMLInputElement>('[data-login-prompt-input]')
  if (!dialog || !input || !invoke) return
  const value = input.value
  if (!value.trim()) return
  input.value = ''
  const prompt = dialog.querySelector<HTMLElement>('[data-login-prompt]')
  if (prompt) prompt.hidden = true
  try {
    await invoke('login_submit', { value })
  } catch (error) {
    loginState = { active: false, mode: loginState.mode, error: friendlyError(error) }
    renderLoginState(dialog)
  }
}

async function cancelLogin() {
  if (!invoke) return
  try {
    await invoke('login_cancel')
  } catch {
    // The login may already have finished.
  }
  loginState = { active: false, mode: loginState.mode, cancelled: true }
  const dialog = document.querySelector<HTMLDialogElement>('#login-dialog')
  if (dialog) renderLoginState(dialog)
}

// ---------------------------------------------------------------------------
// Mount and recovery flows
// ---------------------------------------------------------------------------

async function refreshWinfspStatus(): Promise<WinfspStatus | null> {
  if (!invoke) {
    applyWinfspStatus()
    return null
  }
  try {
    winfspStatus = (await invoke<WinfspStatus>('winfsp_status')) ?? {}
  } catch {
    winfspStatus = {}
  }
  applyWinfspStatus()
  return winfspStatus
}

function applyWinfspStatus() {
  const status = document.querySelector<HTMLElement>('[data-setting-winfsp]')
  if (status) {
    if (winfspStatus.installed === true) {
      status.textContent = t('settings.mount.componentInstalled')
    } else if (winfspStatus.installed === false) {
      status.textContent = t('settings.mount.componentMissing')
    } else {
      status.textContent = t('settings.mount.componentUnknown')
    }
  }
  const download = document.querySelector<HTMLButtonElement>('[data-settings-action="winfsp-download"]')
  if (download) download.hidden = winfspStatus.installed !== false
}

function openWinfspDownload() {
  if (invoke) {
    void invoke('open_winfsp_site').catch((error) => {
      showNotice(t('notice.openFailed', { error: friendlyError(error) }))
    })
  } else {
    window.open('https://winfsp.dev/', '_blank', 'noopener,noreferrer')
  }
}

function confirmWinfspMissing() {
  openRiskDialog({
    level: 'green',
    title: t('risk.winfspMissing.title'),
    body: t('risk.winfspMissing.body'),
    action: t('risk.winfspMissing.action'),
    risk: t('risk.winfspMissing.level'),
    onConfirm: () => openWinfspDownload(),
  })
}

function confirmMountStart() {
  if (!invoke) {
    showNotice(t('notice.actionUnavailable'))
    return
  }
  const drive = (document.querySelector<HTMLInputElement>('#setting-mountpoint')?.value ?? uiSettings.mountpoint).trim().toUpperCase()
  openRiskDialog({
    level: 'yellow',
    title: t('risk.mountStart.title'),
    body: t('risk.mountStart.body'),
    action: t('risk.mountStart.action'),
    risk: t('risk.mountStart.level'),
    onConfirm: () => void startMount(drive),
  })
}

async function startMount(drive: string) {
  if (!invoke) return
  uiSettings.mountpoint = drive || uiSettings.mountpoint
  await persistUiSettings()
  const status = await refreshWinfspStatus()
  if (status && status.installed === false) {
    confirmWinfspMissing()
    return
  }
  try {
    await invoke('mount_start', { dataDir: await repositoryRoot(), mountpoint: uiSettings.mountpoint })
    showNotice(t('notice.mountStarted', { drive: uiSettings.mountpoint }))
    await loadDesktopStatus()
  } catch (error) {
    showNotice(t('notice.mountFailed', { error: friendlyError(error) }))
  }
}

function confirmMountStop() {
  if (!invoke) return
  openRiskDialog({
    level: 'yellow',
    title: t('risk.mountStop.title'),
    body: t('risk.mountStop.body'),
    action: t('risk.mountStop.action'),
    risk: t('risk.mountStop.level'),
    onConfirm: () => void stopMount(),
  })
}

async function stopMount() {
  if (!invoke) return
  try {
    await invoke('mount_stop')
    showNotice(t('notice.mountStopped'))
    await loadDesktopStatus()
    await loadLocalCatalogue()
    await loadRemoteCatalogue()
  } catch (error) {
    showNotice(t('notice.unmountFailed', { error: friendlyError(error) }))
  }
}

async function exportRecoveryFlow() {
  if (!invoke || !saveFile) {
    showNotice(t('notice.actionUnavailable'))
    return
  }
  const output = await saveFile({ defaultPath: 'tele-drive-recovery.json' })
  if (!output) return
  openRiskDialog({
    level: 'yellow',
    title: t('risk.recoveryExport.title'),
    body: t('risk.recoveryExport.body'),
    action: t('risk.recoveryExport.action'),
    risk: t('risk.recoveryExport.level'),
    onConfirm: () => void doExportRecovery(output),
  })
}

async function exportSyncSnapshotFlow() {
  if (!invoke || !saveFile) return showNotice(t('settings.sync.snapshotDesktopOnly'))
  const output = await saveFile({ defaultPath: 'tele-drive-sync-snapshot.json' })
  if (!output) return
  try {
    const snapshot = await invoke<{ profiles?: unknown[]; events?: unknown[] }>('sync_snapshot_export', {
      dataDir: await repositoryRoot(),
      destination: output,
    })
    showNotice(t('settings.sync.snapshotExported', {
      profiles: snapshot.profiles?.length ?? 0,
      events: snapshot.events?.length ?? 0,
    }))
  } catch (error) {
    showNotice(errorMessage(String(error), t('error.operation')))
  }
}

async function importSyncSnapshotFlow() {
  if (!invoke || !openFiles) return showNotice(t('settings.sync.snapshotDesktopOnly'))
  const source = await openFiles({ multiple: false, directory: false })
  if (typeof source !== 'string') return
  const profile = syncProfiles[0]
  let localRoot: string | undefined
  if (profile) {
    const chooseRoot = window.confirm(t('settings.sync.snapshotLocalRootPrompt'))
    if (chooseRoot) {
      const selected = await openFiles({ multiple: false, directory: true, defaultPath: profile.local_root })
      if (typeof selected !== 'string') return
      localRoot = selected
    }
  }
  try {
    const imported = await invoke<{ profiles?: unknown[]; states?: unknown[]; tombstones?: unknown[] }>('sync_snapshot_import', {
      dataDir: await repositoryRoot(),
      source,
      localRoot,
    })
    showNotice(t('settings.sync.snapshotImported', {
      profiles: imported.profiles?.length ?? 0,
      states: imported.states?.length ?? 0,
      tombstones: imported.tombstones?.length ?? 0,
    }))
    await loadSyncProfiles()
  } catch (error) {
    showNotice(errorMessage(String(error), t('error.operation')))
  }
}

async function checkBackupCoverageFlow() {
  if (!invoke) {
    showNotice(t('notice.actionUnavailable'))
    return
  }
  try {
    const coverage = await invoke<{
      local_files?: number
      local_bytes?: number
      remote_references?: number
      remote_covered?: number
      remote_only?: number
      coverage_basis_points?: number
    }>('content_backup_coverage', { dataDir: await repositoryRoot() })
    const percent = Math.round((coverage.coverage_basis_points ?? 0) / 100)
    showNotice(t('settings.recovery.backupCoverageResult', {
      files: coverage.local_files ?? 0,
      bytes: formatBytes(coverage.local_bytes ?? 0),
      remote: coverage.remote_references ?? 0,
      covered: coverage.remote_covered ?? 0,
      only: coverage.remote_only ?? 0,
      percent,
    }))
  } catch (error) {
    showNotice(t('settings.recovery.backupCoverageFailed', { error: friendlyError(error) }))
  }
}

async function exportBackupFlow() {
  if (!invoke || !saveFile) {
    showNotice(t('notice.actionUnavailable'))
    return
  }
  const output = await saveFile({ defaultPath: 'tele-drive-content-backup' })
  if (!output) return
  openRiskDialog({
    level: 'yellow',
    title: t('risk.backupExport.title'),
    body: t('risk.backupExport.body'),
    action: t('risk.backupExport.action'),
    risk: t('risk.backupExport.level'),
    onConfirm: () => void doExportBackup(output),
  })
}

async function doExportBackup(output: string) {
  if (!invoke) return
  try {
    const report = await invoke<{
      files?: number
      bytes?: number
      remote_only_references?: number
      total_remote_references?: number
    }>('content_backup_export', { dataDir: await repositoryRoot(), destination: output })
    showNotice(t('settings.recovery.backupExported', {
      files: report.files ?? 0,
      bytes: formatBytes(report.bytes ?? 0),
      only: report.remote_only_references ?? 0,
      remote: report.total_remote_references ?? 0,
    }))
  } catch (error) {
    showNotice(t('settings.recovery.backupExportFailed', { error: friendlyError(error) }))
  }
}

function pullSyncSnapshotFlow() {
  if (!invoke) {
    showNotice(t('notice.actionUnavailable'))
    return
  }
  openRiskDialog({
    level: 'yellow',
    title: t('risk.syncSnapshotPull.title'),
    body: t('risk.syncSnapshotPull.body'),
    action: t('risk.syncSnapshotPull.action'),
    risk: t('risk.syncSnapshotPull.level'),
    onConfirm: () => void doPullSyncSnapshot(),
  })
}

async function doPullSyncSnapshot() {
  if (!invoke) return
  try {
    const report = await invoke<{
      status?: string
      discovery?: { message_id?: string }
      snapshot?: { profiles?: unknown[]; events?: unknown[] }
    }>('sync_snapshot_pull', { dataDir: await repositoryRoot() })
    showNotice(t('settings.sync.snapshotPulled', {
      profiles: report.snapshot?.profiles?.length ?? 0,
      events: report.snapshot?.events?.length ?? 0,
    }))
    await loadSyncProfiles()
  } catch (error) {
    showNotice(errorMessage(String(error), t('error.operation')))
  }
}

async function exportDiagnosticsFlow() {
  if (!invoke || !saveFile) {
    showNotice(t('notice.actionUnavailable'))
    return
  }
  const output = await saveFile({ defaultPath: 'tele-drive-diagnostics.json' })
  if (!output) return
  openRiskDialog({
    level: 'yellow',
    title: t('risk.diagnosticsExport.title'),
    body: t('risk.diagnosticsExport.body'),
    action: t('risk.diagnosticsExport.action'),
    risk: t('risk.diagnosticsExport.level'),
    onConfirm: () => void doExportDiagnostics(output),
  })
}

type ActivityLogEntry = {
  time: number
  level: string
  action: string
  outcome: string
  code?: string | null
}

async function openActivityLogDialog() {
  const dialog = document.querySelector<HTMLDialogElement>('#activity-log-dialog')
  if (!dialog) return
  const list = dialog.querySelector<HTMLElement>('[data-activity-log-list]')
  if (list) list.innerHTML = `<p class="space-empty">${escapeHtml(t('common.loading'))}</p>`
  dialog.showModal()
  if (!invoke) {
    if (list) list.innerHTML = `<p class="space-empty">${escapeHtml(t('settings.logs.unavailable'))}</p>`
    return
  }
  try {
    const report = await invoke<{ entries: ActivityLogEntry[] }>('activity_log_tail', {
      dataDir: await repositoryRoot(),
      limit: 100,
    })
    if (!list) return
    const entries = report.entries ?? []
    if (entries.length === 0) {
      list.innerHTML = `<p class="space-empty">${escapeHtml(t('settings.logs.empty'))}</p>`
      return
    }
    list.innerHTML = entries
      .slice()
      .reverse()
      .map((entry) => {
        const time = new Date(entry.time * 1000).toLocaleString(currentLocale)
        const detail = `${time} · ${entry.level} · ${entry.action} · ${entry.outcome}${entry.code ? ` · ${entry.code}` : ''}`
        return `<div class="trash-item"><div><strong>${escapeHtml(entry.action)}</strong><span>${escapeHtml(detail)}</span></div></div>`
      })
      .join('')
  } catch (error) {
    if (list) list.innerHTML = `<p class="space-empty">${escapeHtml(friendlyError(error))}</p>`
  }
}

async function doExportDiagnostics(output: string) {
  if (!invoke) return
  try {
    await invoke('diagnostics_export', { dataDir: await repositoryRoot(), destination: output })
    showNotice(t('settings.diagnostics.exported'))
  } catch (error) {
    showNotice(errorMessage(String(error), t('error.operation')))
  }
}

function readUpdateSourceInputs() {
  uiSettings.update_manifest = document.querySelector<HTMLInputElement>('#setting-update-manifest')?.value.trim() ?? ''
  uiSettings.update_public_key = document.querySelector<HTMLInputElement>('#setting-update-public-key')?.value.trim() ?? ''
}

async function saveUpdateSource() {
  readUpdateSourceInputs()
  await persistUiSettings()
  showNotice(t('settings.update.saved'))
}

type UpdateCheckReport = {
  status: 'update_available' | 'up_to_date' | 'downgrade' | string
  update_available: boolean
  signature_valid: boolean
  current_version: string
  version: string
  channel: string
  notes?: string
  artifacts_verified?: number | null
}

async function checkUpdate(silent = false) {
  const resultLabel = document.querySelector<HTMLElement>('[data-update-result]')
  if (!invoke) {
    if (!silent) showNotice(t('notice.actionUnavailable'))
    return
  }
  readUpdateSourceInputs()
  if (!uiSettings.update_manifest || !uiSettings.update_public_key) {
    if (!silent) {
      const text = t('settings.update.missing')
      if (resultLabel) resultLabel.textContent = text
      showNotice(text)
    }
    return
  }
  if (!silent) {
    await persistUiSettings()
    if (resultLabel) resultLabel.textContent = t('common.loading')
  }
  try {
    const report = await invoke<UpdateCheckReport>('update_check', {
      manifest: uiSettings.update_manifest,
      publicKey: uiSettings.update_public_key,
      artifactDir: null,
    })
    const text = report.update_available
      ? t('settings.update.available', { version: report.version, current: report.current_version, channel: report.channel })
      : report.status === 'up_to_date'
        ? t('settings.update.upToDate', { version: report.version })
        : t('settings.update.downgrade', { version: report.version, current: report.current_version })
    if (resultLabel) resultLabel.textContent = text
    if (!silent || report.update_available) showNotice(text)
  } catch (error) {
    const text = t('settings.update.failed', { error: friendlyError(error) })
    if (resultLabel) resultLabel.textContent = text
    if (!silent) showNotice(text)
  }
}

type UpdateFetchReport = {
  status: 'downloaded' | 'already_present' | 'up_to_date' | string
  version?: string
  resumed_from?: number
  downloaded_bytes?: number
  size?: number
}

async function fetchUpdate() {
  if (!invoke) {
    showNotice(t('notice.actionUnavailable'))
    return
  }
  readUpdateSourceInputs()
  const resultLabel = document.querySelector<HTMLElement>('[data-update-result]')
  if (!uiSettings.update_manifest || !uiSettings.update_public_key) {
    const text = t('settings.update.missing')
    if (resultLabel) resultLabel.textContent = text
    showNotice(text)
    return
  }
  await persistUiSettings()
  if (resultLabel) resultLabel.textContent = t('settings.update.fetching')
  try {
    const report = await invoke<UpdateFetchReport>('update_fetch', {
      manifest: uiSettings.update_manifest,
      publicKey: uiSettings.update_public_key,
    })
    const version = report.version ?? ''
    const size = formatBytes(report.size ?? 0)
    const resumed = report.resumed_from ?? 0
    const text = report.status === 'up_to_date'
      ? t('settings.update.upToDate', { version })
      : report.status === 'already_present'
        ? t('settings.update.alreadyPresent', { version })
        : report.status === 'downloaded' && resumed > 0
          ? t('settings.update.resumed', { version, resumed: formatBytes(resumed), size })
          : t('settings.update.downloaded', { version, size })
    if (resultLabel) resultLabel.textContent = text
    showNotice(text)
  } catch (error) {
    const text = t('settings.update.fetchFailed', { error: friendlyError(error) })
    if (resultLabel) resultLabel.textContent = text
    showNotice(text)
  }
}

function confirmUpdateInstall() {
  if (!invoke) {
    showNotice(t('notice.actionUnavailable'))
    return
  }
  readUpdateSourceInputs()
  if (!uiSettings.update_manifest || !uiSettings.update_public_key) {
    showNotice(t('settings.update.missing'))
    return
  }
  openRiskDialog({
    level: 'yellow',
    title: t('risk.updateInstall.title'),
    body: t('risk.updateInstall.body'),
    action: t('risk.updateInstall.action'),
    risk: t('risk.updateInstall.level'),
    onConfirm: () => void installUpdate(),
  })
}

async function installUpdate() {
  if (!invoke) return
  const resultLabel = document.querySelector<HTMLElement>('[data-update-result]')
  await persistUiSettings()
  if (resultLabel) resultLabel.textContent = t('settings.update.installing')
  try {
    const report = await invoke<{ launched?: boolean; status?: string; version?: string }>('update_install', {
      manifest: uiSettings.update_manifest,
      publicKey: uiSettings.update_public_key,
      silent: true,
    })
    const text = report.launched
      ? t('settings.update.installedLaunching', { version: report.version ?? '' })
      : report.status === 'up_to_date'
        ? t('settings.update.upToDate', { version: report.version ?? '' })
        : t('settings.update.downloadedNotLaunched', { version: report.version ?? '' })
    if (resultLabel) resultLabel.textContent = text
    showNotice(text)
  } catch (error) {
    const text = t('settings.update.failed', { error: friendlyError(error) })
    if (resultLabel) resultLabel.textContent = text
    showNotice(text)
  }
}

async function doExportRecovery(output: string) {
  if (!invoke) return
  try {
    const report = await invoke<{ package?: { files?: number }; catalogue?: { directories?: number } }>('recovery_export', {
      dataDir: await repositoryRoot(),
      output,
    })
    showNotice(t('notice.recoveryExported', {
      files: report.package?.files ?? 0,
      dirs: report.catalogue?.directories ?? 0,
    }))
  } catch (error) {
    showNotice(t('notice.recoveryExportFailed', { error: friendlyError(error) }))
  }
}

async function inspectRecoveryFlow() {
  if (!invoke || !openFiles) {
    showNotice(t('notice.actionUnavailable'))
    return
  }
  const selected = await openFiles({ multiple: false })
  if (!selected) return
  const path = Array.isArray(selected) ? selected[0] : selected
  try {
    const pkg = await invoke<{ files?: unknown[]; directories?: unknown[] }>('recovery_inspect', { path })
    showNotice(t('settings.recovery.inspected', {
      files: pkg.files?.length ?? 0,
      dirs: pkg.directories?.length ?? 0,
    }))
  } catch (error) {
    showNotice(t('settings.recovery.inspectFailed', { error: friendlyError(error) }))
  }
}

async function restoreRecoveryFlow() {
  if (!invoke || !openFiles) {
    showNotice(t('notice.actionUnavailable'))
    return
  }
  const selected = await openFiles({ multiple: false })
  if (!selected) return
  const packagePath = Array.isArray(selected) ? selected[0] : selected
  const directory = await openFiles({ directory: true, multiple: false })
  if (!directory) return
  const destination = Array.isArray(directory) ? directory[0] : directory
  if (!packagePath || !destination) {
    showNotice(t('notice.recoveryPackageMissing'))
    return
  }
  if (isMounted()) {
    showNotice(t('notice.mountBlocksWrites'))
    return
  }
  openRiskDialog({
    level: 'yellow',
    title: t('risk.recoveryRestore.title'),
    body: t('risk.recoveryRestore.body'),
    action: t('risk.recoveryRestore.action'),
    risk: t('risk.recoveryRestore.level'),
    onConfirm: () => void doRestoreRecovery(packagePath, destination),
  })
}

async function doRestoreRecovery(packagePath: string, destination: string) {
  if (!invoke) return
  if (!desktopStatus.session?.credentials_loaded) {
    showNotice(t('login.requiredForAction'))
    openLoginDialog()
    return
  }
  try {
    await invoke('remote_restore_start', { dataDir: await repositoryRoot(), package: packagePath, destination })
    showNotice(t('notice.recoveryRestoreQueued'))
    await loadJobs()
  } catch (error) {
    showNotice(t('notice.remoteActionFailed', { error: friendlyError(error) }))
  }
}

async function runAdminCheck() {
  if (!invoke) {
    showNotice(t('notice.actionUnavailable'))
    return
  }
  const value = document.querySelector<HTMLInputElement>('#admin-user-id')?.value.trim() ?? ''
  if (!/^\d+$/.test(value) || Number(value) <= 0) {
    showNotice(t('settings.admin.invalid'))
    return
  }
  const output = document.querySelector<HTMLElement>('[data-admin-result]')
  try {
    const report = await invoke<{
      role?: string
      is_member?: boolean
      can_manage_space?: boolean
      current_user_role?: string
      is_forum?: boolean
      message_auto_delete_time?: number
    }>('admin_check', { dataDir: await repositoryRoot(), userId: Number(value) })
    const yes = t('settings.admin.yes')
    const no = t('settings.admin.no')
    const text = `${t('settings.admin.result', {
      role: report.role ?? 'unknown',
      member: report.is_member ? yes : no,
      manage: report.can_manage_space ? yes : no,
    })} · ${t('settings.admin.details', {
      role: report.current_user_role ?? '—',
      forum: report.is_forum ? yes : no,
      autoDelete: report.message_auto_delete_time ?? '—',
    })}`
    if (output) output.textContent = text
    showNotice(t('notice.adminChecked'))
  } catch (error) {
    const text = t('notice.adminFailed', { error: friendlyError(error) })
    if (output) output.textContent = text
    showNotice(text)
  }
}

// ---------------------------------------------------------------------------
// Settings dialog helpers
// ---------------------------------------------------------------------------

function applySettingsValues() {
  const dialog = document.querySelector<HTMLDialogElement>('#settings-dialog')
  if (!dialog) return
  const session = desktopStatus.session ?? {}
  setText('[data-setting-session]', session.credentials_loaded ? t('settings.session.ready', { id: session.user_id ?? '—' }) : t('settings.session.missing'))
  const loginButton = dialog.querySelector<HTMLElement>('[data-settings-login-label]')
  if (loginButton) loginButton.textContent = session.credentials_loaded ? t('settings.session.relogin') : t('settings.session.login')
  setText('[data-setting-mount]', desktopStatus.mount?.mounted ? t('settings.mount.mounted', { drive: desktopStatus.mount.mountpoint ?? '' }) : t('settings.mount.unmounted'))
  setText('[data-setting-space]', spaceStatusLabel())
  const language = dialog.querySelector<HTMLSelectElement>('#setting-language')
  if (language) language.value = uiSettings.locale
  const theme = dialog.querySelector<HTMLSelectElement>('#setting-theme')
  if (theme) theme.value = uiSettings.theme
  const tray = dialog.querySelector<HTMLInputElement>('#setting-close-to-tray')
  if (tray) tray.checked = uiSettings.close_to_tray
  const autoStart = dialog.querySelector<HTMLInputElement>('#setting-auto-start')
  if (autoStart) autoStart.checked = uiSettings.auto_start
  const autoMount = dialog.querySelector<HTMLInputElement>('#setting-auto-mount')
  if (autoMount) autoMount.checked = uiSettings.auto_mount
  const uploadMode = dialog.querySelector<HTMLSelectElement>('#setting-upload-mode')
  if (uploadMode) uploadMode.value = desktopStatus.cache_policy?.upload_mode ?? 'staged'
  const mountpoint = dialog.querySelector<HTMLInputElement>('#setting-mountpoint')
  if (mountpoint && document.activeElement !== mountpoint) mountpoint.value = uiSettings.mountpoint
  const updateManifest = dialog.querySelector<HTMLInputElement>('#setting-update-manifest')
  if (updateManifest && document.activeElement !== updateManifest) updateManifest.value = uiSettings.update_manifest
  const updatePublicKey = dialog.querySelector<HTMLInputElement>('#setting-update-public-key')
  if (updatePublicKey && document.activeElement !== updatePublicKey) updatePublicKey.value = uiSettings.update_public_key
  const mountStart = dialog.querySelector<HTMLButtonElement>('[data-settings-action="mount-start"]')
  const mountStop = dialog.querySelector<HTMLButtonElement>('[data-settings-action="mount-stop"]')
  if (mountStart) mountStart.disabled = isMounted()
  if (mountStop) mountStop.disabled = !isMounted()
  applyWinfspStatus()
}

function applyNetworkForm() {
  const dialog = document.querySelector<HTMLDialogElement>('#settings-dialog')
  if (!dialog || !desktopStatus.network) return
  const network = desktopStatus.network
  const mode = dialog.querySelector<HTMLSelectElement>('#proxy-mode')
  const server = dialog.querySelector<HTMLInputElement>('#proxy-server')
  const port = dialog.querySelector<HTMLInputElement>('#proxy-port')
  if (mode) mode.value = network.mode === 'socks5' || network.mode === 'http' ? network.mode : 'direct'
  if (server) server.value = network.server ?? ''
  if (port) port.value = network.port ? String(network.port) : ''
  toggleProxyFields()
}

function toggleProxyFields() {
  const mode = document.querySelector<HTMLSelectElement>('#proxy-mode')?.value ?? 'direct'
  document.querySelectorAll<HTMLElement>('[data-proxy-field]').forEach((field) => {
    field.hidden = mode === 'direct'
  })
}

async function createDirectory(name: string) {
  const trimmed = name.trim().replace(/^\/+/, '')
  if (!trimmed || /[\\/:*?"<>|]/.test(trimmed)) {
    showNotice(t('notice.folderInvalid'))
    return
  }
  if (!invoke) {
    showNotice(t('notice.previewNoFolder', { name: trimmed }))
    return
  }
  if (isMounted()) {
    showNotice(t('notice.mountBlocksWrites'))
    return
  }
  try {
    await invoke('create_directory', { dataDir: await repositoryRoot(), path: `${currentPath === '/' ? '' : currentPath}/${trimmed}` })
    showNotice(t('notice.folderCreated', { name: trimmed }))
    await loadLocalCatalogue()
  } catch (error) {
    showNotice(t('notice.folderFailed', { error: friendlyError(error) }))
  }
}

async function saveProxySettings() {
  const mode = document.querySelector<HTMLSelectElement>('#proxy-mode')?.value ?? 'direct'
  const server = document.querySelector<HTMLInputElement>('#proxy-server')?.value.trim() ?? ''
  const portValue = document.querySelector<HTMLInputElement>('#proxy-port')?.value ?? ''
  const port = portValue ? Number(portValue) : undefined
  if (!invoke) {
    showNotice(t('notice.previewNoProxy'))
    return
  }
  try {
    await invoke('save_network_config', {
      dataDir: await repositoryRoot(),
      mode,
      server: mode === 'direct' ? undefined : server,
      port: mode === 'direct' ? undefined : port,
    })
    showNotice(t('notice.proxySaved'))
    await loadDesktopStatus()
    applyNetworkForm()
  } catch (error) {
    showNotice(t('notice.proxyFailed', { error: friendlyError(error) }))
  }
}

async function checkNetwork() {
  const label = document.querySelector<HTMLElement>('[data-setting-proxy-check]')
  if (!label) return
  if (!invoke) {
    label.textContent = t('notice.previewNoCheck')
    return
  }
  label.textContent = t('settings.proxy.checking')
  try {
    const report = await invoke<{ status?: string; address?: string; elapsed_ms?: number; stage?: string }>('check_network', { dataDir: await repositoryRoot() })
    const text = report.status === 'reachable'
      ? t('settings.proxy.reachable', { address: report.address ?? '', ms: report.elapsed_ms ?? 0 })
      : report.status === 'not_applicable'
        ? t('settings.proxy.notApplicable')
        : report.status === 'invalid_configuration'
          ? t('settings.proxy.invalidConfig')
          : report.status === 'timeout'
            ? t('settings.proxy.timeout', { stage: report.stage === 'dns' ? t('settings.proxy.dns') : t('settings.proxy.connect') })
            : report.status === 'dns_failed'
              ? t('settings.proxy.dnsFailed')
              : t('settings.proxy.unreachable', { ms: report.elapsed_ms ?? 0 })
    label.textContent = text
  } catch (error) {
    label.textContent = t('settings.proxy.checkFailed', { error: friendlyError(error) })
  }
}

async function clearDownloadCache() {
  if (!invoke) {
    showNotice(t('notice.previewNoCache'))
    return
  }
  if (isMounted()) {
    showNotice(t('notice.mountBlocksWrites'))
    return
  }
  try {
    const result = await invoke<{ removed_bytes: number; busy_workspaces: number }>('clear_download_cache', { dataDir: await repositoryRoot() })
    showNotice(t('notice.cacheCleared', {
      bytes: formatBytes(result.removed_bytes),
      busy: result.busy_workspaces > 0 ? t('notice.cacheBusy', { count: result.busy_workspaces }) : '',
    }))
    await loadDesktopStatus()
  } catch (error) {
    showNotice(t('notice.cacheFailed', { error: friendlyError(error) }))
  }
}

async function enqueueSelectedFiles(files: File[]) {
  if (!invoke) return
  for (const file of files) {
    const source = (file as File & { path?: string }).path
    if (!source) continue
    await enqueueSelectedPaths([source], file.name)
  }
}

async function enqueueSelectedPaths(paths: string[], fallbackName?: string) {
  if (!invoke) return
  if (isMounted()) {
    showNotice(t('notice.mountBlocksWrites'))
    return
  }
  let queued = 0
  for (const source of paths) {
    const name = fallbackName ?? source.split(/[\\/]/).pop() ?? source
    try {
      await invoke<LocalTask>('enqueue_file', { dataDir: await repositoryRoot(), source, path: `${currentPath === '/' ? '' : currentPath}/${name}` })
      queued += 1
    } catch (error) {
      showNotice(t('notice.queueLocalFailed', { name, error: friendlyError(error) }))
    }
  }
  if (queued > 0) showNotice(t('notice.queuedLocal', { count: queued }))
  await loadLocalCatalogue()
  applyDirectoryFilter()
}

// ---------------------------------------------------------------------------
// Language switching
// ---------------------------------------------------------------------------

async function changeLanguage(value: string) {
  if (!['auto', 'zh-CN', 'en'].includes(value)) return
  if (value === uiSettings.locale) return
  uiSettings.locale = value as UiSettings['locale']
  currentLocale = resolveLocale(uiSettings.locale)
  setLocale(currentLocale)
  await persistUiSettings()
  rerender()
  showNotice(t('notice.languageChanged'))
}

function rerender() {
  applyDocumentLocale()
  applyTheme()
  render()
  bindInteractions()
  void refreshAll()
}

// ---------------------------------------------------------------------------
// Dialogs and shell
// ---------------------------------------------------------------------------

function render() {
  document.querySelectorAll('dialog').forEach((dialog) => dialog.remove())
  document.querySelector<HTMLDivElement>('#app')!.innerHTML = `
    <div class="app-shell">
      <header class="topbar">
        <a class="brand" href="#" aria-label="${escapeHtml(t('topbar.home'))}"><span class="brand-mark" aria-hidden="true">${icon('brand')}</span><span>Tele-Drive</span></a>
        <button class="space-switcher" type="button" aria-label="${escapeHtml(t('topbar.switchSpace'))}"><span data-space-label>${escapeHtml(t('topbar.mySpace'))}</span> ${icon('chevron')}</button>
        <label class="search-box"><span class="sr-only">${escapeHtml(t('topbar.search'))}</span>${icon('search')}<input id="file-search" type="search" placeholder="${escapeHtml(t('topbar.searchPlaceholder'))}" /><kbd class="search-shortcut" aria-hidden="true">Ctrl K</kbd></label>
        <div class="topbar-spacer"></div>
        <span class="mount-chip" data-mount-chip hidden></span>
        <button class="button secondary login-trigger" type="button" data-open-login hidden>${escapeHtml(t('topbar.login'))}</button>
        <div class="connection" data-connection><span class="connection-dot"></span><span data-connection-label>${escapeHtml(t('connection.unconfirmed'))}</span></div>
        <button class="avatar" type="button" aria-label="${escapeHtml(t('topbar.accountMenu'))}">T</button>
      </header>
      <div class="workspace">
        <aside class="sidebar" aria-label="${escapeHtml(t('nav.primary'))}">
          <nav class="primary-nav">
            <a class="nav-item active" href="#files" aria-current="page">${icon('files')}<span>${escapeHtml(t('nav.files'))}</span></a>
            <a class="nav-item" href="#recent">${icon('clock')}<span>${escapeHtml(t('nav.recent'))}</span></a>
            <a class="nav-item" href="#transfers">${icon('transfer')}<span>${escapeHtml(t('nav.transfers'))}</span><span class="nav-count" id="nav-task-count">0</span></a>
            <a class="nav-item" href="#shared">${icon('users')}<span>${escapeHtml(t('nav.shared'))}</span></a>
          </nav>
          <nav class="secondary-nav" aria-label="${escapeHtml(t('nav.secondary'))}"><a class="nav-item" href="#settings">${icon('settings')}<span>${escapeHtml(t('nav.settings'))}</span></a></nav>
          <div class="storage-summary"><div class="storage-heading"><span>${escapeHtml(t('settings.cache.title'))}</span><strong data-storage-value>—</strong></div><div class="storage-track"><span data-storage-bar style="width:0%"></span></div><p data-storage-note>${escapeHtml(t('common.loading'))}</p></div>
        </aside>
        <main class="main-content" id="main-content">
          <section class="account-banner dependency-banner" data-dependency-banner hidden aria-labelledby="dependency-banner-heading">
            <div class="dependency-banner-copy">
              <strong id="dependency-banner-heading" data-dependency-banner-title></strong>
              <ul data-dependency-items aria-live="polite"></ul>
            </div>
            <button class="icon-button" type="button" data-dependency-dismiss aria-label="${escapeHtml(t('dependencies.dismiss'))}">${icon('close')}</button>
          </section>
          <section class="account-banner" data-account-banner hidden>
            <div><strong data-account-banner-title></strong><p data-account-banner-body></p></div>
            <div class="account-banner-actions"><button class="button secondary" type="button" data-account-export>${escapeHtml(t('banner.export'))}</button><button class="icon-button" type="button" data-account-dismiss aria-label="${escapeHtml(t('banner.dismiss'))}">${icon('close')}</button></div>
          </section>
          <div class="breadcrumb" aria-label="${escapeHtml(t('breadcrumb.aria'))}" data-breadcrumb></div>
          <div class="page-heading"><div><h1 data-page-title>${escapeHtml(t('breadcrumb.localRoot'))}</h1><p data-page-summary>${escapeHtml(t('common.loading'))}</p></div><div class="heading-actions"><button class="button secondary" type="button" id="new-folder-button">${icon('folder')}${escapeHtml(t('actions.newFolder'))}</button><button class="button primary" type="button" id="upload-button">${icon('upload')}<span data-upload-label>${escapeHtml(t('actions.uploadLocal'))}</span></button><button class="button secondary" type="button" id="refresh-remote-button" hidden>${icon('transfer')}${escapeHtml(t('actions.refreshRemote'))}</button><input id="file-picker" class="sr-only" type="file" multiple /></div></div>
          <section class="browser-panel" aria-labelledby="file-list-heading">
            <div class="toolbar"><div class="selection-label"><input type="checkbox" id="select-all" aria-label="${escapeHtml(t('table.selectAll'))}" /> <span id="selection-count">${escapeHtml(t('table.selected', { count: 0 }))}</span></div><div class="toolbar-actions"><button class="toolbar-button" type="button" id="sort-name">${escapeHtml(t('table.sortName'))} ${icon('chevron')}</button><button class="toolbar-icon active" type="button" aria-label="${escapeHtml(t('table.listView'))}">${icon('list')}</button><button class="toolbar-icon" type="button" aria-label="${escapeHtml(t('table.gridView'))}">${icon('grid')}</button></div></div>
            <div class="table-wrapper" tabindex="0" role="region" aria-labelledby="file-list-heading"><h2 id="file-list-heading" class="sr-only">${escapeHtml(t('table.caption'))}</h2><table><caption class="sr-only">${escapeHtml(t('table.caption'))}</caption><colgroup><col class="col-name" /><col class="col-modified" /><col class="col-size" /><col class="col-status" /><col class="col-action" /></colgroup><thead><tr><th scope="col">${escapeHtml(t('table.name'))}</th><th scope="col">${escapeHtml(t('table.modified'))}</th><th scope="col" class="numeric">${escapeHtml(t('table.size'))}</th><th scope="col">${escapeHtml(t('table.status'))}</th><th scope="col"><span class="sr-only">${escapeHtml(t('table.actions'))}</span></th></tr></thead><tbody>${renderRows()}</tbody></table></div>
          </section>
        </main>
        <aside class="transfer-drawer" aria-labelledby="transfer-heading"><div class="drawer-heading"><div><h2 id="transfer-heading" tabindex="-1">${escapeHtml(t('transfers.title'))}</h2><p id="transfer-count">${escapeHtml(t('transfers.loading'))}</p></div><button class="icon-button" id="close-transfers" aria-label="${escapeHtml(t('transfers.close'))}">${icon('close')}</button></div><div class="transfer-body"><p class="drawer-empty">${escapeHtml(t('transfers.loading'))}</p></div></aside>
        <div id="notice" class="notice" role="status" aria-live="polite"></div>
      </div>
    </div>`

  const riskDialog = document.createElement('dialog')
  riskDialog.id = 'risk-dialog'
  riskDialog.className = 'risk-dialog risk-green'
  riskDialog.innerHTML = `<form method="dialog" class="risk-dialog-card"><div class="risk-dialog-heading"><span class="risk-badge" data-risk-badge></span><button class="icon-button" type="button" data-risk-close aria-label="${escapeHtml(t('risk.close'))}">${icon('close')}</button></div><h2 data-risk-title></h2><p data-risk-body></p><label class="risk-input" data-risk-input-wrap hidden><span data-risk-input-label></span><input data-risk-input autocomplete="off" spellcheck="false" /></label><p class="risk-level" data-risk-level></p><label class="risk-ack" data-risk-ack-wrap hidden><input type="checkbox" data-risk-ack /><span data-risk-ack-text>${escapeHtml(t('risk.ack'))}</span></label><div class="risk-dialog-actions"><button class="button secondary" type="button" data-risk-cancel>${escapeHtml(t('common.back'))}</button><button class="button danger" value="confirm" data-risk-confirm>${escapeHtml(t('common.continue'))}</button></div></form>`
  const riskInput = riskDialog.querySelector<HTMLInputElement>('[data-risk-input]')!
  const riskAck = riskDialog.querySelector<HTMLInputElement>('[data-risk-ack]')!
  const riskConfirm = riskDialog.querySelector<HTMLButtonElement>('[data-risk-confirm]')!
  const ackWrap = riskDialog.querySelector<HTMLElement>('[data-risk-ack-wrap]')
  const syncConfirmState = () => {
    riskConfirm.disabled = (riskInput.required && riskInput.value.trim().length === 0) || (ackWrap !== null && !ackWrap.hidden && !riskAck.checked)
  }
  riskInput.addEventListener('input', syncConfirmState)
  riskAck.addEventListener('change', syncConfirmState)
  riskDialog.querySelector<HTMLButtonElement>('[data-risk-close]')?.addEventListener('click', () => riskDialog.close('cancel'))
  riskDialog.querySelector<HTMLButtonElement>('[data-risk-cancel]')?.addEventListener('click', () => riskDialog.close('cancel'))
  riskDialog.addEventListener('close', () => {
    const action = pendingRiskAction
    const value = riskInput.value.trim()
    pendingRiskAction = undefined
    if (riskDialog.returnValue === 'confirm') action?.(value)
  })
  document.body.append(riskDialog)

  const spaceDialog = document.createElement('dialog')
  spaceDialog.id = 'space-dialog'
  spaceDialog.className = 'settings-dialog'
  spaceDialog.innerHTML = `<form method="dialog" class="settings-card"><div class="settings-heading"><div><span class="eyebrow">${escapeHtml(t('space.eyebrow'))}</span><h2>${escapeHtml(t('space.title'))}</h2></div><button class="icon-button" value="cancel" aria-label="${escapeHtml(t('common.close'))}">${icon('close')}</button></div><div class="settings-section"><p class="settings-hint" data-space-status></p><div class="space-list" data-space-list></div><p class="settings-hint">${escapeHtml(t('space.hint'))}</p></div><div class="settings-footer space-footer"><button class="button secondary" type="button" data-space-refresh>${escapeHtml(t('space.refresh'))}</button><button class="button secondary" type="button" data-space-topic>${escapeHtml(t('space.newTopic'))}</button><button class="button secondary" type="button" data-space-new>${escapeHtml(t('space.new'))}</button><button class="button secondary" value="cancel">${escapeHtml(t('common.close'))}</button></div></form>`
  spaceDialog.querySelector<HTMLButtonElement>('[data-space-new]')?.addEventListener('click', () => {
    spaceDialog.close()
    confirmCreateSpace()
  })
  spaceDialog.querySelector<HTMLButtonElement>('[data-space-topic]')?.addEventListener('click', () => {
    spaceDialog.close()
    confirmCreateTopic()
  })
  spaceDialog.querySelector<HTMLButtonElement>('[data-space-refresh]')?.addEventListener('click', () => {
    spaceDialog.close()
    void refreshRemote()
  })
  document.body.append(spaceDialog)

  const settings = document.createElement('dialog')
  settings.id = 'settings-dialog'
  settings.className = 'settings-dialog'
  settings.innerHTML = `<form method="dialog" class="settings-card settings-shell">
    <div class="settings-heading"><div><span class="eyebrow">Tele-Drive</span><h2>${escapeHtml(t('settings.title'))}</h2></div><button class="icon-button" value="cancel" aria-label="${escapeHtml(t('settings.close'))}">${icon('close')}</button></div>
    <div class="settings-layout">
      <nav class="settings-nav" aria-label="${escapeHtml(t('settings.title'))}">
        <button class="settings-nav-item is-active" type="button" data-settings-jump="settings-connection">${escapeHtml(t('settings.nav.connection'))}</button>
        <button class="settings-nav-item" type="button" data-settings-jump="settings-imports">${escapeHtml(t('settings.nav.sync'))}</button>
        <button class="settings-nav-item" type="button" data-settings-jump="settings-cache">${escapeHtml(t('settings.nav.storage'))}</button>
        <button class="settings-nav-item" type="button" data-settings-jump="settings-update">${escapeHtml(t('settings.nav.update'))}</button>
        <button class="settings-nav-item" type="button" data-settings-jump="settings-appearance">${escapeHtml(t('settings.nav.appearance'))}</button>
        <button class="settings-nav-item" type="button" data-settings-jump="settings-dependencies">${escapeHtml(t('settings.nav.dependencies'))}</button>
        <button class="settings-nav-item" type="button" data-settings-jump="settings-recovery">${escapeHtml(t('settings.nav.recovery'))}</button>
      </nav>
      <div class="settings-content">
    <div class="settings-section" id="settings-connection">
      <h3>${escapeHtml(t('settings.section.connection'))}</h3>
      <div class="setting-row"><div><strong>${escapeHtml(t('settings.session.title'))}</strong><span>${escapeHtml(t('settings.session.sub'))}</span></div><span class="setting-value" data-setting-account>${escapeHtml(t('account.unknown'))}</span></div>
      <div class="setting-row"><div><strong>${escapeHtml(t('settings.session.label'))}</strong><span data-setting-session>${escapeHtml(t('settings.session.missing'))}</span></div><button class="setting-button inline" type="button" data-settings-action="login"><span data-settings-login-label>${escapeHtml(t('settings.session.login'))}</span></button></div>
      <div class="proxy-grid">
        <label class="proxy-field"><span>${escapeHtml(t('settings.proxy.mode'))}</span><select id="proxy-mode"><option value="direct">${escapeHtml(t('settings.proxy.direct'))}</option><option value="socks5">${escapeHtml(t('settings.proxy.socks5'))}</option><option value="http">${escapeHtml(t('settings.proxy.http'))}</option></select></label>
        <label class="proxy-field" data-proxy-field><span>${escapeHtml(t('settings.proxy.server'))}</span><input id="proxy-server" placeholder="127.0.0.1" autocomplete="off" spellcheck="false" /></label>
        <label class="proxy-field" data-proxy-field><span>${escapeHtml(t('settings.proxy.port'))}</span><input id="proxy-port" type="number" min="1" max="65535" placeholder="10808" /></label>
      </div>
      <p class="settings-hint" data-setting-proxy>${escapeHtml(t('settings.proxy.none'))}</p>
      <p class="settings-hint">${escapeHtml(t('settings.proxy.credentialsHint'))}</p>
      <div class="settings-inline"><button class="setting-button" type="button" data-settings-action="proxy-save">${escapeHtml(t('settings.proxy.save'))}<span>${escapeHtml(t('settings.proxy.saveSub'))}</span></button><button class="setting-button" type="button" data-settings-action="proxy-check">${escapeHtml(t('settings.proxy.check'))}<span data-setting-proxy-check>${escapeHtml(t('settings.proxy.checkSub'))}</span></button></div>
    </div>
    <div class="settings-section">
      <h3>${escapeHtml(t('settings.section.space'))}</h3>
      <p class="settings-hint" data-setting-space>${escapeHtml(t('space.status.none'))}</p>
      <div class="settings-inline">
        <button class="setting-button" type="button" data-settings-action="space-create">${escapeHtml(t('settings.space.create'))}<span>${escapeHtml(t('settings.space.createSub'))}</span></button>
        <button class="setting-button" type="button" data-settings-action="space-topic">${escapeHtml(t('settings.space.topic'))}<span>${escapeHtml(t('settings.space.topicSub'))}</span></button>
        <button class="setting-button" type="button" data-settings-action="refresh">${escapeHtml(t('settings.space.refresh'))}<span>${escapeHtml(t('settings.space.refreshSub'))}</span></button>
      </div>
    </div>
    <div class="settings-section" id="settings-imports">
      <h3>${escapeHtml(t('settings.section.imports'))}</h3>
      <p class="settings-hint">${escapeHtml(t('settings.imports.hint'))}</p>
      <div class="settings-inline">
        <button class="setting-button" type="button" data-settings-action="import-saved">${escapeHtml(t('settings.imports.saved'))}<span>${escapeHtml(t('settings.imports.savedSub'))}</span></button>
        <button class="setting-button" type="button" data-settings-action="import-chats">${escapeHtml(t('settings.imports.chats'))}<span>${escapeHtml(t('settings.imports.chatsSub'))}</span></button>
        <button class="setting-button" type="button" data-settings-action="imported-open">${escapeHtml(t('settings.imports.open'))}<span>${escapeHtml(t('settings.imports.openSub'))}</span></button>
      </div>
    </div>
    <div class="settings-section">
      <h3>${escapeHtml(t('settings.section.sync'))}</h3>
      <p class="settings-hint">${escapeHtml(t('settings.sync.hint'))}</p>
      <div class="trash-list" data-sync-list><p class="space-empty">${escapeHtml(t('settings.sync.loading'))}</p></div>
      <div class="settings-inline"><button class="setting-button" type="button" data-settings-action="sync-new">${escapeHtml(t('settings.sync.new'))}</button><button class="setting-button" type="button" data-settings-action="sync-snapshot-export">${escapeHtml(t('settings.sync.snapshotExport'))}</button><button class="setting-button" type="button" data-settings-action="sync-snapshot-import">${escapeHtml(t('settings.sync.snapshotImport'))}</button><button class="setting-button" type="button" data-settings-action="sync-snapshot-pull">${escapeHtml(t('settings.sync.snapshotPull'))}</button></div>
    </div>
    <div class="settings-section">
      <h3>${escapeHtml(t('settings.section.snapshotWatches'))}</h3>
      <p class="settings-hint">${escapeHtml(t('settings.watch.hint'))}</p>
      <div class="trash-list" data-watch-list><p class="space-empty">${escapeHtml(t('settings.watch.loading'))}</p></div>
      <div class="settings-inline"><button class="setting-button" type="button" data-settings-action="watch-new">${escapeHtml(t('settings.watch.new'))}</button></div>
    </div>
    <div class="settings-section">
      <h3>${escapeHtml(t('settings.section.audit'))}</h3>
      <p class="settings-hint">${escapeHtml(t('settings.audit.hint'))}</p>
      <div class="trash-list" data-audit-list><p class="space-empty">${escapeHtml(t('settings.audit.loading'))}</p></div>
      <div class="settings-inline"><button class="setting-button" type="button" data-settings-action="audit-new">${escapeHtml(t('settings.audit.new'))}</button><button class="setting-button" type="button" data-settings-action="audit-history">${escapeHtml(t('settings.audit.history'))}</button></div>
    </div>
    <div class="settings-section" id="settings-cache">
      <h3>${escapeHtml(t('settings.section.cache'))}</h3>
      <div class="setting-row"><div><strong>${escapeHtml(t('settings.cache.title'))}</strong><span>${escapeHtml(t('settings.cache.sub'))}</span></div><span class="setting-value" data-setting-cache>${escapeHtml(t('settings.cache.auto'))}</span></div>
      <label class="proxy-field"><span>${escapeHtml(t('settings.cache.uploadMode'))}</span><select id="setting-upload-mode"><option value="staged">${escapeHtml(t('settings.cache.uploadMode.staged'))}</option><option value="direct">${escapeHtml(t('settings.cache.uploadMode.direct'))}</option></select></label>
      <p class="settings-hint">${escapeHtml(t('settings.cache.uploadModeHint'))}</p>
      <button class="setting-button warning" type="button" data-settings-action="cache">${escapeHtml(t('settings.cache.clear'))}<span>${escapeHtml(t('settings.cache.clearSub'))}</span></button>
      <button class="setting-button" type="button" data-settings-action="maintenance">${escapeHtml(t('settings.cache.maintain'))}<span>${escapeHtml(t('settings.cache.maintainSub'))}</span></button>
    </div>
    <div class="settings-section">
      <h3>${escapeHtml(t('settings.section.encryption'))}</h3>
      <p class="settings-hint" data-setting-encryption>${escapeHtml(t('settings.encryption.loading'))}</p>
      <div class="admin-row">
        <label class="proxy-field"><span>${escapeHtml(t('settings.encryption.passphrase'))}</span><input id="vault-passphrase" type="password" autocomplete="off" /></label>
        <button class="setting-button inline" type="button" data-settings-action="vault-unlock">${escapeHtml(t('settings.encryption.unlock'))}</button>
        <button class="setting-button inline" type="button" data-settings-action="vault-enable">${escapeHtml(t('settings.encryption.enable'))}</button>
        <button class="setting-button inline" type="button" data-settings-action="vault-lock">${escapeHtml(t('settings.encryption.lock'))}</button>
      </div>
      <p class="settings-hint">${escapeHtml(t('settings.encryption.hint'))}</p>
    </div>
    <div class="settings-section" id="settings-update">
      <h3>${escapeHtml(t('settings.section.update'))}</h3>
      <p class="settings-hint">${escapeHtml(t('settings.update.hint'))}</p>
      <div class="proxy-grid">
        <label class="proxy-field"><span>${escapeHtml(t('settings.update.manifest'))}</span><input id="setting-update-manifest" placeholder="https://releases.example/tele-drive-update.json" autocomplete="off" spellcheck="false" /></label>
        <label class="proxy-field"><span>${escapeHtml(t('settings.update.publicKey'))}</span><input id="setting-update-public-key" placeholder="release-public-key.json" autocomplete="off" spellcheck="false" /></label>
      </div>
      <div class="settings-inline">
        <button class="setting-button" type="button" data-settings-action="update-save">${escapeHtml(t('settings.update.save'))}<span>${escapeHtml(t('settings.update.saveSub'))}</span></button>
        <button class="setting-button" type="button" data-settings-action="update-check">${escapeHtml(t('settings.update.check'))}<span>${escapeHtml(t('settings.update.checkSub'))}</span></button>
        <button class="setting-button" type="button" data-settings-action="update-fetch">${escapeHtml(t('settings.update.fetch'))}<span>${escapeHtml(t('settings.update.fetchSub'))}</span></button>
        <button class="setting-button" type="button" data-settings-action="update-install">${escapeHtml(t('settings.update.install'))}<span>${escapeHtml(t('settings.update.installSub'))}</span></button>
      </div>
      <p class="settings-hint" data-update-result></p>
    </div>
    <div class="settings-section">
      <h3>${escapeHtml(t('settings.section.diagnostics'))}</h3>
      <p class="settings-hint">${escapeHtml(t('settings.diagnostics.hint'))}</p>
      <div class="settings-inline">
        <button class="setting-button" type="button" data-settings-action="diagnostics-export">${escapeHtml(t('settings.diagnostics.export'))}<span>${escapeHtml(t('settings.diagnostics.exportSub'))}</span></button>
        <button class="setting-button" type="button" data-settings-action="logs-view">${escapeHtml(t('settings.logs.view'))}<span>${escapeHtml(t('settings.logs.viewSub'))}</span></button>
      </div>
    </div>
    <div class="settings-section" id="settings-appearance">
      <h3>${escapeHtml(t('settings.section.appearance'))}</h3>
      <div class="proxy-grid">
        <label class="proxy-field"><span>${escapeHtml(t('settings.language.title'))}</span><select id="setting-language"><option value="auto">${escapeHtml(t('settings.language.auto'))}</option><option value="zh-CN">${escapeHtml(t('settings.language.zh'))}</option><option value="en">${escapeHtml(t('settings.language.en'))}</option></select></label>
        <label class="proxy-field"><span>${escapeHtml(t('settings.theme.title'))}</span><select id="setting-theme"><option value="system">${escapeHtml(t('settings.theme.system'))}</option><option value="light">${escapeHtml(t('settings.theme.light'))}</option><option value="dark">${escapeHtml(t('settings.theme.dark'))}</option></select></label>
      </div>
      <label class="setting-toggle"><input type="checkbox" id="setting-close-to-tray" /><span><strong>${escapeHtml(t('settings.tray.title'))}</strong><em>${escapeHtml(t('settings.tray.sub'))}</em></span></label>
      <label class="setting-toggle"><input type="checkbox" id="setting-auto-start" /><span><strong>${escapeHtml(t('settings.autostart.title'))}</strong><em>${escapeHtml(t('settings.autostart.sub'))}</em></span></label>
    </div>
    <div class="settings-section">
      <h3>${escapeHtml(t('settings.section.mount'))}</h3>
      <div class="proxy-grid">
        <label class="proxy-field"><span>${escapeHtml(t('settings.mount.drive'))}</span><input id="setting-mountpoint" maxlength="2" placeholder="T:" autocomplete="off" spellcheck="false" /></label>
        <div class="mount-status"><span>${escapeHtml(t('settings.mount.title'))}</span><strong data-setting-mount>${escapeHtml(t('settings.mount.unmounted'))}</strong></div>
      </div>
      <p class="settings-hint">${escapeHtml(t('settings.mount.hint'))}</p>
      <div class="setting-row"><div><strong>${escapeHtml(t('settings.mount.component'))}</strong><span data-setting-winfsp>${escapeHtml(t('settings.mount.componentUnknown'))}</span></div><button class="setting-button inline" type="button" data-settings-action="winfsp-download" hidden><span>${escapeHtml(t('settings.mount.componentDownload'))}</span></button></div>
      <p class="settings-hint">${escapeHtml(t('settings.mount.componentHint'))}</p>
      <p class="settings-hint settings-attribution">WinFsp - Windows File System Proxy, Copyright (C) Bill Zissimopoulos · <button class="link-button" type="button" data-open-winfsp-link>github.com/winfsp/winfsp</button></p>
      <label class="setting-toggle"><input type="checkbox" id="setting-auto-mount" /><span><strong>${escapeHtml(t('settings.mount.autoTitle'))}</strong><em>${escapeHtml(t('settings.mount.autoSub'))}</em></span></label>
      <div class="settings-inline"><button class="setting-button" type="button" data-settings-action="mount-start">${escapeHtml(t('settings.mount.start'))}<span>${escapeHtml(t('settings.mount.sub'))}</span></button><button class="setting-button" type="button" data-settings-action="mount-stop">${escapeHtml(t('settings.mount.stop'))}<span>${escapeHtml(t('settings.mount.unmounted'))}</span></button></div>
    </div>
    <div class="settings-section">
      <h3>${escapeHtml(t('settings.section.trash'))}</h3>
      <div class="setting-row"><div><strong>${escapeHtml(t('settings.trash.title'))}</strong><span>${escapeHtml(t('settings.trash.sub'))}</span></div><button class="setting-button inline" type="button" data-settings-action="trash-open"><span>${escapeHtml(t('settings.trash.open'))}</span></button></div>
    </div>
    <div class="settings-section" id="settings-dependencies">
      <h3>${escapeHtml(t('settings.section.dependencies'))}</h3>
      <p class="settings-hint">${escapeHtml(t('dependencies.settingsHint'))}</p>
      <div class="settings-inline"><button class="setting-button" type="button" data-settings-action="dependency-check">${escapeHtml(t('dependencies.check'))}</button></div>
      <ul class="dependency-check-list" data-settings-dependencies></ul>
      <p class="settings-hint" data-dependency-check-result aria-live="polite"></p>
    </div>
    <div class="settings-section" id="settings-recovery">
      <h3>${escapeHtml(t('settings.section.recovery'))}</h3>
      <div class="settings-inline">
        <button class="setting-button" type="button" data-settings-action="recovery-export">${escapeHtml(t('settings.recovery.export'))}<span>${escapeHtml(t('settings.recovery.exportSub'))}</span></button>
        <button class="setting-button" type="button" data-settings-action="recovery-inspect">${escapeHtml(t('settings.recovery.inspect'))}<span>${escapeHtml(t('settings.recovery.inspectSub'))}</span></button>
        <button class="setting-button" type="button" data-settings-action="recovery-restore">${escapeHtml(t('settings.recovery.restore'))}<span>${escapeHtml(t('settings.recovery.restoreSub'))}</span></button>
        <button class="setting-button" type="button" data-settings-action="backup-coverage">${escapeHtml(t('settings.recovery.backupCoverage'))}<span>${escapeHtml(t('settings.recovery.backupCoverageSub'))}</span></button>
        <button class="setting-button" type="button" data-settings-action="backup-export">${escapeHtml(t('settings.recovery.backupExport'))}<span>${escapeHtml(t('settings.recovery.backupExportSub'))}</span></button>
      </div>
    </div>
    <div class="settings-section">
      <h3>${escapeHtml(t('settings.section.admin'))}</h3>
      <p class="settings-hint">${escapeHtml(t('settings.admin.sub'))}</p>
      <div class="admin-row"><label class="proxy-field"><span>${escapeHtml(t('settings.admin.userId'))}</span><input id="admin-user-id" inputmode="numeric" placeholder="${escapeHtml(t('settings.admin.userIdPlaceholder'))}" autocomplete="off" spellcheck="false" /></label><button class="setting-button inline" type="button" data-settings-action="admin-check">${escapeHtml(t('settings.admin.check'))}<span>${escapeHtml(t('settings.admin.checkSub'))}</span></button></div>
      <p class="settings-hint admin-result" data-admin-result></p>
    </div>
      </div>
    </div>
    <div class="settings-footer"><button class="button secondary" value="cancel">${escapeHtml(t('common.close'))}</button></div>
  </form>`
  settings.querySelectorAll<HTMLButtonElement>('[data-settings-jump]').forEach((button) => button.addEventListener('click', () => {
    const target = settings.querySelector<HTMLElement>(`#${button.dataset.settingsJump}`)
    if (!target) return
    settings.querySelectorAll<HTMLButtonElement>('[data-settings-jump]').forEach((item) => item.classList.toggle('is-active', item === button))
    const reduceMotion = window.matchMedia?.('(prefers-reduced-motion: reduce)').matches ?? false
    target.scrollIntoView({ behavior: reduceMotion ? 'auto' : 'smooth', block: 'start' })
  }))
  settings.querySelector<HTMLSelectElement>('#proxy-mode')?.addEventListener('change', toggleProxyFields)
  settings.querySelector<HTMLSelectElement>('#setting-language')?.addEventListener('change', (event) => {
    const value = (event.target as HTMLSelectElement).value
    void changeLanguage(value)
  })
  settings.querySelector<HTMLSelectElement>('#setting-theme')?.addEventListener('change', (event) => {
    uiSettings.theme = (event.target as HTMLSelectElement).value as UiSettings['theme']
    applyTheme()
    void persistUiSettings()
  })
  settings.querySelector<HTMLInputElement>('#setting-close-to-tray')?.addEventListener('change', (event) => {
    uiSettings.close_to_tray = (event.target as HTMLInputElement).checked
    void persistUiSettings()
  })
  settings.querySelector<HTMLInputElement>('#setting-auto-start')?.addEventListener('change', async (event) => {
    uiSettings.auto_start = (event.target as HTMLInputElement).checked
    if (!(await persistUiSettings())) {
      await loadUiSettings()
      applySettingsValues()
    }
  })
  settings.querySelector<HTMLInputElement>('#setting-auto-mount')?.addEventListener('change', async (event) => {
    uiSettings.auto_mount = (event.target as HTMLInputElement).checked
    if (!(await persistUiSettings())) {
      await loadUiSettings()
      applySettingsValues()
    }
  })
  settings.querySelector<HTMLSelectElement>('#setting-upload-mode')?.addEventListener('change', async (event) => {
    const mode = (event.target as HTMLSelectElement).value
    if (!invoke) return
    try {
      await invoke('upload_mode_set', { dataDir: await repositoryRoot(), mode })
      showNotice(t('settings.cache.uploadModeSaved'))
      await loadDesktopStatus()
    } catch (error) {
      showNotice(t('notice.settingsFailed', { error: friendlyError(error) }))
      applySettingsValues()
    }
  })
  settings.querySelectorAll<HTMLButtonElement>('[data-settings-action]').forEach((button) => button.addEventListener('click', () => {
    const action = button.dataset.settingsAction
    if (action === 'cache') {
      openRiskDialog({ level: 'yellow', title: t('risk.clearCache.title'), body: t('risk.clearCache.body'), action: t('risk.clearCache.action'), risk: t('risk.clearCache.level'), onConfirm: () => void clearDownloadCache() })
    } else if (action === 'maintenance') {
      openRiskDialog({ level: 'yellow', title: t('risk.maintenance.title'), body: t('risk.maintenance.body'), action: t('risk.maintenance.action'), risk: t('risk.maintenance.level'), onConfirm: () => void runMaintenance() })
    } else if (action === 'proxy-save') {
      const mode = document.querySelector<HTMLSelectElement>('#proxy-mode')?.value ?? 'direct'
      openRiskDialog({
        level: 'yellow',
        title: t('risk.saveProxy.title'),
        body: mode === 'direct' ? t('risk.saveProxy.bodyDirect') : t('risk.saveProxy.bodyProxy'),
        action: t('risk.saveProxy.action'),
        risk: t('risk.saveProxy.level'),
        onConfirm: () => void saveProxySettings(),
      })
    } else if (action === 'proxy-check') {
      void checkNetwork()
    } else if (action === 'login') {
      settings.close()
      openLoginDialog()
    } else if (action === 'space-create') {
      settings.close()
      confirmCreateSpace()
    } else if (action === 'space-topic') {
      settings.close()
      confirmCreateTopic()
    } else if (action === 'refresh') {
      settings.close()
      void refreshRemote()
    } else if (action === 'mount-start') {
      settings.close()
      confirmMountStart()
    } else if (action === 'mount-stop') {
      settings.close()
      confirmMountStop()
    } else if (action === 'winfsp-download') {
      openWinfspDownload()
    } else if (action === 'dependency-check') {
      void refreshDependencies()
    } else if (action === 'trash-open') {
      settings.close()
      openTrashDialog()
    } else if (action === 'import-saved') {
      settings.close()
      confirmImportScan('saved')
    } else if (action === 'import-chats') {
      settings.close()
      confirmImportScan('chats')
    } else if (action === 'imported-open') {
      settings.close()
      openImportedDialog()
    } else if (action === 'sync-new') {
      settings.close()
      openSyncDialog()
    } else if (action === 'sync-snapshot-export') {
      settings.close()
      void exportSyncSnapshotFlow()
    } else if (action === 'sync-snapshot-import') {
      settings.close()
      void importSyncSnapshotFlow()
    } else if (action === 'sync-snapshot-pull') {
      settings.close()
      pullSyncSnapshotFlow()
    } else if (action === 'watch-new') {
      settings.close()
      openWatchDialog()
    } else if (action === 'audit-new') {
      settings.close()
      openAuditDialog()
    } else if (action === 'audit-history') {
      settings.close()
      openAuditHistoryDialog()
    } else if (action === 'recovery-export') {
      settings.close()
      void exportRecoveryFlow()
    } else if (action === 'recovery-inspect') {
      settings.close()
      void inspectRecoveryFlow()
    } else if (action === 'recovery-restore') {
      settings.close()
      void restoreRecoveryFlow()
    } else if (action === 'backup-coverage') {
      void checkBackupCoverageFlow()
    } else if (action === 'backup-export') {
      settings.close()
      void exportBackupFlow()
    } else if (action === 'diagnostics-export') {
      settings.close()
      void exportDiagnosticsFlow()
    } else if (action === 'logs-view') {
      settings.close()
      void openActivityLogDialog()
    } else if (action === 'update-save') {
      void saveUpdateSource()
    } else if (action === 'update-check') {
      void checkUpdate(false)
    } else if (action === 'update-fetch') {
      void fetchUpdate()
    } else if (action === 'update-install') {
      confirmUpdateInstall()
    } else if (action === 'vault-unlock') {
      void vaultUnlock()
    } else if (action === 'vault-enable') {
      vaultCreateEnable()
    } else if (action === 'vault-lock') {
      void vaultLock()
    } else if (action === 'admin-check') {
      void runAdminCheck()
    }
  }))
  settings.querySelector<HTMLButtonElement>('[data-open-winfsp-link]')?.addEventListener('click', () => {
    if (invoke) {
      void invoke('open_winfsp_repository').catch((error) => {
        showNotice(t('notice.openFailed', { error: friendlyError(error) }))
      })
    } else {
      window.open('https://github.com/winfsp/winfsp', '_blank', 'noopener,noreferrer')
    }
  })
  settings.addEventListener('click', handleDependencyDownload)
  document.body.append(settings)

  const loginDialog = document.createElement('dialog')
  loginDialog.id = 'login-dialog'
  loginDialog.className = 'settings-dialog'
  loginDialog.innerHTML = `<form method="dialog" class="settings-card login-card">
    <div class="settings-heading"><div><span class="eyebrow">${escapeHtml(t('login.eyebrow'))}</span><h2>${escapeHtml(t('login.title'))}</h2></div><button class="icon-button" value="cancel" aria-label="${escapeHtml(t('common.close'))}">${icon('close')}</button></div>
    <div class="settings-section" data-login-form>
      <label class="proxy-field"><span>${escapeHtml(t('login.tdlib'))}</span><input id="login-tdlib" placeholder="${escapeHtml(t('login.tdlibPlaceholder'))}" autocomplete="off" spellcheck="false" /></label>
      <div class="proxy-grid">
        <label class="proxy-field"><span>${escapeHtml(t('login.apiId'))}</span><input id="login-api-id" inputmode="numeric" placeholder="${escapeHtml(t('login.apiIdPlaceholder'))}" autocomplete="off" /></label>
        <label class="proxy-field"><span>${escapeHtml(t('login.apiHash'))}</span><input id="login-api-hash" type="password" placeholder="${escapeHtml(t('login.apiHashPlaceholder'))}" autocomplete="off" /></label>
      </div>
      <label class="proxy-field"><span>${escapeHtml(t('login.passphrase'))}</span><input id="login-passphrase" type="password" placeholder="${escapeHtml(t('login.passphrasePlaceholder'))}" autocomplete="off" /></label>
      <p class="settings-hint">${escapeHtml(t('login.hint'))}</p>
      <p class="settings-hint" data-login-vc-hint hidden></p>
      <fieldset class="login-mode"><legend>${escapeHtml(t('login.mode'))}</legend><label><input type="radio" name="login-mode" value="qr" checked /> ${escapeHtml(t('login.mode.qr'))}</label><label><input type="radio" name="login-mode" value="phone" /> ${escapeHtml(t('login.mode.phone'))}</label></fieldset>
      <p class="settings-hint">${escapeHtml(t('login.security'))}</p>
      <div class="settings-inline"><button class="button primary" type="button" data-login-start>${escapeHtml(t('login.start'))}</button></div>
    </div>
    <div class="settings-section" data-login-progress hidden>
      <div class="login-qr" data-login-qr hidden><img data-login-qr-image alt="" /><p class="settings-hint" data-login-link></p><p class="settings-hint">${escapeHtml(t('login.qrHint'))}</p></div>
      <label class="proxy-field" data-login-prompt hidden><span data-login-prompt-label></span><input data-login-prompt-input autocomplete="off" spellcheck="false" /></label>
      <div class="settings-inline"><button class="button primary" type="button" data-login-submit hidden>${escapeHtml(t('login.submit'))}</button></div>
      <p class="settings-hint login-status" data-login-status></p>
      <div class="settings-inline"><button class="button secondary" type="button" data-login-cancel>${escapeHtml(t('login.cancel'))}</button></div>
    </div>
  </form>`
  loginDialog.querySelector<HTMLButtonElement>('[data-login-start]')?.addEventListener('click', () => void startLogin())
  loginDialog.querySelector<HTMLButtonElement>('[data-login-submit]')?.addEventListener('click', () => void submitLoginPrompt())
  loginDialog.querySelector<HTMLButtonElement>('[data-login-cancel]')?.addEventListener('click', () => void cancelLogin())
  loginDialog.querySelector<HTMLInputElement>('[data-login-prompt-input]')?.addEventListener('keydown', (event) => {
    if (event.key === 'Enter') {
      event.preventDefault()
      void submitLoginPrompt()
    }
  })
  document.body.append(loginDialog)

  const actionsDialog = document.createElement('dialog')
  actionsDialog.id = 'actions-dialog'
  actionsDialog.className = 'settings-dialog'
  actionsDialog.innerHTML = `<form method="dialog" class="settings-card"><div class="settings-heading"><div><span class="eyebrow">${escapeHtml(t('fileActions.title'))}</span><h2 data-actions-title></h2></div><button class="icon-button" value="cancel" aria-label="${escapeHtml(t('common.close'))}">${icon('close')}</button></div><div class="settings-section" data-actions-body></div><div class="settings-footer"><button class="button secondary" value="cancel">${escapeHtml(t('common.close'))}</button></div></form>`
  document.body.append(actionsDialog)

  const rangeDialog = document.createElement('dialog')
  rangeDialog.id = 'range-dialog'
  rangeDialog.className = 'settings-dialog'
  rangeDialog.innerHTML = `<form method="dialog" class="settings-card"><div class="settings-heading"><div><span class="eyebrow">${escapeHtml(t('range.title'))}</span><h2 data-range-title></h2></div><button class="icon-button" value="cancel" aria-label="${escapeHtml(t('common.close'))}">${icon('close')}</button></div><div class="settings-section"><p class="settings-hint">${escapeHtml(t('range.hint'))}</p><div class="proxy-grid"><label class="proxy-field"><span>${escapeHtml(t('range.offset'))}</span><input id="range-offset" type="number" min="0" value="0" /></label><label class="proxy-field"><span>${escapeHtml(t('range.length'))}</span><input id="range-length" type="number" min="1" max="67108864" value="65536" /></label></div><pre class="range-result" data-range-result></pre><div class="settings-inline"><button class="button primary" type="button" data-range-read>${escapeHtml(t('range.read'))}</button></div></div><div class="settings-footer"><button class="button secondary" value="cancel">${escapeHtml(t('common.close'))}</button></div></form>`
  rangeDialog.querySelector<HTMLButtonElement>('[data-range-read]')?.addEventListener('click', () => confirmRangeRead())
  document.body.append(rangeDialog)

  const previewDialog = document.createElement('dialog')
  previewDialog.id = 'preview-dialog'
  previewDialog.className = 'settings-dialog preview-dialog'
  previewDialog.innerHTML = `<form method="dialog" class="settings-card">
    <div class="settings-heading"><div><span class="eyebrow">${escapeHtml(t('preview.eyebrow'))}</span><h2 data-preview-title></h2></div><button class="icon-button" value="cancel" aria-label="${escapeHtml(t('common.close'))}">${icon('close')}</button></div>
    <div class="settings-section"><div class="preview-body" data-preview-body></div><p class="settings-hint" data-preview-hint></p></div>
    <div class="settings-footer"><button class="button secondary" value="cancel">${escapeHtml(t('common.close'))}</button></div>
  </form>`
  previewDialog.addEventListener('close', () => {
    const body = previewDialog.querySelector<HTMLElement>('[data-preview-body]')
    if (body) body.innerHTML = ''
  })
  document.body.append(previewDialog)

  const trashDialog = document.createElement('dialog')
  trashDialog.id = 'trash-dialog'
  trashDialog.className = 'settings-dialog'
  trashDialog.innerHTML = `<form method="dialog" class="settings-card">
    <div class="settings-heading"><div><span class="eyebrow">${escapeHtml(t('trash.eyebrow'))}</span><h2>${escapeHtml(t('trash.title'))}</h2></div><button class="icon-button" value="cancel" aria-label="${escapeHtml(t('common.close'))}">${icon('close')}</button></div>
    <div class="settings-section">
      <p class="settings-hint">${escapeHtml(t('trash.hint'))}</p>
      <div class="trash-list" data-trash-list><p class="space-empty">${escapeHtml(t('trash.loading'))}</p></div>
    </div>
    <div class="settings-footer trash-footer">
      <button class="setting-button warning inline" type="button" data-trash-empty>${escapeHtml(t('trash.emptyAction'))}</button>
      <button class="button secondary" value="cancel">${escapeHtml(t('common.close'))}</button>
    </div>
  </form>`
  trashDialog.querySelector<HTMLButtonElement>('[data-trash-empty]')?.addEventListener('click', () => confirmEmptyTrash())
  document.body.append(trashDialog)

  const importedDialog = document.createElement('dialog')
  importedDialog.id = 'imported-dialog'
  importedDialog.className = 'settings-dialog'
  importedDialog.innerHTML = `<form method="dialog" class="settings-card">
    <div class="settings-heading"><div><span class="eyebrow">${escapeHtml(t('imports.eyebrow'))}</span><h2>${escapeHtml(t('imports.title'))}</h2></div><button class="icon-button" value="cancel" aria-label="${escapeHtml(t('common.close'))}">${icon('close')}</button></div>
    <div class="settings-section">
      <p class="settings-hint">${escapeHtml(t('imports.hint'))}</p>
      <div class="trash-list" data-imported-list><p class="space-empty">${escapeHtml(t('imports.loading'))}</p></div>
    </div>
    <div class="settings-footer"><button class="button secondary" value="cancel">${escapeHtml(t('common.close'))}</button></div>
  </form>`
  document.body.append(importedDialog)

  const syncDialog = document.createElement('dialog')
  syncDialog.id = 'sync-dialog'
  syncDialog.className = 'settings-dialog'
  syncDialog.innerHTML = `<form method="dialog" class="settings-card">
    <div class="settings-heading"><div><span class="eyebrow">${escapeHtml(t('settings.sync.eyebrow'))}</span><h2 data-sync-dialog-title>${escapeHtml(t('settings.sync.newTitle'))}</h2></div><button class="icon-button" value="cancel" aria-label="${escapeHtml(t('common.close'))}">${icon('close')}</button></div>
    <div class="settings-section">
      <input type="hidden" id="sync-id" />
      <label class="proxy-field"><span>${escapeHtml(t('settings.sync.name'))}</span><input id="sync-name" maxlength="100" autocomplete="off" spellcheck="false" /></label>
      <label class="proxy-field"><span>${escapeHtml(t('settings.sync.localRoot'))}</span><input id="sync-local-root" placeholder="${escapeHtml(t('settings.sync.localRootPlaceholder'))}" autocomplete="off" spellcheck="false" /></label>
      <label class="proxy-field"><span>${escapeHtml(t('settings.sync.destination'))}</span><input id="sync-destination" placeholder="${escapeHtml(t('settings.sync.destinationPlaceholder'))}" autocomplete="off" spellcheck="false" /></label>
      <div class="proxy-grid">
        <label class="proxy-field"><span>${escapeHtml(t('settings.sync.mode'))}</span><select id="sync-mode"><option value="backup">${escapeHtml(t('settings.sync.mode.backup'))}</option><option value="mirror">${escapeHtml(t('settings.sync.mode.mirror'))}</option><option value="two_way">${escapeHtml(t('settings.sync.mode.two_way'))}</option></select></label>
        <label class="proxy-field"><span>${escapeHtml(t('settings.sync.interval'))}</span><input id="sync-interval" type="number" min="1" max="604800" placeholder="3600" /></label>
        <label class="proxy-field"><span>${escapeHtml(t('settings.sync.scheduleTime'))}</span><input id="sync-schedule-time" maxlength="5" placeholder="03:00" autocomplete="off" spellcheck="false" /></label>
        <label class="proxy-field"><span>${escapeHtml(t('settings.sync.scheduleCron'))}</span><input id="sync-schedule-cron" maxlength="120" placeholder="0 3 * * 1-5" autocomplete="off" spellcheck="false" /></label>
      </div>
      <div class="proxy-grid">
        <label class="proxy-field"><span>${escapeHtml(t('settings.sync.includePatterns'))}</span><input id="sync-include-patterns" placeholder="*.txt, docs/**" autocomplete="off" spellcheck="false" /></label>
        <label class="proxy-field"><span>${escapeHtml(t('settings.sync.excludePatterns'))}</span><input id="sync-exclude-patterns" placeholder="*.tmp, cache/**" autocomplete="off" spellcheck="false" /></label>
      </div>
      <label class="setting-toggle"><input type="checkbox" id="sync-enabled" checked /><span><strong>${escapeHtml(t('settings.sync.enabled'))}</strong><em>${escapeHtml(t('settings.sync.enabledSub'))}</em></span></label>
      <label class="setting-toggle"><input type="checkbox" id="sync-allow-delete" /><span><strong>${escapeHtml(t('settings.sync.allowDelete'))}</strong><em>${escapeHtml(t('settings.sync.allowDeleteSub'))}</em></span></label>
      <label class="setting-toggle"><input type="checkbox" id="sync-allow-mass-delete" /><span><strong>${escapeHtml(t('settings.sync.allowMassDelete'))}</strong><em>${escapeHtml(t('settings.sync.allowMassDeleteSub'))}</em></span></label>
      <p class="settings-hint" data-sync-form-error></p>
    </div>
    <div class="settings-footer"><button class="button secondary" value="cancel">${escapeHtml(t('common.cancel'))}</button><button class="button primary" type="button" data-sync-save>${escapeHtml(t('settings.sync.save'))}</button></div>
  </form>`
  syncDialog.querySelector<HTMLButtonElement>('[data-sync-save]')?.addEventListener('click', () => void saveSyncProfile())
  document.body.append(syncDialog)

  const syncRunsDialog = document.createElement('dialog')
  syncRunsDialog.id = 'sync-runs-dialog'
  syncRunsDialog.className = 'settings-dialog'
  syncRunsDialog.innerHTML = `<form method="dialog" class="settings-card">
    <div class="settings-heading"><div><span class="eyebrow">${escapeHtml(t('settings.sync.eyebrow'))}</span><h2 data-sync-runs-title>${escapeHtml(t('settings.sync.runsTitle'))}</h2></div><button class="icon-button" value="cancel" aria-label="${escapeHtml(t('common.close'))}">${icon('close')}</button></div>
    <div class="settings-section"><div class="trash-list" data-sync-runs-list><p class="space-empty">${escapeHtml(t('settings.sync.runsEmpty'))}</p></div></div>
    <div class="settings-footer"><button class="button secondary" value="cancel">${escapeHtml(t('common.close'))}</button></div>
  </form>`
  document.body.append(syncRunsDialog)

  const watchDialog = document.createElement('dialog')
  watchDialog.id = 'watch-dialog'
  watchDialog.className = 'settings-dialog'
  watchDialog.innerHTML = `<form method="dialog" class="settings-card">
    <div class="settings-heading"><div><span class="eyebrow">${escapeHtml(t('settings.section.snapshotWatches'))}</span><h2 data-watch-dialog-title>${escapeHtml(t('settings.watch.newTitle'))}</h2></div><button class="icon-button" value="cancel" aria-label="${escapeHtml(t('common.close'))}">${icon('close')}</button></div>
    <div class="settings-section">
      <input type="hidden" id="watch-id" />
      <label class="proxy-field"><span>${escapeHtml(t('settings.watch.name'))}</span><input id="watch-name" maxlength="100" autocomplete="off" spellcheck="false" /></label>
      <div class="proxy-grid">
        <label class="proxy-field"><span>${escapeHtml(t('settings.watch.chat'))}</span><input id="watch-chat" inputmode="numeric" autocomplete="off" spellcheck="false" /></label>
        <label class="proxy-field"><span>${escapeHtml(t('settings.watch.interval'))}</span><input id="watch-interval" type="number" min="1" max="604800" value="3600" /></label>
        <label class="proxy-field"><span>${escapeHtml(t('settings.watch.maxPages'))}</span><input id="watch-max-pages" type="number" min="1" max="100" value="10" /></label>
      </div>
      <label class="proxy-field"><span>${escapeHtml(t('settings.watch.localRoot'))}</span><input id="watch-local-root" autocomplete="off" spellcheck="false" /></label>
      <label class="setting-toggle"><input type="checkbox" id="watch-enabled" checked /><span><strong>${escapeHtml(t('settings.watch.enabled'))}</strong></span></label>
      <p class="settings-hint" data-watch-form-error></p>
    </div>
    <div class="settings-footer"><button class="button secondary" value="cancel">${escapeHtml(t('common.cancel'))}</button><button class="button primary" type="button" data-watch-save>${escapeHtml(t('settings.watch.save'))}</button></div>
  </form>`
  watchDialog.querySelector<HTMLButtonElement>('[data-watch-save]')?.addEventListener('click', () => void saveWatch())
  document.body.append(watchDialog)

  const auditDialog = document.createElement('dialog')
  auditDialog.id = 'audit-dialog'
  auditDialog.className = 'settings-dialog'
  auditDialog.innerHTML = `<form method="dialog" class="settings-card">
    <div class="settings-heading"><div><span class="eyebrow">${escapeHtml(t('settings.section.audit'))}</span><h2 data-audit-dialog-title>${escapeHtml(t('settings.audit.newTitle'))}</h2></div><button class="icon-button" value="cancel" aria-label="${escapeHtml(t('common.close'))}">${icon('close')}</button></div>
    <div class="settings-section">
      <input type="hidden" id="audit-id" />
      <label class="proxy-field"><span>${escapeHtml(t('settings.audit.name'))}</span><input id="audit-name" maxlength="100" autocomplete="off" spellcheck="false" /></label>
      <div class="proxy-grid">
        <label class="proxy-field"><span>${escapeHtml(t('settings.audit.chat'))}</span><input id="audit-chat" inputmode="numeric" autocomplete="off" spellcheck="false" /></label>
        <label class="proxy-field"><span>${escapeHtml(t('settings.audit.userId'))}</span><input id="audit-user-id" inputmode="numeric" autocomplete="off" spellcheck="false" /></label>
        <label class="proxy-field"><span>${escapeHtml(t('settings.audit.interval'))}</span><input id="audit-interval" type="number" min="1" max="604800" value="86400" /></label>
      </div>
      <label class="setting-toggle"><input type="checkbox" id="audit-enabled" checked /><span><strong>${escapeHtml(t('settings.audit.enabled'))}</strong></span></label>
      <p class="settings-hint" data-audit-form-error></p>
    </div>
    <div class="settings-footer"><button class="button secondary" value="cancel">${escapeHtml(t('common.cancel'))}</button><button class="button primary" type="button" data-audit-save>${escapeHtml(t('settings.audit.save'))}</button></div>
  </form>`
  auditDialog.querySelector<HTMLButtonElement>('[data-audit-save]')?.addEventListener('click', () => void saveAuditSchedule())
  document.body.append(auditDialog)

  const auditHistoryDialog = document.createElement('dialog')
  auditHistoryDialog.id = 'audit-history-dialog'
  auditHistoryDialog.className = 'settings-dialog'
  auditHistoryDialog.innerHTML = `<form method="dialog" class="settings-card">
    <div class="settings-heading"><div><span class="eyebrow">${escapeHtml(t('settings.section.audit'))}</span><h2>${escapeHtml(t('settings.audit.historyTitle'))}</h2></div><button class="icon-button" value="cancel" aria-label="${escapeHtml(t('common.close'))}">${icon('close')}</button></div>
    <div class="settings-section"><div class="trash-list" data-audit-history-list><p class="space-empty">${escapeHtml(t('settings.audit.loading'))}</p></div></div>
    <div class="settings-footer"><button class="button secondary" value="cancel">${escapeHtml(t('common.close'))}</button></div>
  </form>`
  document.body.append(auditHistoryDialog)

  const activityLogDialog = document.createElement('dialog')
  activityLogDialog.id = 'activity-log-dialog'
  activityLogDialog.className = 'settings-dialog'
  activityLogDialog.innerHTML = `<form method="dialog" class="settings-card">
    <div class="settings-heading"><div><span class="eyebrow">${escapeHtml(t('settings.section.diagnostics'))}</span><h2>${escapeHtml(t('settings.logs.title'))}</h2></div><button class="icon-button" value="cancel" aria-label="${escapeHtml(t('common.close'))}">${icon('close')}</button></div>
    <div class="settings-section"><p class="settings-hint">${escapeHtml(t('settings.logs.hint'))}</p><div class="trash-list" data-activity-log-list><p class="space-empty">${escapeHtml(t('common.loading'))}</p></div></div>
    <div class="settings-footer"><button class="button secondary" value="cancel">${escapeHtml(t('common.close'))}</button></div>
  </form>`
  document.body.append(activityLogDialog)

  const relinkDialog = document.createElement('dialog')
  relinkDialog.id = 'import-relink-dialog'
  relinkDialog.className = 'settings-dialog'
  relinkDialog.innerHTML = `<form method="dialog" class="settings-card">
    <div class="settings-heading"><div><span class="eyebrow">${escapeHtml(t('imports.eyebrow'))}</span><h2>${escapeHtml(t('imports.relinkTitle'))}</h2></div><button class="icon-button" value="cancel" aria-label="${escapeHtml(t('common.close'))}">${icon('close')}</button></div>
    <div class="settings-section">
      <p class="settings-hint" data-relink-name></p>
      <div class="proxy-grid">
        <label class="proxy-field"><span>${escapeHtml(t('imports.relinkChat'))}</span><input id="relink-chat" inputmode="numeric" autocomplete="off" /></label>
        <label class="proxy-field"><span>${escapeHtml(t('imports.relinkMessage'))}</span><input id="relink-message" inputmode="numeric" autocomplete="off" /></label>
        <label class="proxy-field"><span>${escapeHtml(t('imports.relinkFileId'))}</span><input id="relink-file" inputmode="numeric" autocomplete="off" /></label>
      </div>
      <p class="settings-hint" data-relink-error></p>
    </div>
    <div class="settings-footer"><button class="button secondary" value="cancel">${escapeHtml(t('common.cancel'))}</button><button class="button primary" type="button" data-relink-save>${escapeHtml(t('imports.relinkSave'))}</button></div>
  </form>`
  relinkDialog.querySelector<HTMLButtonElement>('[data-relink-save]')?.addEventListener('click', () => void saveImportRelink())
  document.body.append(relinkDialog)

  applySettingsValues()
  applyNetworkForm()
  updateTransfers()
}

function bindInteractions() {
  document.querySelector('[data-dependency-banner]')?.addEventListener('click', handleDependencyDownload)
  void refreshDependencies()
  document.querySelector<HTMLButtonElement>('[data-dependency-dismiss]')?.addEventListener('click', () => {
    dependencyNoticeDismissed = true
    document.querySelector<HTMLElement>('[data-dependency-banner]')!.hidden = true
    document.querySelector<HTMLAnchorElement>('a[href="#settings"]')?.focus()
  })
  const upload = document.querySelector<HTMLButtonElement>('#upload-button')
  const picker = document.querySelector<HTMLInputElement>('#file-picker')
  upload?.addEventListener('click', () => {
    if (activeSpaceId) {
      confirmRemoteUpload()
      return
    }
    openRiskDialog({
      level: 'yellow',
      title: t('risk.uploadLocal.title'),
      body: t('risk.uploadLocal.body'),
      action: t('risk.uploadLocal.action'),
      risk: t('risk.uploadLocal.level'),
      onConfirm: () => {
        if (openFiles) {
          void openFiles({ multiple: true }).then((selected) => {
            if (!selected) return
            void enqueueSelectedPaths(Array.isArray(selected) ? selected : [selected])
          })
        } else picker?.click()
      },
    })
  })
  picker?.addEventListener('change', () => {
    const count = picker.files?.length ?? 0
    if (count > 0) {
      if (!invoke) {
        showNotice(t('notice.selectedPreview', { count }))
      } else {
        void enqueueSelectedFiles([...picker.files ?? []])
      }
    }
    picker.value = ''
  })
  document.querySelector<HTMLButtonElement>('#new-folder-button')?.addEventListener('click', () => {
    if (activeSpaceId) {
      showNotice(t('notice.remoteUploadNeedsTopic'))
      return
    }
    if (isMounted()) {
      showNotice(t('notice.mountBlocksWrites'))
      return
    }
    openRiskDialog({
      level: 'green',
      title: t('risk.newFolder.title'),
      body: t('risk.newFolder.body'),
      action: t('risk.newFolder.action'),
      risk: t('risk.newFolder.level'),
      input: { label: t('risk.newFolder.label'), placeholder: t('risk.newFolder.placeholder'), required: true },
      onConfirm: (value) => {
        if (value) void createDirectory(value)
      },
    })
  })
  document.querySelector<HTMLButtonElement>('#refresh-remote-button')?.addEventListener('click', () => void refreshRemote())
  document.querySelector<HTMLButtonElement>('[data-open-login]')?.addEventListener('click', () => openLoginDialog())
  document.querySelector<HTMLButtonElement>('.space-switcher')?.addEventListener('click', () => openSpaceDialog())
  document.querySelector<HTMLAnchorElement>('a[href="#settings"]')?.addEventListener('click', (event) => {
    event.preventDefault()
    openSettingsDialog()
  })
  document.querySelector<HTMLAnchorElement>('a[href="#transfers"]')?.addEventListener('click', (event) => {
    event.preventDefault()
    document.querySelector<HTMLElement>('.transfer-drawer')?.classList.remove('is-hidden')
    document.querySelector<HTMLElement>('#transfer-heading')?.focus()
  })
  document.querySelector<HTMLButtonElement>('#close-transfers')?.addEventListener('click', () => {
    document.querySelector<HTMLElement>('.transfer-drawer')?.classList.add('is-hidden')
    showNotice(t('notice.panelHidden'))
  })
  document.querySelector<HTMLAnchorElement>('a[href="#recent"]')?.addEventListener('click', (event) => {
    event.preventDefault()
    showNotice(t('notice.recentUnavailable'))
  })
  document.querySelector<HTMLAnchorElement>('a[href="#shared"]')?.addEventListener('click', (event) => {
    event.preventDefault()
    openSettingsDialog()
    document.querySelector<HTMLElement>('#admin-user-id')?.focus()
    showNotice(t('notice.sharedHint'))
  })
  document.querySelector<HTMLButtonElement>('.avatar')?.addEventListener('click', () => openSettingsDialog())
  document.querySelector<HTMLButtonElement>('[data-account-export]')?.addEventListener('click', () => void exportRecoveryFlow())
  document.querySelector<HTMLButtonElement>('[data-account-dismiss]')?.addEventListener('click', () => {
    bannerDismissed = true
    renderAccountBanner()
  })
  const search = document.querySelector<HTMLInputElement>('#file-search')
  search?.addEventListener('input', () => {
    const query = search.value.trim().toLocaleLowerCase()
    document.querySelectorAll<HTMLTableRowElement>('tbody tr').forEach((row) => {
      row.hidden = query.length > 0 && !row.textContent?.toLocaleLowerCase().includes(query)
    })
  })
  if (!document.body.dataset.shortcutsBound) {
    document.body.dataset.shortcutsBound = 'true'
    document.addEventListener('keydown', (event) => {
      if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === 'k') {
        const input = document.querySelector<HTMLInputElement>('#file-search')
        if (!input || document.querySelector('dialog[open]')) return
        event.preventDefault()
        input.focus()
        input.select()
      }
    })
  }
  document.querySelector<HTMLInputElement>('#select-all')?.addEventListener('change', (event) => {
    const checked = (event.target as HTMLInputElement).checked
    document.querySelectorAll<HTMLInputElement>('tbody .file-name input[type="checkbox"]').forEach((box) => {
      box.checked = checked
      box.closest('tr')?.classList.toggle('is-selected', checked)
    })
    updateSelection()
  })
  document.querySelector<HTMLTableSectionElement>('tbody')?.addEventListener('change', (event) => {
    const box = event.target
    if (!(box instanceof HTMLInputElement) || box.type !== 'checkbox') return
    box.closest('tr')?.classList.toggle('is-selected', box.checked)
    updateSelection()
  })
  document.querySelector<HTMLTableSectionElement>('tbody')?.addEventListener('click', (event) => {
    const target = event.target
    if (!(target instanceof Element)) return
    const folder = target.closest<HTMLElement>('[data-open-folder]')
    if (folder) {
      event.preventDefault()
      navigateTo(folder.dataset.openFolder ?? '/')
      return
    }
    const action = target.closest<HTMLElement>('[data-row-action]')
    if (action) {
      event.preventDefault()
      const row = visibleRows.find((candidate) => candidate.path === action.dataset.rowAction)
      if (row) openFileActions(row)
    }
  })
  document.querySelector<HTMLButtonElement>('#sort-name')?.addEventListener('click', () => {
    visibleRows = [...visibleRows].sort((left, right) => left.name.localeCompare(right.name, getLocale()))
    updateRows()
    showNotice(t('notice.sortApplied'))
  })
  document.querySelector<HTMLButtonElement>('[aria-label="' + t('table.gridView') + '"]')?.addEventListener('click', () => {
    showNotice(t('notice.gridUnavailable'))
  })
  document.querySelector<HTMLButtonElement>('[aria-label="' + t('table.listView') + '"]')?.addEventListener('click', () => {
    showNotice(t('notice.listAlready'))
  })
}

function openSpaceDialog() {
  const dialog = document.querySelector<HTMLDialogElement>('#space-dialog')
  if (!dialog) return
  setText('[data-space-status]', spaceStatusLabel())
  const list = dialog.querySelector<HTMLElement>('[data-space-list]')
  const localOption = `<button class="space-option ${activeSpaceId ? '' : 'is-active'}" type="button" data-space-id=""><strong>${escapeHtml(t('space.local.title'))}</strong><span>${escapeHtml(t('space.local.sub'))}</span></button>`
  if (list) {
    list.innerHTML = localOption + (remoteSpaces.length === 0
      ? `<p class="space-empty">${escapeHtml(t('space.empty'))}</p>`
      : remoteSpaces.map((space) => `<button class="space-option ${space.space_id === activeSpaceId ? 'is-active' : ''}" type="button" data-space-id="${escapeHtml(space.space_id)}"><strong>${escapeHtml(t('space.option.title', { id: space.space_id.slice(0, 12) }))}</strong><span>${escapeHtml(t('space.option.sub', { account: space.account_id, count: space.directory_count }))}</span></button>`).join(''))
  }
  list?.querySelectorAll<HTMLButtonElement>('[data-space-id]').forEach((button) => button.addEventListener('click', () => {
    const selected = button.dataset.spaceId ?? ''
    activeSpaceId = selected === '' ? undefined : selected
    currentPath = '/'
    renderSpaceSwitcher()
    if (activeSpaceId) {
      applyRemoteRows()
    } else {
      applyDirectoryFilter()
    }
    dialog.close()
    showNotice(activeSpaceId ? t('space.switchedRemote') : t('space.switchedLocal'))
  }))
  dialog.showModal()
}

async function runMaintenance() {
  if (!invoke) {
    showNotice(t('notice.actionUnavailable'))
    return
  }
  try {
    const report = await invoke<{
      repository?: { removed_trash_entries?: number; removed_staging_entries?: number; garbage_collected_blobs?: number }
      downloads?: { removed_bytes?: number }
    }>('maintenance_run', { dataDir: await repositoryRoot() })
    const removed = (report.repository?.removed_trash_entries ?? 0) + (report.repository?.removed_staging_entries ?? 0) + (report.repository?.garbage_collected_blobs ?? 0)
    showNotice(t('notice.maintenanceDone', { count: removed }))
    await Promise.all([loadLocalCatalogue(true), loadDesktopStatus()])
  } catch (error) {
    showNotice(t('notice.maintenanceFailed', { error: friendlyError(error) }))
  }
}

function openSettingsDialog() {
  const dialog = document.querySelector<HTMLDialogElement>('#settings-dialog')
  if (!dialog) return
  applyNetworkForm()
  applySettingsValues()
  void loadDesktopStatus()
  void refreshWinfspStatus()
  void loadSyncProfiles()
  void loadSnapshotWatches()
  void loadAuditSchedules()
  void loadVaultStatus()
  dialog.showModal()
}

type VaultStatus = {
  configured: boolean
  enabled: boolean
  vault_configured: boolean
  vault_present: boolean
  chunk_size: number
  unlocked?: boolean
}

async function loadVaultStatus() {
  const label = document.querySelector<HTMLElement>('[data-setting-encryption]')
  if (!label) return
  if (!invoke) {
    label.textContent = t('notice.actionUnavailable')
    return
  }
  try {
    const status = await invoke<VaultStatus>('vault_status', { dataDir: await repositoryRoot() })
    renderVaultStatus(status)
  } catch (error) {
    label.textContent = friendlyError(error)
  }
}

function renderVaultStatus(status: VaultStatus) {
  const label = document.querySelector<HTMLElement>('[data-setting-encryption]')
  if (label) {
    const text = !status.configured
      ? t('settings.encryption.unconfigured')
      : status.enabled
        ? (status.unlocked ? t('settings.encryption.enabledUnlocked') : t('settings.encryption.enabledLocked'))
        : (status.unlocked ? t('settings.encryption.disabledUnlocked') : t('settings.encryption.disabled'))
    label.textContent = text
  }
  const unlockButton = document.querySelector<HTMLButtonElement>('[data-settings-action="vault-unlock"]')
  const enableButton = document.querySelector<HTMLButtonElement>('[data-settings-action="vault-enable"]')
  const lockButton = document.querySelector<HTMLButtonElement>('[data-settings-action="vault-lock"]')
  const input = document.querySelector<HTMLInputElement>('#vault-passphrase')
  if (unlockButton) unlockButton.hidden = !status.configured || Boolean(status.unlocked)
  if (enableButton) enableButton.hidden = status.configured
  if (lockButton) lockButton.hidden = !status.unlocked
  // The passphrase field is needed both to unlock an existing vault and to
  // create the first vault in an unconfigured repository.
  if (input) input.hidden = Boolean(status.unlocked)
}

async function vaultUnlock() {
  if (!invoke) return
  const input = document.querySelector<HTMLInputElement>('#vault-passphrase')
  const passphrase = input?.value ?? ''
  if (!passphrase) {
    showNotice(t('settings.encryption.invalid'))
    return
  }
  try {
    const status = await invoke<VaultStatus>('vault_unlock', {
      dataDir: await repositoryRoot(),
      passphrase,
    })
    if (input) input.value = ''
    renderVaultStatus(status)
    showNotice(t('settings.encryption.unlocked'))
  } catch (error) {
    showNotice(friendlyError(error))
  }
}

function vaultCreateEnable() {
  if (!invoke) return
  const passphrase = document.querySelector<HTMLInputElement>('#vault-passphrase')?.value ?? ''
  if (!passphrase) {
    showNotice(t('settings.encryption.invalid'))
    return
  }
  openRiskDialog({
    level: 'yellow',
    title: t('risk.vaultEnable.title'),
    body: t('risk.vaultEnable.body'),
    action: t('risk.vaultEnable.action'),
    risk: t('risk.vaultEnable.level'),
    onConfirm: () => void doVaultCreateEnable(passphrase),
  })
}

async function doVaultCreateEnable(passphrase: string) {
  if (!invoke) return
  try {
    const status = await invoke<VaultStatus>('vault_create_enable', {
      dataDir: await repositoryRoot(),
      passphrase,
    })
    const input = document.querySelector<HTMLInputElement>('#vault-passphrase')
    if (input) input.value = ''
    renderVaultStatus(status)
    showNotice(t('settings.encryption.enabled'))
  } catch (error) {
    showNotice(friendlyError(error))
  }
}

async function vaultLock() {
  if (!invoke) return
  try {
    const status = await invoke<VaultStatus>('vault_lock', { dataDir: await repositoryRoot() })
    renderVaultStatus(status)
    showNotice(t('settings.encryption.locked'))
  } catch (error) {
    showNotice(friendlyError(error))
  }
}

async function loadSnapshotWatches() {
  const list = document.querySelector<HTMLElement>('[data-watch-list]')
  if (!list) return
  if (!invoke) {
    list.innerHTML = `<p class="space-empty">${escapeHtml(t('notice.actionUnavailable'))}</p>`
    return
  }
  try {
    const watches = await invoke<SyncSnapshotWatch[]>('sync_snapshot_watch_list', { dataDir: await repositoryRoot() })
    snapshotWatches = watches
    renderSnapshotWatches(watches)
  } catch (error) {
    list.innerHTML = `<p class="space-empty">${escapeHtml(friendlyError(error))}</p>`
  }
}

function renderSnapshotWatches(watches: SyncSnapshotWatch[]) {
  const list = document.querySelector<HTMLElement>('[data-watch-list]')
  if (!list) return
  if (watches.length === 0) {
    list.innerHTML = `<p class="space-empty">${escapeHtml(t('settings.watch.empty'))}</p>`
    return
  }
  list.innerHTML = watches.map((watch) => {
    const enabled = watch.enabled ? t('settings.watch.enabledLabel') : t('settings.watch.disabledLabel')
    const meta = t('settings.watch.meta', { chat: watch.chat_id, seconds: watch.interval_seconds, pages: watch.max_pages })
    const last = watch.last_pull_at
      ? ` · ${t('settings.watch.last', { status: syncStatusLabel(watch.last_status), time: formatTrashTime(watch.last_pull_at) })}`
      : ''
    const error = watch.last_error ? ` · ${watch.last_error}` : ''
    return `<article class="trash-row" data-watch-id="${watch.id}">
      <div class="trash-info"><strong>${escapeHtml(watch.name)}</strong><span>${escapeHtml(`${meta} · ${enabled}${last}${error}`)}</span><em>${escapeHtml(watch.local_root ?? '')}</em></div>
      <div class="trash-actions">
        <button class="button secondary" type="button" data-watch-run="${watch.id}">${escapeHtml(t('settings.watch.run'))}</button>
        <button class="button secondary" type="button" data-watch-edit="${watch.id}">${escapeHtml(t('settings.watch.edit'))}</button>
        <button class="button danger" type="button" data-watch-delete="${watch.id}">${escapeHtml(t('settings.watch.delete'))}</button>
      </div>
    </article>`
  }).join('')
  list.querySelectorAll<HTMLButtonElement>('[data-watch-run]').forEach((button) => button.addEventListener('click', () => {
    const watch = watches.find((item) => item.id === Number(button.dataset.watchRun))
    if (watch) confirmRunWatch(watch)
  }))
  list.querySelectorAll<HTMLButtonElement>('[data-watch-edit]').forEach((button) => button.addEventListener('click', () => {
    const watch = watches.find((item) => item.id === Number(button.dataset.watchEdit))
    if (watch) openWatchDialog(watch)
  }))
  list.querySelectorAll<HTMLButtonElement>('[data-watch-delete]').forEach((button) => button.addEventListener('click', () => {
    const watch = watches.find((item) => item.id === Number(button.dataset.watchDelete))
    if (watch) confirmDeleteWatch(watch)
  }))
}

function openWatchDialog(watch?: SyncSnapshotWatch) {
  const dialog = document.querySelector<HTMLDialogElement>('#watch-dialog')
  if (!dialog) return
  dialog.querySelector<HTMLElement>('[data-watch-dialog-title]')!.textContent = watch ? t('settings.watch.editTitle') : t('settings.watch.newTitle')
  dialog.querySelector<HTMLInputElement>('#watch-id')!.value = watch ? String(watch.id) : ''
  dialog.querySelector<HTMLInputElement>('#watch-name')!.value = watch?.name ?? ''
  dialog.querySelector<HTMLInputElement>('#watch-chat')!.value = watch ? String(watch.chat_id) : ''
  dialog.querySelector<HTMLInputElement>('#watch-local-root')!.value = watch?.local_root ?? ''
  dialog.querySelector<HTMLInputElement>('#watch-interval')!.value = String(watch?.interval_seconds ?? 3600)
  dialog.querySelector<HTMLInputElement>('#watch-max-pages')!.value = String(watch?.max_pages ?? 10)
  dialog.querySelector<HTMLInputElement>('#watch-enabled')!.checked = watch?.enabled ?? true
  dialog.querySelector<HTMLElement>('[data-watch-form-error]')!.textContent = ''
  dialog.showModal()
}

async function saveWatch() {
  if (!invoke) {
    showNotice(t('notice.actionUnavailable'))
    return
  }
  const dialog = document.querySelector<HTMLDialogElement>('#watch-dialog')
  if (!dialog) return
  const idValue = dialog.querySelector<HTMLInputElement>('#watch-id')?.value ?? ''
  const name = dialog.querySelector<HTMLInputElement>('#watch-name')?.value.trim() ?? ''
  const chat = Number(dialog.querySelector<HTMLInputElement>('#watch-chat')?.value.trim() ?? '')
  const localRoot = dialog.querySelector<HTMLInputElement>('#watch-local-root')?.value.trim() ?? ''
  const interval = Number(dialog.querySelector<HTMLInputElement>('#watch-interval')?.value ?? '')
  const maxPages = Number(dialog.querySelector<HTMLInputElement>('#watch-max-pages')?.value ?? '')
  const error = dialog.querySelector<HTMLElement>('[data-watch-form-error]')
  if (!name || !Number.isInteger(chat) || chat === 0 || !Number.isInteger(interval) || interval < 1 || interval > 604800 || !Number.isInteger(maxPages) || maxPages < 1 || maxPages > 100) {
    if (error) error.textContent = t('settings.watch.invalid')
    return
  }
  try {
    await invoke('sync_snapshot_watch_save', {
      dataDir: await repositoryRoot(),
      id: idValue ? Number(idValue) : null,
      input: {
        name,
        chat_id: chat,
        local_root: localRoot === '' ? null : localRoot,
        interval_seconds: interval,
        max_pages: maxPages,
        enabled: dialog.querySelector<HTMLInputElement>('#watch-enabled')?.checked ?? true,
      },
    })
    dialog.close()
    showNotice(t('settings.watch.saved'))
    await loadSnapshotWatches()
  } catch (err) {
    if (error) error.textContent = friendlyError(err)
  }
}

function confirmDeleteWatch(watch: SyncSnapshotWatch) {
  openRiskDialog({
    level: 'yellow',
    title: t('risk.watchDelete.title'),
    body: t('risk.watchDelete.body', { name: watch.name }),
    action: t('risk.watchDelete.action'),
    risk: t('risk.watchDelete.level'),
    onConfirm: () => void deleteWatch(watch),
  })
}

async function deleteWatch(watch: SyncSnapshotWatch) {
  if (!invoke) return
  try {
    await invoke('sync_snapshot_watch_delete', { dataDir: await repositoryRoot(), id: watch.id })
    showNotice(t('settings.watch.deleted'))
    await loadSnapshotWatches()
  } catch (error) {
    showNotice(friendlyError(error))
  }
}

function confirmRunWatch(watch: SyncSnapshotWatch) {
  if (!invoke) return
  if (!desktopStatus.session?.credentials_loaded) {
    showNotice(t('login.requiredForAction'))
    openLoginDialog()
    return
  }
  openRiskDialog({
    level: 'yellow',
    title: t('risk.watchRun.title'),
    body: t('risk.watchRun.body'),
    action: t('risk.watchRun.action'),
    risk: t('risk.watchRun.level'),
    onConfirm: () => void runWatch(watch),
  })
}

async function runWatch(watch: SyncSnapshotWatch) {
  if (!invoke) return
  showNotice(t('settings.watch.runNow'))
  try {
    const report = await invoke<{ snapshot?: { profiles?: unknown[]; events?: unknown[] } }>('sync_snapshot_watch_run', {
      dataDir: await repositoryRoot(),
      id: watch.id,
    })
    showNotice(t('settings.watch.pulled', {
      profiles: report.snapshot?.profiles?.length ?? 0,
      events: report.snapshot?.events?.length ?? 0,
    }))
    await Promise.all([loadSnapshotWatches(), loadSyncProfiles()])
  } catch (error) {
    showNotice(errorMessage(String(error), t('error.operation')))
    await loadSnapshotWatches()
  }
}

async function loadAuditSchedules() {
  const list = document.querySelector<HTMLElement>('[data-audit-list]')
  if (!list) return
  if (!invoke) {
    list.innerHTML = `<p class="space-empty">${escapeHtml(t('notice.actionUnavailable'))}</p>`
    return
  }
  try {
    const schedules = await invoke<BackupAuditSchedule[]>('backup_audit_schedule_list', { dataDir: await repositoryRoot() })
    auditSchedules = schedules
    renderAuditSchedules(schedules)
  } catch (error) {
    list.innerHTML = `<p class="space-empty">${escapeHtml(friendlyError(error))}</p>`
  }
}

function auditStatusLabel(status?: string | null) {
  if (!status) return ''
  const key = `settings.audit.status.${status}` as Parameters<typeof t>[0]
  const label = t(key)
  return label === key ? status : label
}

function renderAuditSchedules(schedules: BackupAuditSchedule[]) {
  const list = document.querySelector<HTMLElement>('[data-audit-list]')
  if (!list) return
  if (schedules.length === 0) {
    list.innerHTML = `<p class="space-empty">${escapeHtml(t('settings.audit.empty'))}</p>`
    return
  }
  list.innerHTML = schedules.map((schedule) => {
    const enabled = schedule.enabled ? t('settings.watch.enabledLabel') : t('settings.watch.disabledLabel')
    const meta = t('settings.audit.meta', { chat: schedule.chat_id, user: schedule.user_id, seconds: schedule.interval_seconds })
    const last = schedule.last_run_at
      ? ` · ${t('settings.audit.last', { status: auditStatusLabel(schedule.last_status), time: formatTrashTime(schedule.last_run_at) })}`
      : ''
    const coverage = schedule.last_coverage_basis_points != null
      ? ` · ${t('settings.audit.coverage', { percent: Math.round(schedule.last_coverage_basis_points / 100), alerts: schedule.last_alert_count ?? 0 })}`
      : ''
    const error = schedule.last_error ? ` · ${schedule.last_error}` : ''
    return `<article class="trash-row" data-audit-id="${schedule.id}">
      <div class="trash-info"><strong>${escapeHtml(schedule.name)}</strong><span>${escapeHtml(`${meta} · ${enabled}${last}${coverage}${error}`)}</span></div>
      <div class="trash-actions">
        <button class="button secondary" type="button" data-audit-run="${schedule.id}">${escapeHtml(t('settings.audit.run'))}</button>
        <button class="button secondary" type="button" data-audit-edit="${schedule.id}">${escapeHtml(t('settings.audit.edit'))}</button>
        <button class="button danger" type="button" data-audit-delete="${schedule.id}">${escapeHtml(t('settings.audit.delete'))}</button>
      </div>
    </article>`
  }).join('')
  list.querySelectorAll<HTMLButtonElement>('[data-audit-run]').forEach((button) => button.addEventListener('click', () => {
    const schedule = schedules.find((item) => item.id === Number(button.dataset.auditRun))
    if (schedule) confirmRunAudit(schedule)
  }))
  list.querySelectorAll<HTMLButtonElement>('[data-audit-edit]').forEach((button) => button.addEventListener('click', () => {
    const schedule = schedules.find((item) => item.id === Number(button.dataset.auditEdit))
    if (schedule) openAuditDialog(schedule)
  }))
  list.querySelectorAll<HTMLButtonElement>('[data-audit-delete]').forEach((button) => button.addEventListener('click', () => {
    const schedule = schedules.find((item) => item.id === Number(button.dataset.auditDelete))
    if (schedule) confirmDeleteAudit(schedule)
  }))
}

function openAuditDialog(schedule?: BackupAuditSchedule) {
  const dialog = document.querySelector<HTMLDialogElement>('#audit-dialog')
  if (!dialog) return
  dialog.querySelector<HTMLElement>('[data-audit-dialog-title]')!.textContent = schedule ? t('settings.audit.editTitle') : t('settings.audit.newTitle')
  dialog.querySelector<HTMLInputElement>('#audit-id')!.value = schedule ? String(schedule.id) : ''
  dialog.querySelector<HTMLInputElement>('#audit-name')!.value = schedule?.name ?? ''
  dialog.querySelector<HTMLInputElement>('#audit-chat')!.value = schedule ? String(schedule.chat_id) : ''
  dialog.querySelector<HTMLInputElement>('#audit-user-id')!.value = schedule ? String(schedule.user_id) : ''
  dialog.querySelector<HTMLInputElement>('#audit-interval')!.value = String(schedule?.interval_seconds ?? 86400)
  dialog.querySelector<HTMLInputElement>('#audit-enabled')!.checked = schedule?.enabled ?? true
  dialog.querySelector<HTMLElement>('[data-audit-form-error]')!.textContent = ''
  dialog.showModal()
}

async function saveAuditSchedule() {
  if (!invoke) {
    showNotice(t('notice.actionUnavailable'))
    return
  }
  const dialog = document.querySelector<HTMLDialogElement>('#audit-dialog')
  if (!dialog) return
  const idValue = dialog.querySelector<HTMLInputElement>('#audit-id')?.value ?? ''
  const name = dialog.querySelector<HTMLInputElement>('#audit-name')?.value.trim() ?? ''
  const chat = Number(dialog.querySelector<HTMLInputElement>('#audit-chat')?.value.trim() ?? '')
  const userId = Number(dialog.querySelector<HTMLInputElement>('#audit-user-id')?.value.trim() ?? '')
  const interval = Number(dialog.querySelector<HTMLInputElement>('#audit-interval')?.value ?? '')
  const error = dialog.querySelector<HTMLElement>('[data-audit-form-error]')
  if (!name || !Number.isInteger(chat) || chat === 0 || !Number.isInteger(userId) || userId <= 0 || !Number.isInteger(interval) || interval < 1 || interval > 604800) {
    if (error) error.textContent = t('settings.audit.invalid')
    return
  }
  try {
    await invoke('backup_audit_schedule_save', {
      dataDir: await repositoryRoot(),
      id: idValue ? Number(idValue) : null,
      input: {
        name,
        chat_id: chat,
        user_id: userId,
        interval_seconds: interval,
        enabled: dialog.querySelector<HTMLInputElement>('#audit-enabled')?.checked ?? true,
      },
    })
    dialog.close()
    showNotice(t('settings.audit.saved'))
    await loadAuditSchedules()
  } catch (err) {
    if (error) error.textContent = friendlyError(err)
  }
}

function confirmDeleteAudit(schedule: BackupAuditSchedule) {
  openRiskDialog({
    level: 'yellow',
    title: t('risk.auditDelete.title'),
    body: t('risk.auditDelete.body', { name: schedule.name }),
    action: t('risk.auditDelete.action'),
    risk: t('risk.auditDelete.level'),
    onConfirm: () => void deleteAuditSchedule(schedule),
  })
}

async function deleteAuditSchedule(schedule: BackupAuditSchedule) {
  if (!invoke) return
  try {
    await invoke('backup_audit_schedule_delete', { dataDir: await repositoryRoot(), id: schedule.id })
    showNotice(t('settings.audit.deleted'))
    await loadAuditSchedules()
  } catch (error) {
    showNotice(friendlyError(error))
  }
}

function confirmRunAudit(schedule: BackupAuditSchedule) {
  if (!invoke) return
  if (!desktopStatus.session?.credentials_loaded) {
    showNotice(t('login.requiredForAction'))
    openLoginDialog()
    return
  }
  openRiskDialog({
    level: 'yellow',
    title: t('risk.auditRun.title'),
    body: t('risk.auditRun.body'),
    action: t('risk.auditRun.action'),
    risk: t('risk.auditRun.level'),
    onConfirm: () => void runAuditSchedule(schedule),
  })
}

async function runAuditSchedule(schedule: BackupAuditSchedule) {
  if (!invoke) return
  try {
    const report = await invoke<{ coverage?: { coverage_basis_points?: number }; alerts?: BackupAuditAlert[] }>('backup_audit_schedule_run', {
      dataDir: await repositoryRoot(),
      id: schedule.id,
    })
    showNotice(t('settings.audit.result', {
      percent: Math.round((report.coverage?.coverage_basis_points ?? 0) / 100),
      alerts: report.alerts?.length ?? 0,
    }))
    await loadAuditSchedules()
  } catch (error) {
    showNotice(errorMessage(String(error), t('error.operation')))
    await loadAuditSchedules()
  }
}

function openAuditHistoryDialog() {
  const dialog = document.querySelector<HTMLDialogElement>('#audit-history-dialog')
  if (!dialog) return
  dialog.showModal()
  void loadAuditHistory()
}

async function loadAuditHistory() {
  const list = document.querySelector<HTMLElement>('[data-audit-history-list]')
  if (!list) return
  if (!invoke) {
    list.innerHTML = `<p class="space-empty">${escapeHtml(t('notice.actionUnavailable'))}</p>`
    return
  }
  try {
    const runs = await invoke<BackupAuditRun[]>('backup_audit_history', { dataDir: await repositoryRoot(), limit: 20 })
    if (runs.length === 0) {
      list.innerHTML = `<p class="space-empty">${escapeHtml(t('settings.audit.historyEmpty'))}</p>`
      return
    }
    list.innerHTML = runs.map((run) => {
      const meta = t('settings.audit.historyMeta', {
        time: formatTrashTime(run.checked_at),
        status: auditStatusLabel(run.status),
        percent: Math.round(run.coverage_basis_points / 100),
        files: run.local_files,
        remote: run.remote_references,
        only: run.remote_only,
      })
      const alerts = (run.alerts ?? []).map((alert) => t('settings.audit.alert', { severity: alert.severity, code: alert.code, message: alert.message })).join(' · ')
      return `<article class="trash-row" data-audit-run-id="${run.id}"><div class="trash-info"><strong>${escapeHtml(meta)}</strong><em>${escapeHtml(alerts)}</em></div></article>`
    }).join('')
  } catch (error) {
    list.innerHTML = `<p class="space-empty">${escapeHtml(friendlyError(error))}</p>`
  }
}

function syncModeLabel(mode: SyncProfile['mode']) {
  if (mode === 'backup') return t('settings.sync.mode.backup')
  if (mode === 'mirror') return t('settings.sync.mode.mirror')
  return t('settings.sync.mode.two_way')
}

function syncStatusLabel(status?: string | null) {
  if (!status) return ''
  const key = `settings.sync.status.${status}` as Parameters<typeof t>[0]
  const label = t(key)
  return label === key ? status : label
}

async function loadSyncProfiles() {
  const list = document.querySelector<HTMLElement>('[data-sync-list]')
  if (!list) return
  if (!invoke) {
    list.innerHTML = `<p class="space-empty">${escapeHtml(t('notice.actionUnavailable'))}</p>`
    return
  }
  try {
    const profiles = await invoke<SyncProfile[]>('sync_profiles', { dataDir: await repositoryRoot() })
    syncProfiles = profiles
    renderSyncProfiles(profiles)
  } catch (error) {
    list.innerHTML = `<p class="space-empty">${escapeHtml(friendlyError(error))}</p>`
  }
}

function renderSyncProfiles(profiles: SyncProfile[]) {
  const list = document.querySelector<HTMLElement>('[data-sync-list]')
  if (!list) return
  if (profiles.length === 0) {
    list.innerHTML = `<p class="space-empty">${escapeHtml(t('settings.sync.empty'))}</p>`
    return
  }
  list.innerHTML = profiles.map((profile) => {
    const intervalLabel = profile.interval_seconds ? t('settings.sync.intervalLabel', { seconds: profile.interval_seconds }) : ''
    const scheduleLabel = profile.schedule_time ? t('settings.sync.scheduleLabel', { time: profile.schedule_time }) : ''
    const cronLabel = profile.schedule_cron ? t('settings.sync.cronLabel', { cron: profile.schedule_cron }) : ''
    const schedule = [intervalLabel, scheduleLabel, cronLabel].filter(Boolean).join(' · ') || t('settings.sync.manual')
    const filterParts: string[] = []
    if (profile.include_patterns?.length) filterParts.push(t('settings.sync.filterIncludeShort', { patterns: profile.include_patterns.join(', ') }))
    if (profile.exclude_patterns?.length) filterParts.push(t('settings.sync.filterExcludeShort', { patterns: profile.exclude_patterns.join(', ') }))
    const enabled = profile.enabled ? t('settings.sync.enabledLabel') : t('settings.sync.disabledLabel')
    const last = profile.last_status && profile.last_run_at
      ? ` · ${t('settings.sync.lastRun', { status: syncStatusLabel(profile.last_status), time: formatTrashTime(profile.last_run_at) })}`
      : ''
    const deleteLabel = profile.allow_delete ? ` · ${t('settings.sync.allowDelete')}` : ''
    const massLabel = profile.allow_mass_delete ? ` · ${t('settings.sync.allowMassDelete')}` : ''
    const filterLabel = filterParts.length ? ` · ${filterParts.join(' · ')}` : ''
    const meta = `${syncModeLabel(profile.mode)} · ${schedule}${filterLabel} · ${enabled}${deleteLabel}${massLabel}${last}`
    return `<article class="trash-row" data-sync-id="${profile.id}">
      <div class="trash-info"><strong>${escapeHtml(profile.name)}</strong><span>${escapeHtml(profile.local_root)} → ${escapeHtml(profile.destination_root)}</span><em>${escapeHtml(meta)}</em></div>
      <div class="trash-actions">
        <button class="button secondary" type="button" data-sync-run="${profile.id}">${escapeHtml(t('settings.sync.runNow'))}</button>
        <button class="button secondary" type="button" data-sync-runs="${profile.id}">${escapeHtml(t('settings.sync.runs'))}</button>
        <button class="button secondary" type="button" data-sync-edit="${profile.id}">${escapeHtml(t('settings.sync.edit'))}</button>
        <button class="button danger" type="button" data-sync-delete="${profile.id}">${escapeHtml(t('settings.sync.delete'))}</button>
      </div>
    </article>`
  }).join('')
  list.querySelectorAll<HTMLButtonElement>('[data-sync-run]').forEach((button) => button.addEventListener('click', () => {
    const id = Number(button.dataset.syncRun)
    const profile = profiles.find((item) => item.id === id)
    if (profile) confirmRunSync(profile)
  }))
  list.querySelectorAll<HTMLButtonElement>('[data-sync-runs]').forEach((button) => button.addEventListener('click', () => {
    const id = Number(button.dataset.syncRuns)
    const profile = profiles.find((item) => item.id === id)
    if (profile) openSyncRuns(profile)
  }))
  list.querySelectorAll<HTMLButtonElement>('[data-sync-edit]').forEach((button) => button.addEventListener('click', () => {
    const id = Number(button.dataset.syncEdit)
    const profile = profiles.find((item) => item.id === id)
    if (profile) openSyncDialog(profile)
  }))
  list.querySelectorAll<HTMLButtonElement>('[data-sync-delete]').forEach((button) => button.addEventListener('click', () => {
    const id = Number(button.dataset.syncDelete)
    const profile = profiles.find((item) => item.id === id)
    if (profile) confirmDeleteSyncProfile(profile)
  }))
}

function openSyncDialog(profile?: SyncProfile) {
  const dialog = document.querySelector<HTMLDialogElement>('#sync-dialog')
  if (!dialog) return
  dialog.querySelector<HTMLElement>('[data-sync-dialog-title]')!.textContent = profile ? t('settings.sync.editTitle') : t('settings.sync.newTitle')
  dialog.querySelector<HTMLInputElement>('#sync-id')!.value = profile ? String(profile.id) : ''
  dialog.querySelector<HTMLInputElement>('#sync-name')!.value = profile?.name ?? ''
  dialog.querySelector<HTMLInputElement>('#sync-local-root')!.value = profile?.local_root ?? ''
  dialog.querySelector<HTMLInputElement>('#sync-destination')!.value = profile?.destination_root ?? '/Backup'
  dialog.querySelector<HTMLSelectElement>('#sync-mode')!.value = profile?.mode ?? 'backup'
  dialog.querySelector<HTMLInputElement>('#sync-interval')!.value = profile?.interval_seconds ? String(profile.interval_seconds) : ''
  dialog.querySelector<HTMLInputElement>('#sync-schedule-time')!.value = profile?.schedule_time ?? ''
  dialog.querySelector<HTMLInputElement>('#sync-schedule-cron')!.value = profile?.schedule_cron ?? ''
  dialog.querySelector<HTMLInputElement>('#sync-include-patterns')!.value = (profile?.include_patterns ?? []).join(', ')
  dialog.querySelector<HTMLInputElement>('#sync-exclude-patterns')!.value = (profile?.exclude_patterns ?? []).join(', ')
  dialog.querySelector<HTMLInputElement>('#sync-enabled')!.checked = profile?.enabled ?? true
  dialog.querySelector<HTMLInputElement>('#sync-allow-delete')!.checked = profile?.allow_delete ?? false
  dialog.querySelector<HTMLInputElement>('#sync-allow-mass-delete')!.checked = profile?.allow_mass_delete ?? false
  dialog.querySelector<HTMLElement>('[data-sync-form-error]')!.textContent = ''
  dialog.showModal()
}

async function saveSyncProfile() {
  if (!invoke) {
    showNotice(t('notice.actionUnavailable'))
    return
  }
  const dialog = document.querySelector<HTMLDialogElement>('#sync-dialog')
  if (!dialog) return
  const idValue = dialog.querySelector<HTMLInputElement>('#sync-id')?.value ?? ''
  const name = dialog.querySelector<HTMLInputElement>('#sync-name')?.value.trim() ?? ''
  const localRoot = dialog.querySelector<HTMLInputElement>('#sync-local-root')?.value.trim() ?? ''
  const destination = dialog.querySelector<HTMLInputElement>('#sync-destination')?.value.trim() ?? ''
  const mode = dialog.querySelector<HTMLSelectElement>('#sync-mode')?.value ?? 'backup'
  const intervalText = dialog.querySelector<HTMLInputElement>('#sync-interval')?.value.trim() ?? ''
  const scheduleText = dialog.querySelector<HTMLInputElement>('#sync-schedule-time')?.value.trim() ?? ''
  const cronText = dialog.querySelector<HTMLInputElement>('#sync-schedule-cron')?.value.trim() ?? ''
  const includePatterns = (dialog.querySelector<HTMLInputElement>('#sync-include-patterns')?.value ?? '')
    .split(/[\n,]+/).map((value) => value.trim()).filter(Boolean)
  const excludePatterns = (dialog.querySelector<HTMLInputElement>('#sync-exclude-patterns')?.value ?? '')
    .split(/[\n,]+/).map((value) => value.trim()).filter(Boolean)
  const error = dialog.querySelector<HTMLElement>('[data-sync-form-error]')
  if (!name || !localRoot || !destination) {
    if (error) error.textContent = t('settings.sync.invalid')
    return
  }
  const interval = intervalText === '' ? null : Number(intervalText)
  if (interval !== null && (!Number.isInteger(interval) || interval < 1 || interval > 604800)) {
    if (error) error.textContent = t('settings.sync.invalidInterval')
    return
  }
  if (scheduleText !== '' && !/^([01]\d|2[0-3]):[0-5]\d$/.test(scheduleText)) {
    if (error) error.textContent = t('settings.sync.invalidSchedule')
    return
  }
  try {
    await invoke('sync_profile_save', {
      dataDir: await repositoryRoot(),
      id: idValue ? Number(idValue) : null,
      input: {
        name,
        local_root: localRoot,
        destination_root: destination,
        mode,
        allow_delete: dialog.querySelector<HTMLInputElement>('#sync-allow-delete')?.checked ?? false,
        allow_mass_delete: dialog.querySelector<HTMLInputElement>('#sync-allow-mass-delete')?.checked ?? false,
        interval_seconds: interval,
        schedule_time: scheduleText === '' ? null : scheduleText,
        schedule_cron: cronText === '' ? null : cronText,
        include_patterns: includePatterns,
        exclude_patterns: excludePatterns,
        enabled: dialog.querySelector<HTMLInputElement>('#sync-enabled')?.checked ?? true,
      },
    })
    dialog.close()
    showNotice(t('settings.sync.saved'))
    await loadSyncProfiles()
  } catch (err) {
    if (error) error.textContent = friendlyError(err)
  }
}

function confirmDeleteSyncProfile(profile: SyncProfile) {
  openRiskDialog({
    level: 'yellow',
    title: t('settings.sync.deleteTitle'),
    body: t('settings.sync.deleteBody', { name: profile.name }),
    action: t('settings.sync.deleteAction'),
    risk: t('settings.sync.deleteLevel'),
    onConfirm: () => void deleteSyncProfile(profile),
  })
}

async function deleteSyncProfile(profile: SyncProfile) {
  if (!invoke) return
  try {
    await invoke('sync_profile_delete', { dataDir: await repositoryRoot(), id: profile.id })
    showNotice(t('settings.sync.deleted'))
    await loadSyncProfiles()
  } catch (error) {
    showNotice(t('notice.syncActionFailed', { error: friendlyError(error) }))
  }
}

function confirmRunSync(profile: SyncProfile) {
  if (!invoke) {
    showNotice(t('notice.actionUnavailable'))
    return
  }
  if (isMounted()) {
    showNotice(t('notice.mountBlocksWrites'))
    return
  }
  if (!desktopStatus.session?.credentials_loaded) {
    showNotice(t('login.requiredForAction'))
    openLoginDialog()
    return
  }
  const canDelete = profile.allow_delete && profile.mode !== 'backup'
  openRiskDialog({
    level: canDelete ? 'red' : 'yellow',
    title: t('risk.syncRun.title'),
    body: t(canDelete ? 'risk.syncRun.bodyDelete' : 'risk.syncRun.bodySafe'),
    action: t('risk.syncRun.action'),
    risk: t(canDelete ? 'risk.syncRun.levelDelete' : 'risk.syncRun.levelSafe'),
    onConfirm: () => void startSyncRun(profile),
  })
}

async function startSyncRun(profile: SyncProfile) {
  if (!invoke) return
  try {
    await invoke('sync_run_start', {
      dataDir: await repositoryRoot(),
      profile_id: profile.id,
      force_mass_delete: false,
    })
    showNotice(t('settings.sync.runQueued', { name: profile.name }))
    await loadJobs()
  } catch (error) {
    showNotice(t('notice.syncActionFailed', { error: friendlyError(error) }))
  }
}

function openSyncRuns(profile: SyncProfile) {
  const dialog = document.querySelector<HTMLDialogElement>('#sync-runs-dialog')
  if (!dialog) return
  const title = dialog.querySelector<HTMLElement>('[data-sync-runs-title]')
  if (title) title.textContent = `${t('settings.sync.runsTitle')} · ${profile.name}`
  dialog.dataset.profileId = String(profile.id)
  dialog.showModal()
  void loadSyncRuns(profile.id)
}

async function loadSyncRuns(profileId: number) {
  const list = document.querySelector<HTMLElement>('[data-sync-runs-list]')
  if (!list) return
  if (!invoke) {
    list.innerHTML = `<p class="space-empty">${escapeHtml(t('notice.actionUnavailable'))}</p>`
    return
  }
  try {
    const runs = await invoke<SyncRun[]>('sync_runs', { dataDir: await repositoryRoot(), profile_id: profileId })
    if (runs.length === 0) {
      list.innerHTML = `<p class="space-empty">${escapeHtml(t('settings.sync.runsEmpty'))}</p>`
      return
    }
    list.innerHTML = runs.map((run) => {
      const summary = t('settings.sync.runSummary', {
        local: run.local_files,
        remote: run.remote_files,
        uploads: run.uploads,
        downloads: run.downloads,
        remoteDeletes: run.deletes_remote,
        localDeletes: run.deletes_local,
        conflicts: run.conflicts,
      })
      const time = formatTrashTime(run.finished_at ?? run.started_at ?? run.planned_at)
      const meta = `#${run.id} · ${syncStatusLabel(run.status)} · ${time}`
      return `<article class="trash-row" data-sync-run-id="${run.id}">
        <div class="trash-info"><strong>${escapeHtml(meta)}</strong><span>${escapeHtml(summary)}</span><em>${escapeHtml(run.error ?? '')}</em></div>
        <div class="trash-actions"><button class="button secondary" type="button" data-sync-entries="${run.id}">${escapeHtml(t('settings.sync.viewEntries'))}</button></div>
        <div class="sync-entries" data-sync-entries-list="${run.id}" hidden></div>
      </article>`
    }).join('')
    list.querySelectorAll<HTMLButtonElement>('[data-sync-entries]').forEach((button) => button.addEventListener('click', () => {
      const id = Number(button.dataset.syncEntries)
      void toggleSyncRunEntries(id)
    }))
  } catch (error) {
    list.innerHTML = `<p class="space-empty">${escapeHtml(t('notice.syncActionFailed', { error: friendlyError(error) }))}</p>`
  }
}

async function toggleSyncRunEntries(runId: number) {
  if (!invoke) return
  const target = document.querySelector<HTMLElement>(`[data-sync-entries-list="${runId}"]`)
  if (!target) return
  if (!target.hidden) {
    target.hidden = true
    return
  }
  try {
    const entries = await invoke<SyncDiffEntry[]>('sync_run_entries', { dataDir: await repositoryRoot(), run_id: runId })
    if (entries.length === 0) {
      target.innerHTML = `<p class="settings-hint">${escapeHtml(t('settings.sync.runEntriesEmpty'))}</p>`
    } else {
      target.innerHTML = entries.map((entry) => {
        const actionKey = `settings.sync.action.${entry.action}` as Parameters<typeof t>[0]
        const statusKey = `settings.sync.diffStatus.${entry.status}` as Parameters<typeof t>[0]
        const actionLabel = t(actionKey) === actionKey ? entry.action : t(actionKey)
        const statusLabel = t(statusKey) === statusKey ? entry.status : t(statusKey)
        const detail = [actionLabel, statusLabel, entry.relative_path, entry.reason, entry.error].filter(Boolean).join(' · ')
        return `<p class="settings-hint">${escapeHtml(detail)}</p>`
      }).join('')
    }
    target.hidden = false
  } catch (error) {
    target.innerHTML = `<p class="settings-hint">${escapeHtml(friendlyError(error))}</p>`
    target.hidden = false
  }
}

function confirmImportScan(scope: 'saved' | 'chats') {
  if (!invoke) {
    showNotice(t('notice.actionUnavailable'))
    return
  }
  if (isMounted()) {
    showNotice(t('notice.mountBlocksWrites'))
    return
  }
  if (!desktopStatus.session?.credentials_loaded) {
    showNotice(t('login.requiredForAction'))
    openLoginDialog()
    return
  }
  openRiskDialog({
    level: 'yellow',
    title: t('risk.importScan.title'),
    body: t(scope === 'saved' ? 'risk.importScan.bodySaved' : 'risk.importScan.bodyChats'),
    action: t('risk.importScan.action'),
    risk: t('risk.importScan.level'),
    onConfirm: () => void runImportScan(scope),
  })
}

async function runImportScan(scope: 'saved' | 'chats') {
  if (!invoke) return
  try {
    const report = await invoke<{ inserted?: number; updated?: number; statuses_updated?: number }>('import_scan', {
      dataDir: await repositoryRoot(),
      saved: scope === 'saved',
      groups: scope === 'chats',
      channels: scope === 'chats',
      destination: '/Imported',
      maxChats: 20,
      maxMessages: 200,
    })
    showNotice(t('notice.importDone', {
      inserted: report.inserted ?? 0,
      updated: report.updated ?? 0,
      statuses: report.statuses_updated ?? 0,
    }))
    if (document.querySelector<HTMLDialogElement>('#imported-dialog')?.open) await loadImported()
  } catch (error) {
    showNotice(t('notice.importFailed', { error: friendlyError(error) }))
  }
}

function openImportedDialog() {
  if (isMounted()) {
    showNotice(t('notice.mountBlocksWrites'))
    return
  }
  const dialog = document.querySelector<HTMLDialogElement>('#imported-dialog')
  if (!dialog) return
  dialog.showModal()
  void loadImported()
}

async function loadImported() {
  const list = document.querySelector<HTMLElement>('[data-imported-list]')
  if (!list) return
  if (!invoke) {
    list.innerHTML = `<p class="space-empty">${escapeHtml(t('notice.actionUnavailable'))}</p>`
    return
  }
  try {
    const entries = await invoke<ImportedFile[]>('imported_list', { dataDir: await repositoryRoot() })
    renderImported(entries)
  } catch (error) {
    list.innerHTML = `<p class="space-empty">${escapeHtml(t('notice.importFailed', { error: friendlyError(error) }))}</p>`
  }
}

function renderImported(entries: ImportedFile[]) {
  const list = document.querySelector<HTMLElement>('[data-imported-list]')
  if (!list) return
  if (entries.length === 0) {
    list.innerHTML = `<p class="space-empty">${escapeHtml(t('imports.empty'))}</p>`
    return
  }
  list.innerHTML = entries.map((entry) => {
    const kind = t(`imports.kind.${entry.source_kind}` as Parameters<typeof t>[0])
    const statusClass = ['available', 'missing', 'inaccessible'].includes(entry.status) ? entry.status : 'inaccessible'
    const statusLabel = t(`imports.status.${statusClass}` as Parameters<typeof t>[0])
    const metaParts = [kind, entry.source_title, formatBytes(entry.size), t('imports.checkedAt', { time: formatTrashTime(entry.checked_at) })]
    if (entry.content_sha256 && entry.downloaded_at) metaParts.push(t('imports.downloaded', { time: formatTrashTime(entry.downloaded_at) }))
    const meta = metaParts.join(' · ')
    const actions = entry.status === 'available'
      ? `<button class="button secondary" type="button" data-import-download="${entry.id}">${escapeHtml(t('imports.download'))}</button><button class="button secondary" type="button" data-import-download-open="${entry.id}">${escapeHtml(t('imports.downloadOpen'))}</button>`
      : `<button class="button secondary" type="button" data-import-relink="${entry.id}">${escapeHtml(t('imports.relink'))}</button>`
    return `<article class="trash-row" data-import-id="${entry.id}">
      <div class="trash-info"><strong>${escapeHtml(entry.original_name)}</strong><span>${escapeHtml(entry.mapped_path)}</span><em>${escapeHtml(meta)}</em></div>
      <div class="trash-actions"><span class="status ${statusClass}"><span class="status-dot"></span>${escapeHtml(statusLabel)}</span>${entry.last_error ? `<span class="import-error">${escapeHtml(entry.last_error)}</span>` : ''}${actions}</div>
    </article>`
  }).join('')
  list.querySelectorAll<HTMLButtonElement>('[data-import-download]').forEach((button) => button.addEventListener('click', () => {
    const id = Number(button.dataset.importDownload)
    const entry = entries.find((item) => item.id === id)
    if (entry) confirmImportDownload(entry, false)
  }))
  list.querySelectorAll<HTMLButtonElement>('[data-import-download-open]').forEach((button) => button.addEventListener('click', () => {
    const id = Number(button.dataset.importDownloadOpen)
    const entry = entries.find((item) => item.id === id)
    if (entry) confirmImportDownload(entry, true)
  }))
  list.querySelectorAll<HTMLButtonElement>('[data-import-relink]').forEach((button) => button.addEventListener('click', () => {
    const id = Number(button.dataset.importRelink)
    const entry = entries.find((item) => item.id === id)
    if (entry) openRelinkDialog(entry)
  }))
}

function openRelinkDialog(entry: ImportedFile) {
  const dialog = document.querySelector<HTMLDialogElement>('#import-relink-dialog')
  if (!dialog) return
  dialog.dataset.importId = String(entry.id)
  dialog.querySelector<HTMLElement>('[data-relink-name]')!.textContent = entry.original_name
  dialog.querySelector<HTMLInputElement>('#relink-chat')!.value = String(entry.chat_id)
  dialog.querySelector<HTMLInputElement>('#relink-message')!.value = String(entry.message_id)
  dialog.querySelector<HTMLInputElement>('#relink-file')!.value = String(entry.file_id)
  dialog.querySelector<HTMLElement>('[data-relink-error]')!.textContent = ''
  dialog.showModal()
}

async function saveImportRelink() {
  if (!invoke) return
  const dialog = document.querySelector<HTMLDialogElement>('#import-relink-dialog')
  if (!dialog) return
  const id = Number(dialog.dataset.importId)
  const chat = Number(dialog.querySelector<HTMLInputElement>('#relink-chat')?.value.trim())
  const message = Number(dialog.querySelector<HTMLInputElement>('#relink-message')?.value.trim())
  const fileId = Number(dialog.querySelector<HTMLInputElement>('#relink-file')?.value.trim())
  const error = dialog.querySelector<HTMLElement>('[data-relink-error]')
  if (!Number.isInteger(chat) || chat === 0 || !Number.isInteger(message) || message <= 0 || !Number.isInteger(fileId) || fileId <= 0) {
    if (error) error.textContent = t('imports.relinkInvalid')
    return
  }
  try {
    await invoke('imported_relink', { dataDir: await repositoryRoot(), id, chat_id: chat, message_id: message, file_id: fileId })
    dialog.close()
    showNotice(t('imports.relinked'))
    await loadImported()
  } catch (err) {
    if (error) error.textContent = friendlyError(err)
  }
}

function confirmImportDownload(entry: ImportedFile, openAfter: boolean) {
  if (!invoke || !saveFile) {
    showNotice(t('notice.actionUnavailable'))
    return
  }
  if (isMounted()) {
    showNotice(t('notice.mountBlocksWrites'))
    return
  }
  if (!desktopStatus.session?.credentials_loaded) {
    showNotice(t('login.requiredForAction'))
    openLoginDialog()
    return
  }
  openRiskDialog({
    level: 'yellow',
    title: t('risk.importDownload.title'),
    body: t('risk.importDownload.body'),
    action: t('risk.importDownload.action'),
    risk: t('risk.importDownload.level'),
    onConfirm: () => void downloadImportTo(entry, openAfter),
  })
}

async function downloadImportTo(entry: ImportedFile, openAfter: boolean) {
  if (!invoke || !saveFile) return
  const destination = await saveFile({ defaultPath: entry.original_name })
  if (!destination) return
  try {
    await invoke('imported_download', { dataDir: await repositoryRoot(), id: entry.id, destination })
    showNotice(t('notice.importDownloaded', { name: entry.original_name }))
    if (openAfter) {
      try {
        await invoke('reveal_local_path', { path: destination })
      } catch (error) {
        showNotice(t('notice.importOpenFailed', { error: friendlyError(error) }))
      }
    }
    await loadImported()
  } catch (error) {
    showNotice(t('notice.importDownloadFailed', { error: friendlyError(error) }))
  }
}

function openTrashDialog() {
  if (isMounted()) {
    showNotice(t('notice.mountBlocksWrites'))
    return
  }
  const dialog = document.querySelector<HTMLDialogElement>('#trash-dialog')
  if (!dialog) return
  dialog.showModal()
  void loadTrash()
}

function formatTrashTime(seconds: number) {
  try {
    return new Date(seconds * 1000).toLocaleString(getLocale())
  } catch {
    return new Date(seconds * 1000).toISOString()
  }
}

async function loadTrash() {
  const list = document.querySelector<HTMLElement>('[data-trash-list]')
  if (!list) return
  if (!invoke) {
    list.innerHTML = `<p class="space-empty">${escapeHtml(t('notice.actionUnavailable'))}</p>`
    return
  }
  try {
    const entries = await invoke<TrashEntry[]>('trash_list', { dataDir: await repositoryRoot() })
    renderTrash(entries)
  } catch (error) {
    list.innerHTML = `<p class="space-empty">${escapeHtml(t('notice.trashLoadFailed', { error: friendlyError(error) }))}</p>`
  }
}

function renderTrash(entries: TrashEntry[]) {
  const list = document.querySelector<HTMLElement>('[data-trash-list]')
  if (!list) return
  const emptyButton = document.querySelector<HTMLButtonElement>('[data-trash-empty]')
  if (emptyButton) emptyButton.disabled = entries.length === 0
  if (entries.length === 0) {
    list.innerHTML = `<p class="space-empty">${escapeHtml(t('trash.empty'))}</p>`
    return
  }
  list.innerHTML = entries.map((entry) => {
    const kind = entry.kind === 'directory' ? t('trash.kind.directory') : t('trash.kind.file')
    const meta = [kind, entry.kind === 'file' ? formatBytes(entry.size) : null, t('trash.deletedAt', { time: formatTrashTime(entry.deleted_at) })].filter(Boolean).join(' · ')
    return `<article class="trash-row" data-trash-id="${entry.id}">
      <div class="trash-info"><strong>${escapeHtml(entry.name)}</strong><span>${escapeHtml(entry.original_path)}</span><em>${escapeHtml(meta)}</em></div>
      <div class="trash-actions">
        <button class="button secondary" type="button" data-trash-restore="${entry.id}">${escapeHtml(t('trash.restore'))}</button>
        <button class="button secondary" type="button" data-trash-copy="${entry.id}">${escapeHtml(t('trash.restoreCopy'))}</button>
        <button class="button danger" type="button" data-trash-delete="${entry.id}">${escapeHtml(t('trash.delete'))}</button>
      </div>
    </article>`
  }).join('')
  list.querySelectorAll<HTMLButtonElement>('[data-trash-restore]').forEach((button) => button.addEventListener('click', () => {
    const id = Number(button.dataset.trashRestore)
    const entry = entries.find((item) => item.id === id)
    if (entry) void restoreTrashEntry(entry)
  }))
  list.querySelectorAll<HTMLButtonElement>('[data-trash-copy]').forEach((button) => button.addEventListener('click', () => {
    const id = Number(button.dataset.trashCopy)
    const entry = entries.find((item) => item.id === id)
    if (entry) confirmRestoreTrashCopy(entry)
  }))
  list.querySelectorAll<HTMLButtonElement>('[data-trash-delete]').forEach((button) => button.addEventListener('click', () => {
    const id = Number(button.dataset.trashDelete)
    const entry = entries.find((item) => item.id === id)
    if (entry) confirmDeleteTrashEntry(entry)
  }))
}

async function restoreTrashEntry(entry: TrashEntry, destination?: string) {
  if (!invoke) return
  try {
    const outcome = await invoke<{ path: string }>('trash_restore', { dataDir: await repositoryRoot(), id: entry.id, destination: destination ?? null })
    showNotice(t('notice.trashRestored', { path: outcome.path }))
    await Promise.all([loadTrash(), loadLocalCatalogue(true), loadDesktopStatus()])
  } catch (error) {
    showNotice(t('notice.trashRestoreFailed', { error: friendlyError(error) }))
  }
}

function confirmRestoreTrashCopy(entry: TrashEntry) {
  openRiskDialog({
    level: 'yellow',
    title: t('risk.restoreTrash.title'),
    body: t('risk.restoreTrash.body'),
    action: t('risk.restoreTrash.action'),
    risk: t('risk.restoreTrash.level'),
    input: { label: t('risk.restoreTrash.label'), placeholder: t('risk.restoreTrash.placeholder'), required: true },
    onConfirm: (value) => {
      if (value) void restoreTrashEntry(entry, value)
    },
  })
}

function confirmDeleteTrashEntry(entry: TrashEntry) {
  openRiskDialog({
    level: 'red',
    badge: t('risk.redLocal.badge'),
    ackText: t('risk.localAck'),
    title: t('risk.trashDelete.title'),
    body: t('risk.trashDelete.body'),
    action: t('risk.trashDelete.action'),
    risk: t('risk.trashDelete.level'),
    onConfirm: () => void emptyTrash(entry.id),
  })
}

function confirmEmptyTrash() {
  openRiskDialog({
    level: 'red',
    badge: t('risk.redLocal.badge'),
    ackText: t('risk.localAck'),
    title: t('risk.trashEmpty.title'),
    body: t('risk.trashEmpty.body'),
    action: t('risk.trashEmpty.action'),
    risk: t('risk.trashEmpty.level'),
    onConfirm: () => void emptyTrash(),
  })
}

async function emptyTrash(id?: number) {
  if (!invoke) return
  try {
    const result = await invoke<{ removed: number }>('trash_empty', { dataDir: await repositoryRoot(), id: id ?? null })
    if (result.removed === 0) showNotice(t('notice.trashEmptyAlready'))
    else showNotice(t('notice.trashEmptied', { count: result.removed }))
    await Promise.all([loadTrash(), loadLocalCatalogue(true)])
  } catch (error) {
    showNotice(t('notice.trashEmptyFailed', { error: friendlyError(error) }))
  }
}

// ---------------------------------------------------------------------------
// Polling and events
// ---------------------------------------------------------------------------

async function refreshAll() {
  await Promise.allSettled([loadLocalCatalogue(), loadRemoteCatalogue(), loadDesktopStatus(), loadJobs()])
}

function startPolling() {
  if (!invoke) return
  window.setInterval(() => {
    if (document.hidden) return
    void loadJobs()
    statusPollCounter += 1
    if (statusPollCounter % 5 === 0) void loadDesktopStatus()
  }, 900)
}

function bindTauriEvents() {
  if (!listenEvent) return
  void listenEvent<{ kind: string; prompt?: string; link?: string; svg?: string; user_id?: number; code?: string; error?: string }>('login-event', (event) => handleLoginEvent(event.payload))
  void listenEvent<unknown>('remote-job-updated', () => void loadJobs())
  void listenEvent<{ code?: string; mountpoint?: string; message?: string }>('desktop-notice', (event) => {
    const payload = event.payload
    if (payload.code === 'mount_started') showNotice(t('notice.mountStarted', { drive: payload.mountpoint ?? '' }))
    else if (payload.code === 'unmounted') showNotice(t('notice.mountStopped'))
    else if (payload.code === 'mount_failed') showNotice(t('notice.mountFailed', { error: friendlyError(payload.message ?? '') }))
    else if (payload.code === 'unmount_failed') showNotice(t('notice.unmountFailed', { error: payload.message ?? '' }))
    void loadDesktopStatus()
  })
  window.matchMedia?.('(prefers-color-scheme: dark)').addEventListener?.('change', () => {
    if (uiSettings.theme === 'system') applyTheme()
  })
}

async function boot() {
  await loadUiSettings()
  currentLocale = resolveLocale(uiSettings.locale)
  setLocale(currentLocale)
  applyDocumentLocale()
  applyTheme()
  render()
  bindInteractions()
  bindTauriEvents()
  await refreshAll()
  startPolling()
  if (uiSettings.update_manifest && uiSettings.update_public_key) void checkUpdate(true)
}

void boot()
