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
  | 'trash'
  | 'refresh'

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
  local_sha256?: string | null
  remote_sha256?: string | null
  remote_content_sha256?: string | null
  remote_chat_id?: number | null
  remote_message_id?: number | null
  remote_multipart?: boolean | null
  status: string
  error?: string | null
}

type SyncPlan = { run: SyncRun; entries: SyncDiffEntry[] }
type SyncConflictResolutionValue = 'keep_local' | 'keep_remote' | 'both'
type PendingSyncConflict = {
  profile_id: number
  profile_name: string
  profile_mode: SyncProfile['mode']
  run_id: number
  planned_at: number
  entry: SyncDiffEntry
  resolution: 'keep_local' | 'keep_remote' | null
  local_modified_at: number | null
  remote_version: number | null
}
type SyncConflictHistoryItem = {
  id: number
  profile_id: number
  profile_name: string
  kind: string
  relative_path: string | null
  run_id: number | null
  details: string
  created_at: number
}
type SyncConflictCenter = { pending: PendingSyncConflict[]; history: SyncConflictHistoryItem[] }

type LocalTask = { id: number; path: string; size: number; state: string; completed_chunks: number; last_error?: string | null }
type LocalTaskItem = {
  id: number
  path: string
  size: number
  sha256: string
  chunk_size: number
  state: 'queued' | 'uploading' | 'paused' | 'failed' | 'completed' | 'cancelled'
  completed_chunks: number
  last_error?: string | null
  source: string
  processed_bytes: number
  total_chunks: number
}
type TaskStatusFilter = 'all' | 'active' | 'paused' | 'failed' | 'completed' | 'cancelled'
type TaskSourceFilter = 'all' | 'remote' | 'local'
type TaskCounts = { all: number; active: number; paused: number; failed: number; completed: number; cancelled: number }
type TaskPage = { items: LocalTaskItem[]; offset: number; limit: number; total: number; counts: TaskCounts; running: number[] }
type MainPage = 'files' | 'tasks' | 'trash' | 'sync' | 'recent' | 'search' | 'recovery'
type FileVersionTimeline = {
  path: string
  remote: RemoteVersion[]
  trash: TrashEntry[]
  staged?: { id: number; path: string; size: number; state: string; updated_at: number } | null
}
type SearchScope = 'all' | 'local' | 'remote' | 'imported'
type FileResultSource = 'local' | 'remote' | 'imported'
type FileResultItem = {
  source: FileResultSource
  name: string
  path: string
  size?: number | null
  staging_state?: string | null
  version?: number | null
  import_id?: number | null
  source_title?: string | null
  status?: string | null
  timestamp?: number | null
  last_at?: number | null
  last_action?: string | null
}
type GlobalSearchPage = {
  query: string
  scope: SearchScope
  offset: number
  limit: number
  total: number
  local_total: number
  remote_total: number
  imported_total: number
  items: FileResultItem[]
}
type RecentFilePage = { offset: number; limit: number; total: number; items: FileResultItem[] }
type LocalCatalogueItem = { name: string; path: string; kind: 'folder' | 'file'; size?: number; staging_state?: string }
type LocalDirectoryPage = { path: string; offset: number; limit: number; total: number; items: LocalCatalogueItem[] }
type LocalSearchResults = { query: string; limit: number; total: number; items: LocalCatalogueItem[] }
type LocalOverview = { directories: number; files: number; staging: number; tasks: number; completed_tasks: number; task_items: LocalTask[] }

type RemoteSpace = { space_id: string; account_id: number; chat_id: number; directory_count: number }
type DirectoryBinding = { space_id: string; directory_id: string; name: string; logical_path: string; chat_id: number; topic_id: number; account_id: number }
type RemoteVersion = { path: string; version: number; chat_id: number; message_id: number; sha256: string; content_sha256: string; multipart: boolean; encrypted?: boolean }

type UiSettings = {
  locale: 'auto' | 'zh-CN' | 'en'
  theme: 'system' | 'light' | 'dark'
  close_to_tray: boolean
  mountpoint: string
  tdlib_path: string
  auto_start: boolean
  auto_mount: boolean
  file_view: 'list' | 'grid'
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
  auto_start: false,
  auto_mount: false,
  file_view: 'list',
}

let uiSettings: UiSettings = { ...defaultUiSettings }
let currentLocale: LocaleTag = 'zh-CN'
let bannerDismissed = false
let bannerKey = ''
let loginState: LoginState = { active: false, mode: 'qr' }
let rangeTarget: FileRow | undefined
let syncProfiles: SyncProfile[] = []
let syncPreview: { profileId: number; plan: SyncPlan } | null = null
let syncConflictCenter: SyncConflictCenter = { pending: [], history: [] }
let recentFilePage: RecentFilePage | null = null
let recentFileOffset = 0
let recentFileSignature = ''
let recentFileToken = 0
const RECENT_FILE_PAGE_SIZE = 30
let globalSearchScope: SearchScope = 'all'
let globalSearchQuery = ''
let globalSearchPage: GlobalSearchPage | null = null
let globalSearchOffset = 0
let globalSearchSignature = ''
let globalSearchToken = 0
let globalSearchTimer: number | undefined
const GLOBAL_SEARCH_PAGE_SIZE = 50
let versionTimeline: FileVersionTimeline | null = null
let timelinePath = ''
let timelineToken = 0
let snapshotWatches: SyncSnapshotWatch[] = []
let auditSchedules: BackupAuditSchedule[] = []
let winfspStatus: WinfspStatus = {}
let vcRuntimeStatus: VcRuntimeStatus = {}
let dependencyStatus: DependencyStatus = {}
let dependencyNoticeDismissed = false
let dependencyNoticeSignature = ''

let localTasks: LocalTask[] = []
let localTaskTotal = 0
let localTaskCompleted = 0
let jobs: RemoteJob[] = []
// Unified main-area navigation: the files browser stays mounted while the
// task center and trash page replace it inside <main>.
let activeMainPage: MainPage = 'files'
const TASK_PAGE_SIZE = 25
const TASK_STATUS_FILTERS: TaskStatusFilter[] = ['all', 'active', 'paused', 'failed', 'completed', 'cancelled']
let taskPage: TaskPage | null = null
let taskStatusFilter: TaskStatusFilter = 'all'
let taskSourceFilter: TaskSourceFilter = 'all'
let taskLocalOffset = 0
let taskLoadToken = 0
let taskLocalSignature = ''
let taskRemoteSignature = ''
let taskEmptySignature = ''
let trashEntries: TrashEntry[] | null = null
let trashPageSignature = ''
let desktopStatus: DesktopStatus = {}
let remoteSpaces: RemoteSpace[] = []
let remoteBindings: DirectoryBinding[] = []
let remoteVersions: RemoteVersion[] = []
let activeSpaceId: string | undefined
// Local browsing is backed by SQLite pages instead of a full in-memory copy of
// the catalogue: localDirectory holds only the rendered window of the current
// directory, and localSearch holds the current global local filename search.
const LOCAL_PAGE_SIZE = 100
const LOCAL_SEARCH_LIMIT = 50
let localDirectory: { path: string; offset: number; total: number; items: FileRow[] } = { path: '/', offset: 0, total: 0, items: [] }
let localSearch: { query: string; total: number; items: FileRow[] } = { query: '', total: 0, items: [] }
let currentLocalView: 'directory' | 'search' = 'directory'
let localViewToken = 0
let localSearchTimer: number | undefined
// Remote rows stay in memory so remote space browsing is unchanged.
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
  trash: '<path d="M4 6.5h16"/><path d="M9 6.5V4.5h6v2"/><path d="m6.5 6.5.9 12.5h9.2l.9-12.5"/><path d="M10 10v6M14 10v6"/>',
  refresh: '<path d="M20 12a8 8 0 1 1-2.35-5.65L20 8.5"/><path d="M20 4v4.5h-4.5"/>',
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
  if (element && element.textContent !== text) element.textContent = text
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
  // Snapshot at call time: resolving repositoryRoot() is asynchronous, and a
  // later UI change must not rewrite the payload of an earlier save.
  const snapshot = { ...uiSettings }
  if (!invoke) {
    localStorage.setItem('tele-drive-ui', JSON.stringify(snapshot))
    return true
  }
  try {
    await invoke('save_ui_settings', { dataDir: await repositoryRoot(), settings: snapshot })
    return true
  } catch (error) {
    showNotice(t('notice.settingsFailed', { error: friendlyError(error) }))
    return false
  }
}

// ---------------------------------------------------------------------------
// Data loading
// ---------------------------------------------------------------------------

function stagedLabel(state: string) {
  const key = `table.staged${state.charAt(0).toUpperCase()}${state.slice(1)}` as Parameters<typeof t>[0]
  const label = t(key)
  return label === key ? state : label
}

function localDirectoryRow(item: LocalCatalogueItem): FileRow {
  if (item.kind === 'folder') {
    return {
      name: item.name,
      path: item.path,
      kind: 'folder',
      modified: t('table.localDir'),
      size: t('table.sizeUnknown'),
      status: 'synced',
    }
  }
  const kind = item.path.toLowerCase().endsWith('.mp4') ? 'video' : 'file'
  const size = formatBytes(item.size ?? 0)
  if (item.staging_state) {
    const state = item.staging_state
    const status = state === 'failed' ? 'failed' : state === 'uploaded' ? 'synced' : 'pending'
    return {
      name: item.name,
      path: item.path,
      kind,
      modified: stagedLabel(state),
      size,
      status,
      stagingState: state,
    }
  }
  return { name: item.name, path: item.path, kind, modified: t('table.localFile'), size, status: 'synced' }
}

function resetLocalView(path: string) {
  localDirectory = { path, offset: 0, total: 0, items: [] }
  localSearch = { query: '', total: 0, items: [] }
  currentLocalView = 'directory'
  visibleRows = []
}

async function loadLocalDirectory(path: string, offset = 0, render = true) {
  if (!invoke) return false
  const token = ++localViewToken
  try {
    const page = await invoke<LocalDirectoryPage>('local_directory_page', {
      dataDir: await repositoryRoot(),
      path,
      offset,
      limit: LOCAL_PAGE_SIZE,
    })
    if (token !== localViewToken) return false
    localDirectory = {
      path: page.path || path,
      offset: page.offset,
      total: page.total,
      items: (page.items ?? []).map(localDirectoryRow),
    }
    if (render && !activeSpaceId) {
      currentLocalView = 'directory'
      visibleRows = localDirectory.items
      updateRows()
    }
    return true
  } catch (error) {
    if (token === localViewToken) showNotice(t('notice.localError', { error: friendlyError(error) }))
    return false
  }
}

// Local filename search is global across the local catalogue (top
// LOCAL_SEARCH_LIMIT matches by basename), matching the Wiki top-50 search
// metric instead of filtering only the currently rendered directory rows.
// Remote space views keep their existing DOM filtering behaviour.
async function loadLocalSearch(query: string, render = true) {
  if (!invoke) return false
  const token = ++localViewToken
  try {
    const result = await invoke<LocalSearchResults>('local_search_files', {
      dataDir: await repositoryRoot(),
      query,
      limit: LOCAL_SEARCH_LIMIT,
    })
    if (token !== localViewToken) return false
    localSearch = {
      query: result.query || query,
      total: result.total,
      items: (result.items ?? []).map(localDirectoryRow),
    }
    if (render && !activeSpaceId) {
      currentLocalView = 'search'
      visibleRows = localSearch.items
      updateRows()
    }
    return true
  } catch (error) {
    if (token === localViewToken) showNotice(t('notice.localError', { error: friendlyError(error) }))
    return false
  }
}

async function loadLocalCatalogue(quiet = false) {
  if (!invoke) {
    localTasks = []
    localTaskTotal = 0
    localTaskCompleted = 0
    resetLocalView(currentPath)
    applyDirectoryFilter()
    return
  }
  try {
    const dataDir = await repositoryRoot()
    const overview = await invoke<LocalOverview>('local_overview', { dataDir, taskLimit: 6 })
    localTasks = overview.task_items ?? []
    localTaskTotal = overview.tasks ?? 0
    localTaskCompleted = overview.completed_tasks ?? 0
    const searchInput = document.querySelector<HTMLInputElement>('#file-search')?.value.trim() ?? ''
    if (!activeSpaceId) {
      if (searchInput) await loadLocalSearch(searchInput)
      else await loadLocalDirectory(currentPath, 0)
    } else {
      updateRows()
    }
    if (!quiet) {
      if ((overview.files ?? 0) === 0 && (overview.directories ?? 0) === 0 && (overview.staging ?? 0) === 0) {
        showNotice(t('notice.localEmpty'))
      } else {
        showNotice(t('notice.localLoaded', { files: overview.files, dirs: overview.directories, tasks: overview.tasks }))
      }
    }
  } catch (error) {
    if (!quiet) showNotice(t('notice.localError', { error: friendlyError(error) }))
  }
}

// Remote space rows are still derived in memory from remote_catalogue.
function childrenOf(path: string) {
  const prefix = path === '/' ? '/' : `${path}/`
  const intermediate = { modified: t('table.remoteDir'), status: 'remote' as const, remote: true }
  const children = new Map<string, FileRow>()
  for (const row of remoteRows) {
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
  if (activeSpaceId) {
    visibleRows = childrenOf(currentPath)
    updateViewMode()
    updateRows()
    renderBreadcrumb()
    return
  }
  updateViewMode()
  renderBreadcrumb()
  if (!invoke) {
    resetLocalView(currentPath)
    updateRows()
    return
  }
  const typed = document.querySelector<HTMLInputElement>('#file-search')?.value.trim() ?? ''
  if (typed) {
    currentLocalView = 'search'
    void loadLocalSearch(typed)
    return
  }
  resetLocalView(currentPath)
  updateRows()
  void loadLocalDirectory(currentPath, 0)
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
  window.clearTimeout(localSearchTimer)
  const search = document.querySelector<HTMLInputElement>('#file-search')
  if (search) search.value = ''
  localSearch = { query: '', total: 0, items: [] }
  currentLocalView = 'directory'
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
    if (activeMainPage === 'tasks') renderTaskCenter()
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
    if (activeMainPage === 'tasks') renderTaskCenter()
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
    if (activeSpaceId) {
      summary.textContent = t('summary.remote', { count: visibleRows.length })
    } else if (!invoke) {
      summary.textContent = t('summary.preview')
    } else if (currentLocalView === 'search' && localSearch.query) {
      summary.textContent = t('summary.localSearch', { shown: visibleRows.length, total: localSearch.total })
    } else {
      summary.textContent = t('summary.local', { count: localDirectory.total, completed: localTaskCompleted })
    }
  }
  const globalSearchLink = document.querySelector<HTMLButtonElement>('[data-open-global-search]')
  if (globalSearchLink) {
    globalSearchLink.hidden = !(Boolean(invoke) && !activeSpaceId && currentLocalView === 'search' && Boolean(localSearch.query))
  }
  renderPager()
  updateSelection()
  updateTransfers()
}

function renderPager() {
  const pager = document.querySelector<HTMLElement>('[data-pager]')
  if (!pager) return
  const localDirectoryView = invoke !== undefined && !activeSpaceId && currentLocalView === 'directory'
  if (!localDirectoryView) {
    pager.hidden = true
    pager.style.display = 'none'
    return
  }
  pager.hidden = false
  pager.style.display = 'flex'
  const total = localDirectory.total
  const start = total === 0 ? 0 : localDirectory.offset + 1
  const end = Math.min(localDirectory.offset + localDirectory.items.length, total)
  setText('[data-page-status]', t('pagination.range', { start, end, total }))
  const prev = pager.querySelector<HTMLButtonElement>('[data-page-prev]')
  const next = pager.querySelector<HTMLButtonElement>('[data-page-next]')
  if (prev) prev.disabled = localDirectory.offset <= 0 || total === 0
  if (next) next.disabled = total === 0 || localDirectory.offset + localDirectory.items.length >= total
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
  refreshNavTaskCount()
}

function fileViewMode(): 'list' | 'grid' {
  return uiSettings.file_view === 'grid' ? 'grid' : 'list'
}

function applyFileViewMode() {
  const mode = fileViewMode()
  const wrapper = document.querySelector<HTMLElement>('[data-main-panel="files"] .table-wrapper')
  if (wrapper) wrapper.classList.toggle('is-grid', mode === 'grid')
  document.querySelectorAll<HTMLButtonElement>('[data-file-view]').forEach((button) => {
    const active = button.dataset.fileView === mode
    button.classList.toggle('active', active)
    button.setAttribute('aria-pressed', String(active))
  })
}

function setFileViewMode(mode: 'list' | 'grid') {
  if (fileViewMode() === mode) {
    showNotice(t(mode === 'grid' ? 'notice.gridAlready' : 'notice.listAlready'))
    return
  }
  uiSettings.file_view = mode
  applyFileViewMode()
  void persistUiSettings()
  showNotice(t(mode === 'grid' ? 'notice.gridApplied' : 'notice.listApplied'))
}

// The sidebar badge always reflects every local task (localTaskTotal is kept in
// sync with task_page counts while the Task Center is active) plus remote jobs.
function refreshNavTaskCount() {
  setText('#nav-task-count', String(localTaskTotal + jobs.length))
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
    <div class="progress-track ${running && total === 0 ? 'indeterminate' : ''}"><span${running && total === 0 ? '' : ` style="width:${percent}%"`}></span></div>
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
  count.textContent = t('transfers.count', { local: localTaskTotal, remote: jobs.length })
  const localMarkup = localTasks.slice(0, 6).map(renderLocalTask).join('')
  const remoteMarkup = jobs.slice(0, 8).map(renderRemoteJob).join('')
  const sections: string[] = []
  if (remoteMarkup) sections.push(`<p class="drawer-section">${escapeHtml(t('transfers.remoteSection'))}</p>${remoteMarkup}`)
  if (localMarkup) sections.push(`<p class="drawer-section">${escapeHtml(t('transfers.localSection'))}</p>${localMarkup}`)
  const body = drawer.querySelector('.transfer-body')
  if (body) body.innerHTML = sections.join('') || `<div class="drawer-empty"><span class="empty-state-icon">${icon('transfer')}</span><p>${escapeHtml(t('transfers.empty'))}</p></div>`
  body?.querySelectorAll<HTMLButtonElement>('[data-run-task]').forEach((button) => button.addEventListener('click', () => void runTask(Number(button.dataset.runTask))))
  body?.querySelectorAll<HTMLButtonElement>('[data-cancel-task]').forEach((button) => button.addEventListener('click', () => requestCancelLocalTask(Number(button.dataset.cancelTask))))
  body?.querySelectorAll<HTMLButtonElement>('[data-cancel-job]').forEach((button) => button.addEventListener('click', () => requestCancelJob(button.dataset.cancelJob ?? '')))
  body?.querySelectorAll<HTMLButtonElement>('[data-retry-job]').forEach((button) => button.addEventListener('click', () => requestRetryJob(button.dataset.retryJob ?? '')))
  updateSelection()
}

// Shared yellow-risk confirmations so the transfer drawer and the full-screen
// Task Center behave identically for the same remote job.
function requestCancelJob(jobId: string) {
  if (!jobId) return
  openRiskDialog({
    level: 'yellow',
    title: t('risk.cancelRemote.title'),
    body: t('risk.cancelRemote.body'),
    action: t('risk.cancelRemote.action'),
    risk: t('risk.cancelRemote.level'),
    onConfirm: () => void cancelJob(jobId),
  })
}

function requestRetryJob(jobId: string) {
  if (!jobId) return
  openRiskDialog({
    level: 'yellow',
    title: t('risk.retryRemote.title'),
    body: t('risk.retryRemote.body'),
    action: t('risk.retryRemote.action'),
    risk: t('risk.retryRemote.level'),
    onConfirm: () => void retryJob(jobId),
  })
}

function requestCancelLocalTask(taskId: number) {
  if (!Number.isFinite(taskId)) return
  openRiskDialog({
    level: 'yellow',
    title: t('risk.cancelLocal.title'),
    body: t('risk.cancelLocal.body'),
    action: t('risk.cancelLocal.action'),
    risk: t('risk.cancelLocal.level'),
    onConfirm: () => void cancelTask(taskId),
  })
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

// Background task commands return as soon as the worker is signalled, so the
// drawer no longer blocks on a full run. task_retry requeues failed/cancelled
// tasks (keeping verified chunks); task_start starts or resumes everything else.
async function refreshTaskSurfaces() {
  const work: Promise<unknown>[] = [loadLocalCatalogue(true), loadJobs()]
  if (activeMainPage === 'tasks') work.push(loadTaskCenter(true))
  await Promise.all(work)
}

async function runTask(taskId: number) {
  if (!invoke) return
  const state = localTasks.find((task) => task.id === taskId)?.state ?? 'queued'
  const command = state === 'failed' || state === 'cancelled' ? 'task_retry' : 'task_start'
  try {
    await invoke(command, { dataDir: await repositoryRoot(), taskId })
    showNotice(command === 'task_retry' ? t('taskCenter.retryRequested') : t('taskCenter.startRequested'))
    await refreshTaskSurfaces()
  } catch (error) {
    showNotice(t('notice.localTaskFailed', { error: friendlyError(error) }))
    await refreshTaskSurfaces()
  }
}

async function cancelTask(taskId: number) {
  if (!invoke) return
  try {
    await invoke('task_cancel', { dataDir: await repositoryRoot(), taskId })
    showNotice(t('notice.localCancelled'))
    await refreshTaskSurfaces()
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
    <th scope="row"><label class="file-name"><input type="checkbox" aria-label="${escapeHtml(t('actions.selectRow', { name: row.name }))}" />${rowIcon(row)}${row.kind === 'folder' ? `<button class="folder-link" type="button" data-open-folder="${path}" aria-label="${escapeHtml(t('actions.openFolder', { name: row.name }))}" title="${name}">${name}</button>` : `<span title="${name}">${name}</span>`}</label></th>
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
        <button class="setting-button" type="button" data-file-action="versions">${escapeHtml(t('fileActions.versions'))}<span>${escapeHtml(t('fileActions.versionsSub'))}</span></button>
      </div>`
    body.querySelector<HTMLButtonElement>('[data-file-action="preview"]')?.addEventListener('click', () => { dialog.close(); void openPreview(row) })
    body.querySelector<HTMLButtonElement>('[data-file-action="download"]')?.addEventListener('click', () => { dialog.close(); confirmDownloadRemote(row) })
    body.querySelector<HTMLButtonElement>('[data-file-action="explorer"]')?.addEventListener('click', () => { dialog.close(); confirmOpenRemote(row) })
    body.querySelector<HTMLButtonElement>('[data-file-action="range"]')?.addEventListener('click', () => { dialog.close(); openRangeDialog(row) })
    body.querySelector<HTMLButtonElement>('[data-file-action="versions"]')?.addEventListener('click', () => { dialog.close(); openVersionTimeline(row.path) })
  } else {
    const canUpload = row.stagingState !== undefined && row.stagingState !== 'uploaded'
    body.innerHTML = `<div class="settings-inline">
      <button class="setting-button" type="button" data-file-action="local">${escapeHtml(t('fileActions.localOpen'))}<span>${escapeHtml(t('fileActions.localOpenSub'))}</span></button>
      ${canUpload ? `<button class="setting-button" type="button" data-file-action="upload-pending">${escapeHtml(t('fileActions.uploadPending'))}<span>${escapeHtml(t('fileActions.uploadPendingSub'))}</span></button>` : ''}
      <button class="setting-button" type="button" data-file-action="versions">${escapeHtml(t('fileActions.versions'))}<span>${escapeHtml(t('fileActions.versionsSub'))}</span></button>
    </div>`
    body.querySelector<HTMLButtonElement>('[data-file-action="local"]')?.addEventListener('click', () => { dialog.close(); void openLocalInExplorer(row) })
    body.querySelector<HTMLButtonElement>('[data-file-action="upload-pending"]')?.addEventListener('click', () => { dialog.close(); confirmPendingUpload(row) })
    body.querySelector<HTMLButtonElement>('[data-file-action="versions"]')?.addEventListener('click', () => { dialog.close(); openVersionTimeline(row.path) })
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
  void invoke('record_recent_file', {
    dataDir,
    path: row.path,
    source: row.remote ? 'remote' : 'local',
    action: 'preview',
  }).catch(() => {})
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
  // Re-populate the visible main page in the new locale without leaving it.
  if (activeMainPage === 'tasks') void loadTaskCenter()
  else if (activeMainPage === 'trash') void loadTrash()
  else if (activeMainPage === 'sync') void loadSyncCenter()
  else if (activeMainPage === 'recent') void loadRecentFiles()
  else if (activeMainPage === 'search') void runGlobalSearch()
  else if (activeMainPage === 'recovery') {
    void loadTimelineOptions()
    void loadRecoveryAuditPreview()
    void loadMigrationJobs()
    if (timelinePath) void loadVersionTimeline(timelinePath)
  }
}

// ---------------------------------------------------------------------------
// Unified main pages: files, task center, trash
// ---------------------------------------------------------------------------

function applyMainPageVisibility() {
  document.querySelectorAll<HTMLElement>('[data-main-panel]').forEach((panel) => {
    panel.hidden = panel.dataset.mainPanel !== activeMainPage
  })
  document.querySelectorAll<HTMLAnchorElement>('[data-main-nav]').forEach((link) => {
    const active = link.dataset.mainNav === activeMainPage
    link.classList.toggle('active', active)
    if (active) link.setAttribute('aria-current', 'page')
    else link.removeAttribute('aria-current')
  })
}

function switchMainPage(page: MainPage, options?: { load?: boolean }) {
  activeMainPage = page
  applyMainPageVisibility()
  if (options?.load === false) return
  if (page === 'files') {
    void loadLocalCatalogue(true)
  } else if (page === 'tasks') {
    void loadJobs()
    void loadTaskCenter()
  } else if (page === 'trash') {
    void loadTrash()
  } else if (page === 'sync') {
    void loadSyncCenter()
  } else if (page === 'recent') {
    void loadRecentFiles()
  } else if (page === 'search') {
    void runGlobalSearch()
  } else if (page === 'recovery') {
    void loadTimelineOptions()
    void loadRecoveryAuditPreview()
    void loadMigrationJobs()
  }
}

// The local task list is server-paginated by status: the backend applies the
// status filter over every local task and returns aggregate counts. Remote jobs
// are already polled in memory, so statuses are matched client-side and counts
// for the current source filter are computed from both sides.
function zeroTaskCounts(): TaskCounts {
  return { all: 0, active: 0, paused: 0, failed: 0, completed: 0, cancelled: 0 }
}

function emptyTaskPage(): TaskPage {
  return { items: [], offset: 0, limit: TASK_PAGE_SIZE, total: 0, counts: zeroTaskCounts(), running: [] }
}

function remoteJobMatchesStatus(job: RemoteJob, status: TaskStatusFilter) {
  if (status === 'all') return true
  if (status === 'active') return job.state === 'queued' || job.state === 'running'
  if (status === 'paused') return false
  return job.state === status
}

function taskFilterCount(status: TaskStatusFilter) {
  const local = taskPage ? taskPage.counts[status] ?? 0 : 0
  const remote = jobs.filter((job) => remoteJobMatchesStatus(job, status)).length
  if (taskSourceFilter === 'local') return local
  if (taskSourceFilter === 'remote') return remote
  return local + remote
}

async function loadTaskCenter(quiet = true) {
  // Manual/refresh loads also refresh remote jobs in one place; polling already
  // calls loadJobs() on every tick, so background task_page polls skip it.
  if (!quiet) void loadJobs()
  const token = ++taskLoadToken
  if (!invoke) {
    taskPage = emptyTaskPage()
    renderTaskCenter()
    return
  }
  try {
    const result = await invoke<TaskPage>('task_page', {
      dataDir: await repositoryRoot(),
      status: taskStatusFilter,
      offset: taskLocalOffset,
      limit: TASK_PAGE_SIZE,
    })
    if (token !== taskLoadToken) return
    const total = Number(result.total ?? 0)
    // Rows can leave the filtered set while a page is open (retry, cancel, worker
    // progress). Jump back to the last valid page instead of showing an empty page.
    const maxOffset = total === 0 ? 0 : Math.floor((total - 1) / TASK_PAGE_SIZE) * TASK_PAGE_SIZE
    if (taskLocalOffset > maxOffset) {
      taskLocalOffset = maxOffset
      void loadTaskCenter(quiet)
      return
    }
    taskPage = {
      items: result.items ?? [],
      offset: Number(result.offset ?? taskLocalOffset),
      limit: Number(result.limit ?? TASK_PAGE_SIZE),
      total,
      counts: { ...zeroTaskCounts(), ...(result.counts ?? {}) },
      running: result.running ?? [],
    }
    // task_page counts are authoritative for all local tasks; keep the sidebar
    // badge and drawer counter live while the Task Center is open.
    localTaskTotal = taskPage.counts.all
    localTaskCompleted = taskPage.counts.completed
    renderTaskCenter()
  } catch (error) {
    if (token !== taskLoadToken) return
    if (!quiet) showNotice(t('notice.localError', { error: friendlyError(error) }))
    if (!taskPage) {
      taskPage = emptyTaskPage()
      renderTaskCenter()
    }
  }
}

function localTaskPercent(task: LocalTaskItem) {
  if (task.state === 'completed') return 100
  if (task.size <= 0) return 0
  return Math.max(0, Math.min(100, Math.round((task.processed_bytes / task.size) * 100)))
}

function localTaskError(task: LocalTaskItem) {
  const error = task.last_error?.trim()
  return error && task.state !== 'completed' ? error : ''
}

function renderLocalTaskItem(task: LocalTaskItem, runningIds: Set<number>) {
  const activeUpload = task.state === 'uploading' && runningIds.has(task.id)
  // An "uploading" row missing from `running` was interrupted by a crash/exit;
  // it is resumable and must not look like an actively running worker.
  const interrupted = task.state === 'uploading' && !activeUpload
  const visualState = interrupted ? 'paused' : task.state
  const stateLabel = interrupted
    ? t('taskCenter.stateInterrupted')
    : t(`localState.${task.state}` as Parameters<typeof t>[0])
  const percent = localTaskPercent(task)
  const doneBytes = task.state === 'completed' ? task.size : Math.max(0, Math.min(task.size, task.processed_bytes))
  const totalChunks = task.total_chunks > 0
    ? task.total_chunks
    : Math.max(1, Math.ceil(task.size / Math.max(1, task.chunk_size || 1)))
  const error = localTaskError(task)
  const id = task.id
  const cancel = `<button class="task-action" type="button" data-local-task-cancel="${id}">${escapeHtml(t('transfers.cancel'))}</button>`
  const start = (label: string) => `<button class="task-action" type="button" data-local-task-start="${id}">${escapeHtml(label)}</button>${cancel}`
  let actions = ''
  if (task.state === 'queued') actions = start(t('taskCenter.start'))
  else if (task.state === 'paused' || interrupted) actions = start(t('taskCenter.resume'))
  else if (task.state === 'uploading') {
    actions = `<button class="task-action" type="button" data-local-task-pause="${id}">${escapeHtml(t('taskCenter.pause'))}</button>${cancel}`
  } else if (task.state === 'failed') {
    actions = `<button class="task-action" type="button" data-local-task-retry="${id}">${escapeHtml(t('localTask.retry'))}</button>${cancel}`
  } else if (task.state === 'cancelled') {
    actions = `<button class="task-action" type="button" data-local-task-retry="${id}">${escapeHtml(t('taskCenter.requeue'))}</button>`
  }
  return `<li class="task-item" data-task-id="${id}" data-task-state="${task.state}" data-task-running="${activeUpload ? 'true' : 'false'}">
    <div class="task-item-main">
      <div class="task-item-head">
        <span class="task-kind">${escapeHtml(t('taskCenter.localKind'))}</span>
        <strong class="task-name" title="${escapeHtml(task.path)}">${escapeHtml(fileName(task.path))}</strong>
        <span class="task-status-pill" data-state="${visualState}"${interrupted ? ' data-interrupted="true"' : ''}>${escapeHtml(stateLabel)}</span>
      </div>
      <div class="progress-track task-progress" role="progressbar" aria-label="${escapeHtml(fileName(task.path))}" aria-valuemin="0" aria-valuemax="100" aria-valuenow="${percent}"><span style="width:${percent}%"></span></div>
      <div class="task-item-meta">
        <span class="task-bytes">${escapeHtml(formatBytes(doneBytes))} / ${escapeHtml(formatBytes(task.size))}</span>
        <span class="task-sep" aria-hidden="true">·</span>
        <span>${escapeHtml(t('taskCenter.chunks', { done: task.completed_chunks, total: totalChunks }))}</span>
        <span class="task-sep" aria-hidden="true">·</span>
        <span class="task-path" title="${escapeHtml(task.path)}">${escapeHtml(task.path)}</span>
      </div>
      <div class="task-item-source">${escapeHtml(t('taskCenter.sourcePath', { path: task.source || '—' }))}</div>
      ${error ? `<p class="job-error">${escapeHtml(t('transfers.error', { reason: error }))}</p>` : ''}
    </div>
    ${actions ? `<div class="task-item-actions">${actions}</div>` : ''}
  </li>`
}

// Task rows are rebuilt only when their data actually changes. Keeping focus on
// the same action button across background polls avoids stealing keyboard focus.
type RowFocus = { name: string; value: string }
const ROW_FOCUS_KEYS = ['localTaskStart', 'localTaskPause', 'localTaskRetry', 'localTaskCancel', 'cancelJob', 'retryJob'] as const

function captureRowFocus(container: HTMLElement): RowFocus | undefined {
  const active = document.activeElement
  if (!(active instanceof HTMLElement) || !container.contains(active)) return undefined
  const button = active.closest<HTMLElement>('button')
  if (!button) return undefined
  for (const name of ROW_FOCUS_KEYS) {
    const value = button.dataset[name]
    if (value !== undefined) return { name, value }
  }
  return undefined
}

function restoreRowFocus(container: HTMLElement, focus: RowFocus | undefined) {
  if (!focus) return
  const target = [...container.querySelectorAll<HTMLElement>('button')].find((button) => button.dataset[focus.name] === focus.value)
  target?.focus()
}

function renderTaskCenter() {
  const panel = document.querySelector<HTMLElement>('[data-main-panel="tasks"]')
  if (!panel) return
  const loaded = taskPage !== null || !invoke
  const pageData = taskPage ?? emptyTaskPage()
  const runningIds = new Set(pageData.running)
  const counts = pageData.counts
  const localItems = pageData.items
  const remoteFiltered = taskSourceFilter === 'local' ? [] : jobs.filter((job) => remoteJobMatchesStatus(job, taskStatusFilter))
  const localLoading = !loaded && taskSourceFilter !== 'remote'
  const localVisible = taskSourceFilter !== 'remote' && (localItems.length > 0 || localLoading)
  const remoteVisible = taskSourceFilter !== 'local' && remoteFiltered.length > 0
  const showEmpty = loaded && !localVisible && !remoteVisible && !localLoading

  const remoteActive = jobs.filter((job) => job.state === 'queued' || job.state === 'running').length
  const remoteFailed = jobs.filter((job) => job.state === 'failed').length
  const activeTotal = counts.active + remoteActive
  const failedTotal = counts.failed + remoteFailed
  const totalAll = (taskPage ? counts.all : 0) + jobs.length
  const summary = failedTotal > 0
    ? `${t('taskCenter.summary', { active: activeTotal, total: totalAll })} · ${t('taskCenter.failedNote', { count: failedTotal })}`
    : t('taskCenter.summary', { active: activeTotal, total: totalAll })
  setText('[data-task-summary]', summary)
  const retryFailed = panel.querySelector<HTMLButtonElement>('[data-task-retry-failed]')
  if (retryFailed) {
    retryFailed.disabled = failedTotal === 0
    retryFailed.textContent = failedTotal > 0 ? t('taskCenter.retryFailedCount', { count: failedTotal }) : t('taskCenter.retryFailed')
  }

  panel.querySelectorAll<HTMLButtonElement>('[data-task-status]').forEach((button) => {
    const status = button.dataset.taskStatus as TaskStatusFilter
    const active = status === taskStatusFilter
    button.classList.toggle('is-active', active)
    button.setAttribute('aria-pressed', active ? 'true' : 'false')
    const badge = button.querySelector<HTMLElement>('[data-task-filter-count]')
    if (badge) badge.textContent = String(taskFilterCount(status))
  })
  const sourceSelect = panel.querySelector<HTMLSelectElement>('[data-task-source]')
  if (sourceSelect && sourceSelect.value !== taskSourceFilter) sourceSelect.value = taskSourceFilter

  const remoteSection = panel.querySelector<HTMLElement>('[data-task-remote-section]')
  if (remoteSection) {
    remoteSection.hidden = !remoteVisible
    setText('[data-task-remote-count]', t('taskCenter.sectionCount', { count: remoteFiltered.length }))
    const remoteRows = panel.querySelector<HTMLElement>('[data-task-remote-rows]')
    if (remoteRows) {
      const signature = `${taskStatusFilter}|${taskSourceFilter}|${JSON.stringify(remoteFiltered)}`
      if (signature !== taskRemoteSignature) {
        const focus = captureRowFocus(remoteRows)
        remoteRows.innerHTML = remoteFiltered.map(renderRemoteJob).join('')
        taskRemoteSignature = signature
        restoreRowFocus(remoteRows, focus)
      }
    }
  }

  const localSection = panel.querySelector<HTMLElement>('[data-task-local-section]')
  if (localSection) {
    localSection.hidden = !localVisible
    setText('[data-task-local-count]', t('taskCenter.sectionCount', { count: pageData.total }))
    const localList = panel.querySelector<HTMLElement>('[data-task-local-list]')
    if (localList) {
      let signature: string
      let markup: string
      if (localLoading) {
        signature = 'loading'
        markup = `<li class="task-loading"><p class="space-empty">${escapeHtml(t('transfers.loading'))}</p></li>`
      } else if (taskSourceFilter === 'remote') {
        signature = 'hidden'
        markup = ''
      } else {
        signature = JSON.stringify({
          filter: taskStatusFilter,
          items: localItems,
          running: [...runningIds].sort((left, right) => left - right),
        })
        markup = localItems.map((task) => renderLocalTaskItem(task, runningIds)).join('')
      }
      if (signature !== taskLocalSignature) {
        const focus = captureRowFocus(localList)
        localList.innerHTML = markup
        taskLocalSignature = signature
        restoreRowFocus(localList, focus)
      }
    }
    const pager = panel.querySelector<HTMLElement>('[data-task-pager]')
    if (pager) {
      pager.hidden = !(localVisible && loaded && pageData.total > 0)
      const start = pageData.total === 0 ? 0 : pageData.offset + 1
      const end = Math.min(pageData.offset + localItems.length, pageData.total)
      setText('[data-task-local-page-status]', t('pagination.range', { start, end, total: pageData.total }))
      const prev = pager.querySelector<HTMLButtonElement>('[data-task-local-prev]')
      const next = pager.querySelector<HTMLButtonElement>('[data-task-local-next]')
      if (prev) prev.disabled = pageData.offset <= 0 || pageData.total === 0
      if (next) next.disabled = pageData.total === 0 || pageData.offset + localItems.length >= pageData.total
    }
  }

  const empty = panel.querySelector<HTMLElement>('[data-task-empty]')
  if (empty) {
    empty.hidden = !showEmpty
    if (showEmpty) {
      const key = taskStatusFilter === 'all' && taskSourceFilter === 'all' ? 'taskCenter.emptyAll' : 'taskCenter.emptyFiltered'
      if (taskEmptySignature !== key) {
        empty.innerHTML = `<p class="space-empty">${escapeHtml(t(key as Parameters<typeof t>[0]))}</p>`
        taskEmptySignature = key
      }
    }
  }
  refreshNavTaskCount()
}

function setTaskStatusFilter(status: TaskStatusFilter) {
  if (taskStatusFilter === status) return
  taskStatusFilter = status
  taskLocalOffset = 0
  void loadTaskCenter()
}

function setTaskSourceFilter(source: TaskSourceFilter) {
  if (taskSourceFilter === source) return
  taskSourceFilter = source
  taskLocalOffset = 0
  void loadTaskCenter()
}

function stepTaskPage(delta: -1 | 1) {
  const total = taskPage?.total ?? 0
  const next = taskLocalOffset + delta * TASK_PAGE_SIZE
  if (next < 0 || next >= total) return
  taskLocalOffset = next
  void loadTaskCenter()
}

async function setLocalTaskCommand(button: HTMLButtonElement, command: 'task_start' | 'task_pause' | 'task_retry', taskId: number) {
  if (!invoke || !Number.isFinite(taskId)) return
  // Immediate feedback: the action button locks until the list refreshes.
  button.disabled = true
  try {
    await invoke(command, { dataDir: await repositoryRoot(), taskId })
    if (command === 'task_pause') showNotice(t('taskCenter.pauseRequested'))
    else if (command === 'task_retry') showNotice(t('taskCenter.retryRequested'))
    else showNotice(t('taskCenter.startRequested'))
    await Promise.all([loadTaskCenter(true), loadJobs()])
  } catch (error) {
    button.disabled = false
    showNotice(t('notice.localTaskActionFailed', { error: friendlyError(error) }))
  }
}

const RETRY_FAILED_LIMIT = 200
const RETRY_FAILED_REMOTE_LIMIT = 100

async function confirmRetryFailedTasks() {
  if (!invoke) return
  let localIds: number[] = []
  let localFailedTotal = 0
  try {
    const result = await invoke<TaskPage>('task_page', {
      dataDir: await repositoryRoot(),
      status: 'failed',
      offset: 0,
      limit: RETRY_FAILED_LIMIT,
    })
    localIds = (result.items ?? []).map((task) => task.id).slice(0, RETRY_FAILED_LIMIT)
    localFailedTotal = Math.max(Number(result.total ?? 0), localIds.length)
  } catch (error) {
    showNotice(t('notice.localTaskActionFailed', { error: friendlyError(error) }))
    return
  }
  const failedRemote = jobs.filter((job) => job.state === 'failed')
  const remoteIds = failedRemote.slice(0, RETRY_FAILED_REMOTE_LIMIT).map((job) => job.id)
  const failedTotal = localFailedTotal + failedRemote.length
  if (localIds.length === 0 && remoteIds.length === 0) {
    showNotice(t('taskCenter.noFailed'))
    void loadTaskCenter(false)
    return
  }
  openRiskDialog({
    level: 'yellow',
    title: t('taskCenter.retryAllConfirm.title'),
    body: t('taskCenter.retryAllConfirm.body', { local: localIds.length, remote: remoteIds.length }),
    action: t('taskCenter.retryAllConfirm.action'),
    risk: t('taskCenter.retryAllConfirm.risk'),
    onConfirm: () => void performRetryFailedTasks(localIds, remoteIds, failedTotal),
  })
}

async function performRetryFailedTasks(localIds: number[], remoteIds: string[], failedTotal: number) {
  if (!invoke) return
  try {
    const dataDir = await repositoryRoot()
    let retried = 0
    let lastError: unknown
    for (const taskId of localIds) {
      try {
        await invoke('task_retry', { dataDir, taskId })
        retried += 1
      } catch (error) {
        lastError = error
      }
    }
    for (const jobId of remoteIds) {
      try {
        await invoke('remote_retry', { jobId })
        retried += 1
      } catch (error) {
        lastError = error
      }
    }
    if (retried === 0 && lastError !== undefined) {
      showNotice(t('notice.localTaskActionFailed', { error: friendlyError(lastError) }))
    } else if (retried < failedTotal) {
      showNotice(t('taskCenter.retriedPartial', { done: retried, remaining: failedTotal - retried }))
    } else {
      showNotice(t('taskCenter.retriedCount', { count: retried }))
    }
    await Promise.all([loadTaskCenter(false), loadLocalCatalogue(true)])
  } catch (error) {
    showNotice(t('notice.localTaskActionFailed', { error: friendlyError(error) }))
  }
}

// ---------------------------------------------------------------------------
// Trash page (shares rows with the recycle-bin dialog)
// ---------------------------------------------------------------------------

function trashRowsMarkup(entries: TrashEntry[], prefix: 'data-trash' | 'data-trash-page') {
  return entries.map((entry) => {
    const kind = entry.kind === 'directory' ? t('trash.kind.directory') : t('trash.kind.file')
    const meta = [kind, entry.kind === 'file' ? formatBytes(entry.size) : null, t('trash.deletedAt', { time: formatTrashTime(entry.deleted_at) })].filter(Boolean).join(' · ')
    return `<article class="trash-row" data-trash-id="${entry.id}">
      <div class="trash-info"><strong>${escapeHtml(entry.name)}</strong><span>${escapeHtml(entry.original_path)}</span><em>${escapeHtml(meta)}</em></div>
      <div class="trash-actions">
        <button class="button secondary" type="button" ${prefix}-restore="${entry.id}">${escapeHtml(t('trash.restore'))}</button>
        <button class="button secondary" type="button" ${prefix}-copy="${entry.id}">${escapeHtml(t('trash.restoreCopy'))}</button>
        <button class="button danger" type="button" ${prefix}-delete="${entry.id}">${escapeHtml(t('trash.delete'))}</button>
      </div>
    </article>`
  }).join('')
}

function renderTrashPage(entries: TrashEntry[] | null, fallbackText?: string) {
  const panel = document.querySelector<HTMLElement>('[data-main-panel="trash"]')
  if (!panel) return
  const list = panel.querySelector<HTMLElement>('[data-trash-page-list]')
  const emptyButton = panel.querySelector<HTMLButtonElement>('[data-trash-page-empty]')
  if (entries === null) {
    if (emptyButton) emptyButton.disabled = true
    setText('[data-trash-page-summary]', fallbackText ?? t('trash.loading'))
    if (list) {
      const signature = `pending:${fallbackText ?? ''}`
      if (signature !== trashPageSignature) {
        list.innerHTML = `<p class="space-empty">${escapeHtml(fallbackText ?? t('trash.loading'))}</p>`
        trashPageSignature = signature
      }
    }
    return
  }
  if (emptyButton) emptyButton.disabled = entries.length === 0
  setText('[data-trash-page-summary]', t('trash.pageSummary', { count: entries.length }))
  if (!list) return
  const signature = JSON.stringify(entries)
  if (signature === trashPageSignature) return
  list.innerHTML = entries.length === 0
    ? `<p class="space-empty">${escapeHtml(t('trash.empty'))}</p>`
    : trashRowsMarkup(entries, 'data-trash-page')
  trashPageSignature = signature
}

// ---------------------------------------------------------------------------
// Dialogs and shell
// ---------------------------------------------------------------------------

function render() {
  document.querySelectorAll('dialog').forEach((dialog) => dialog.remove())
  const viewMode = fileViewMode()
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
        <a class="icon-button topbar-transfers-link" href="#transfers" aria-label="${escapeHtml(t('transfers.title'))}" title="${escapeHtml(t('transfers.title'))}">${icon('transfer')}</a>
        <button class="avatar" type="button" aria-label="${escapeHtml(t('topbar.accountMenu'))}">T</button>
      </header>
      <div class="workspace">
        <aside class="sidebar" aria-label="${escapeHtml(t('nav.primary'))}">
          <nav class="primary-nav">
            <a class="nav-item active" href="#files" data-main-nav="files" aria-current="page">${icon('files')}<span>${escapeHtml(t('nav.files'))}</span></a>
            <a class="nav-item" href="#recent" data-main-nav="recent">${icon('clock')}<span>${escapeHtml(t('nav.recent'))}</span></a>
            <a class="nav-item" href="#task-center" data-main-nav="tasks">${icon('transfer')}<span>${escapeHtml(t('nav.tasks'))}</span><span class="nav-count" id="nav-task-count">0</span></a>
            <a class="nav-item" href="#trash" data-main-nav="trash">${icon('trash')}<span>${escapeHtml(t('nav.trash'))}</span></a>
            <a class="nav-item" href="#sync" data-main-nav="sync">${icon('download')}<span>${escapeHtml(t('nav.sync'))}</span></a>
            <a class="nav-item" href="#recovery" data-main-nav="recovery">${icon('clock')}<span>${escapeHtml(t('nav.recovery'))}</span></a>
          </nav>
          <nav class="secondary-nav" aria-label="${escapeHtml(t('nav.secondary'))}"><a class="nav-item" href="#settings">${icon('settings')}<span>${escapeHtml(t('nav.settings'))}</span></a></nav>
          <div class="storage-summary"><div class="storage-heading"><span>${escapeHtml(t('settings.cache.title'))}</span><strong data-storage-value>—</strong></div><div class="storage-track"><span data-storage-bar style="width:0%"></span></div><p data-storage-note>${escapeHtml(t('common.loading'))}</p></div>
        </aside>
        <main class="main-content" id="main-content">
          <div class="main-panel" data-main-panel="files">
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
          <div class="page-heading"><div><h1 data-page-title>${escapeHtml(t('breadcrumb.localRoot'))}</h1><p data-page-summary>${escapeHtml(t('common.loading'))}</p><button class="button secondary search-results-link" type="button" data-open-global-search hidden>${escapeHtml(t('searchPage.openResults'))}</button></div><div class="heading-actions"><button class="button secondary" type="button" id="new-folder-button">${icon('folder')}${escapeHtml(t('actions.newFolder'))}</button><button class="button primary" type="button" id="upload-button">${icon('upload')}<span data-upload-label>${escapeHtml(t('actions.uploadLocal'))}</span></button><button class="button secondary" type="button" id="refresh-remote-button" hidden>${icon('transfer')}${escapeHtml(t('actions.refreshRemote'))}</button><input id="file-picker" class="sr-only" type="file" multiple /></div></div>
          <section class="browser-panel" aria-labelledby="file-list-heading">
            <div class="toolbar"><div class="selection-label"><input type="checkbox" id="select-all" aria-label="${escapeHtml(t('table.selectAll'))}" /> <span id="selection-count">${escapeHtml(t('table.selected', { count: 0 }))}</span></div><div class="toolbar-actions"><button class="toolbar-button" type="button" id="sort-name">${escapeHtml(t('table.sortName'))} ${icon('chevron')}</button><button class="toolbar-icon${viewMode === 'list' ? ' active' : ''}" type="button" data-file-view="list" aria-pressed="${viewMode === 'list'}" aria-label="${escapeHtml(t('table.listView'))}">${icon('list')}</button><button class="toolbar-icon${viewMode === 'grid' ? ' active' : ''}" type="button" data-file-view="grid" aria-pressed="${viewMode === 'grid'}" aria-label="${escapeHtml(t('table.gridView'))}">${icon('grid')}</button></div></div>
            <div class="table-wrapper${viewMode === 'grid' ? ' is-grid' : ''}" tabindex="0" role="region" aria-labelledby="file-list-heading"><h2 id="file-list-heading" class="sr-only">${escapeHtml(t('table.caption'))}</h2><table><caption class="sr-only">${escapeHtml(t('table.caption'))}</caption><colgroup><col class="col-name" /><col class="col-modified" /><col class="col-size" /><col class="col-status" /><col class="col-action" /></colgroup><thead><tr><th scope="col">${escapeHtml(t('table.name'))}</th><th scope="col">${escapeHtml(t('table.modified'))}</th><th scope="col" class="numeric">${escapeHtml(t('table.size'))}</th><th scope="col">${escapeHtml(t('table.status'))}</th><th scope="col"><span class="sr-only">${escapeHtml(t('table.actions'))}</span></th></tr></thead><tbody>${renderRows()}</tbody></table></div>
            <div class="toolbar" data-pager hidden style="display:none;border-block-start:1px solid var(--border-soft)"><span class="selection-label" data-page-status aria-live="polite"></span><div class="toolbar-actions"><button class="button secondary" type="button" data-page-prev>${escapeHtml(t('pagination.prev'))}</button><button class="button secondary" type="button" data-page-next>${escapeHtml(t('pagination.next'))}</button></div></div>
          </section>
          </div>
          <section class="main-panel task-center-panel" data-main-panel="tasks" hidden aria-labelledby="task-center-title">
            <div class="page-heading task-center-heading">
              <div><h1 id="task-center-title">${escapeHtml(t('taskCenter.title'))}</h1><p data-task-summary aria-live="polite">${escapeHtml(t('common.loading'))}</p></div>
              <div class="heading-actions"><button class="button secondary" type="button" data-task-retry-failed disabled>${escapeHtml(t('taskCenter.retryFailed'))}</button><button class="button secondary" type="button" data-task-refresh>${escapeHtml(t('common.refresh'))}</button></div>
            </div>
            <section class="browser-panel task-center-panel-card" aria-label="${escapeHtml(t('taskCenter.title'))}">
              <div class="toolbar task-filter-bar">
                <div class="task-filter-group" role="group" aria-label="${escapeHtml(t('taskCenter.filterLabel'))}">
                  ${TASK_STATUS_FILTERS.map((status) => `<button type="button" class="task-filter" data-task-status="${status}" aria-pressed="false">${escapeHtml(t(`taskCenter.filter.${status}` as Parameters<typeof t>[0]))} <span class="task-filter-count" data-task-filter-count="${status}">0</span></button>`).join('')}
                </div>
                <label class="task-source-filter"><span>${escapeHtml(t('taskCenter.sourceLabel'))}</span><select data-task-source aria-label="${escapeHtml(t('taskCenter.sourceLabel'))}"><option value="all">${escapeHtml(t('taskCenter.sourceAll'))}</option><option value="remote">${escapeHtml(t('taskCenter.sourceRemote'))}</option><option value="local">${escapeHtml(t('taskCenter.sourceLocal'))}</option></select></label>
              </div>
              <div class="task-center-body">
                <div class="task-section" data-task-remote-section hidden>
                  <div class="task-section-heading"><h2 class="task-section-title">${escapeHtml(t('taskCenter.remoteSection'))}</h2><span class="task-section-count" data-task-remote-count></span></div>
                  <div class="task-remote-rows" data-task-remote-rows></div>
                </div>
                <div class="task-section" data-task-local-section>
                  <div class="task-section-heading"><h2 class="task-section-title">${escapeHtml(t('taskCenter.localSection'))}</h2><span class="task-section-count" data-task-local-count></span></div>
                  <ul class="task-center-list" data-task-local-list></ul>
                  <div class="toolbar task-pager" data-task-pager hidden>
                    <span class="selection-label" data-task-local-page-status aria-live="polite"></span>
                    <div class="toolbar-actions"><button class="button secondary" type="button" data-task-local-prev>${escapeHtml(t('pagination.prev'))}</button><button class="button secondary" type="button" data-task-local-next>${escapeHtml(t('pagination.next'))}</button></div>
                  </div>
                </div>
                <div class="task-empty" data-task-empty hidden></div>
              </div>
            </section>
          </section>
          <section class="main-panel trash-panel" data-main-panel="trash" hidden aria-labelledby="trash-page-title">
            <div class="page-heading trash-page-heading">
              <div><h1 id="trash-page-title">${escapeHtml(t('trash.pageTitle'))}</h1><p data-trash-page-summary aria-live="polite"></p></div>
              <div class="heading-actions"><button class="button secondary" type="button" data-trash-page-refresh>${icon('refresh')}${escapeHtml(t('common.refresh'))}</button><button class="button danger" type="button" data-trash-page-empty disabled>${escapeHtml(t('trash.emptyAction'))}</button></div>
            </div>
            <section class="browser-panel trash-page-panel" aria-label="${escapeHtml(t('trash.pageTitle'))}">
              <p class="trash-page-hint">${escapeHtml(t('trash.hint'))}</p>
              <div class="trash-list trash-page-list" data-trash-page-list><p class="space-empty">${escapeHtml(t('trash.loading'))}</p></div>
            </section>
          </section>
          <section class="main-panel sync-center-panel" data-main-panel="sync" hidden aria-labelledby="sync-center-title">
            <div class="page-heading sync-center-heading">
              <div><h1 id="sync-center-title">${escapeHtml(t('syncCenter.title'))}</h1><p data-sync-center-summary aria-live="polite">${escapeHtml(t('syncCenter.loading'))}</p></div>
              <div class="heading-actions">
                <button class="button secondary" type="button" data-sync-open-settings>${escapeHtml(t('syncCenter.openImports'))}</button>
                <button class="button secondary" type="button" data-sync-refresh>${icon('refresh')}${escapeHtml(t('common.refresh'))}</button>
                <button class="button primary" type="button" data-sync-new>${escapeHtml(t('syncCenter.newProfile'))}</button>
              </div>
            </div>
            <section class="browser-panel sync-center-panel-card" aria-labelledby="sync-profiles-title">
              <div class="sync-section-heading"><h2 id="sync-profiles-title">${escapeHtml(t('syncCenter.profilesTitle'))}</h2><span class="sync-section-count" data-sync-center-count></span></div>
              <div class="trash-list sync-center-list" data-sync-center-list><p class="space-empty">${escapeHtml(t('settings.sync.loading'))}</p></div>
            </section>
            <section class="browser-panel sync-center-panel-card" data-sync-preview-panel hidden aria-labelledby="sync-preview-title"></section>
            <section class="browser-panel sync-center-panel-card sync-conflict-panel" aria-labelledby="sync-conflict-title">
              <div class="sync-section-heading"><h2 id="sync-conflict-title">${escapeHtml(t('syncCenter.conflictTitle'))}</h2><span class="sync-section-count" data-sync-conflict-count></span></div>
              <div class="sync-conflict-pending" data-sync-conflict-pending><p class="space-empty">${escapeHtml(t('syncCenter.loading'))}</p></div>
              <div class="sync-history-heading"><h3>${escapeHtml(t('syncCenter.conflictHistory'))}</h3></div>
              <div class="trash-list sync-history-list" data-sync-conflict-history><p class="space-empty">${escapeHtml(t('syncCenter.loading'))}</p></div>
            </section>
          </section>
          <section class="main-panel recent-panel" data-main-panel="recent" hidden aria-labelledby="recent-title">
            <div class="page-heading recent-heading">
              <div><h1 id="recent-title">${escapeHtml(t('recentPage.title'))}</h1><p data-recent-summary aria-live="polite">${escapeHtml(t('recentPage.loading'))}</p></div>
              <div class="heading-actions"><button class="button secondary" type="button" data-recent-refresh>${icon('refresh')}${escapeHtml(t('common.refresh'))}</button><button class="button danger" type="button" data-recent-clear>${escapeHtml(t('recentPage.clear'))}</button></div>
            </div>
            <section class="browser-panel recent-panel-card" aria-labelledby="recent-title">
              <p class="recent-hint">${escapeHtml(t('recentPage.hint'))}</p>
              <ul class="file-result-list" data-recent-list></ul>
              <div class="toolbar task-pager" data-recent-pager hidden>
                <span class="selection-label" data-recent-page-status aria-live="polite"></span>
                <div class="toolbar-actions"><button class="button secondary" type="button" data-recent-prev>${escapeHtml(t('pagination.prev'))}</button><button class="button secondary" type="button" data-recent-next>${escapeHtml(t('pagination.next'))}</button></div>
              </div>
            </section>
          </section>
          <section class="main-panel search-results-panel" data-main-panel="search" hidden aria-labelledby="search-results-title">
            <div class="page-heading search-results-heading">
              <div><h1 id="search-results-title">${escapeHtml(t('searchPage.title'))}</h1><p data-search-summary aria-live="polite">${escapeHtml(t('searchPage.prompt'))}</p></div>
              <div class="heading-actions"><button class="button secondary" type="button" data-search-refresh>${icon('refresh')}${escapeHtml(t('common.refresh'))}</button></div>
            </div>
            <section class="browser-panel search-results-panel-card" aria-labelledby="search-results-title">
              <div class="search-toolbar">
                <label class="search-field"><span>${escapeHtml(t('searchPage.queryLabel'))}</span><input type="search" data-search-query value="${escapeHtml(globalSearchQuery)}" placeholder="${escapeHtml(t('searchPage.placeholder'))}" autocomplete="off" spellcheck="false" /></label>
                <label class="search-field"><span>${escapeHtml(t('searchPage.scopeLabel'))}</span><select data-search-scope>${(['all', 'local', 'remote', 'imported'] as SearchScope[]).map((scope) => `<option value="${scope}"${globalSearchScope === scope ? ' selected' : ''}>${escapeHtml(t(`searchPage.scope.${scope}` as Parameters<typeof t>[0]))}</option>`).join('')}</select></label>
                <span class="search-scope-counts" data-search-scope-counts></span>
              </div>
              <ul class="file-result-list" data-search-results></ul>
              <div class="toolbar task-pager" data-search-pager hidden>
                <span class="selection-label" data-search-page-status aria-live="polite"></span>
                <div class="toolbar-actions"><button class="button secondary" type="button" data-search-prev>${escapeHtml(t('pagination.prev'))}</button><button class="button secondary" type="button" data-search-next>${escapeHtml(t('pagination.next'))}</button></div>
              </div>
            </section>
          </section>
          <section class="main-panel recovery-page-panel" data-main-panel="recovery" hidden aria-labelledby="recovery-page-title">
            <div class="page-heading recovery-heading">
              <div><h1 id="recovery-page-title">${escapeHtml(t('recoveryPage.title'))}</h1><p>${escapeHtml(t('recoveryPage.subtitle'))}</p></div>
              <div class="heading-actions"><button class="button secondary" type="button" data-recovery-settings>${escapeHtml(t('recoveryPage.openSettings'))}</button><button class="button secondary" type="button" data-recovery-refresh>${icon('refresh')}${escapeHtml(t('common.refresh'))}</button></div>
            </div>
            <section class="browser-panel recovery-card" aria-labelledby="timeline-section-title">
              <div class="sync-section-heading"><h2 id="timeline-section-title">${escapeHtml(t('recoveryPage.versionsTitle'))}</h2><span class="sync-section-count" data-timeline-summary></span></div>
              <div class="timeline-toolbar">
                <label class="search-field"><span>${escapeHtml(t('recoveryPage.pathLabel'))}</span><input type="text" data-timeline-path list="timeline-path-list" value="${escapeHtml(timelinePath)}" placeholder="${escapeHtml(t('recoveryPage.pathPlaceholder'))}" autocomplete="off" spellcheck="false" /></label>
                <datalist id="timeline-path-list" data-timeline-options></datalist>
                <button class="button primary" type="button" data-timeline-load>${escapeHtml(t('recoveryPage.loadTimeline'))}</button>
              </div>
              <p class="timeline-note">${escapeHtml(t('recoveryPage.timelineNote'))}</p>
              <p class="timeline-status" data-timeline-status aria-live="polite">${escapeHtml(t('recoveryPage.timelineEmpty'))}</p>
              <div class="staged-draft-banner" data-timeline-draft hidden></div>
              <div class="timeline-group" data-timeline-remote-group hidden>
                <h3 class="timeline-group-title">${escapeHtml(t('recoveryPage.remoteVersions'))}</h3>
                <ul class="file-result-list" data-timeline-remote></ul>
              </div>
              <div class="timeline-group" data-timeline-trash-group hidden>
                <h3 class="timeline-group-title">${escapeHtml(t('recoveryPage.trashVersions'))}</h3>
                <ul class="file-result-list" data-timeline-trash></ul>
              </div>
            </section>
            <section class="browser-panel recovery-card" aria-labelledby="recovery-center-title">
              <div class="sync-section-heading"><h2 id="recovery-center-title">${escapeHtml(t('recoveryPage.centerTitle'))}</h2></div>
              <div class="recovery-subsection">
                <h3>${escapeHtml(t('recoveryPage.packageTitle'))}</h3>
                <p class="recovery-hint">${escapeHtml(t('recoveryPage.packageHint'))}</p>
                <div class="recovery-actions">
                  <button class="button secondary" type="button" data-recovery-action="export-package">${escapeHtml(t('recoveryPage.exportPackage'))}</button>
                  <button class="button secondary" type="button" data-recovery-action="inspect-package">${escapeHtml(t('recoveryPage.inspectPackage'))}</button>
                  <button class="button primary" type="button" data-recovery-action="restore-package">${escapeHtml(t('recoveryPage.restorePackage'))}</button>
                </div>
                <div class="recovery-report" data-recovery-package-report hidden role="status"></div>
              </div>
              <div class="recovery-subsection">
                <h3>${escapeHtml(t('recoveryPage.backupTitle'))}</h3>
                <p class="recovery-hint">${escapeHtml(t('recoveryPage.backupHint'))}</p>
                <div class="recovery-actions">
                  <button class="button secondary" type="button" data-recovery-action="coverage">${escapeHtml(t('recoveryPage.coverage'))}</button>
                  <button class="button secondary" type="button" data-recovery-action="export-backup">${escapeHtml(t('recoveryPage.exportBackup'))}</button>
                  <button class="button secondary" type="button" data-recovery-action="verify-backup">${escapeHtml(t('recoveryPage.verifyBackup'))}</button>
                  <button class="button danger" type="button" data-recovery-action="restore-backup">${escapeHtml(t('recoveryPage.restoreBackup'))}</button>
                </div>
                <div class="recovery-report" data-backup-report hidden role="status"></div>
              </div>
              <div class="recovery-subsection">
                <div class="sync-section-heading"><h3 class="recovery-sub-heading">${escapeHtml(t('recoveryPage.auditTitle'))}</h3><span class="sync-section-count" data-recovery-audit-count></span></div>
                <div class="trash-list" data-recovery-audit-list></div>
              </div>
            </section>
            <section class="browser-panel recovery-card" data-migration-card aria-labelledby="migration-section-title">
              <div class="sync-section-heading"><h2 id="migration-section-title">${escapeHtml(t('migration.title'))}</h2><span class="sync-section-count" data-migration-job-count></span></div>
              <p class="recovery-hint">${escapeHtml(t('migration.hint'))}</p>
              <div class="migration-form-grid">
                <label class="search-field"><span>${escapeHtml(t('migration.sourceAccount'))}</span><input data-migration-source type="text" inputmode="numeric" autocomplete="off" spellcheck="false" /></label>
                <label class="search-field"><span>${escapeHtml(t('migration.targetAccount'))}</span><input data-migration-target type="text" inputmode="numeric" autocomplete="off" spellcheck="false" /></label>
              </div>
              <label class="migration-check"><input type="checkbox" data-migration-server-copy /> <span>${escapeHtml(t('migration.serverCopyAvailable'))}</span></label>
              <label class="search-field migration-bundle-field"><span>${escapeHtml(t('migration.bundle'))}</span><input data-migration-bundle type="text" placeholder="${escapeHtml(t('migration.bundlePlaceholder'))}" autocomplete="off" spellcheck="false" /></label>
              <div class="recovery-actions migration-actions">
                <button class="button secondary" type="button" data-migration-btn="browse-bundle">${escapeHtml(t('migration.browseBundle'))}</button>
                <button class="button secondary" type="button" data-migration-btn="use-current">${escapeHtml(t('migration.useCurrentSpace'))}</button>
                <button class="button secondary" type="button" data-migration-btn="plan">${escapeHtml(t('migration.planBtn'))}</button>
                <button class="button primary" type="button" data-migration-btn="plan-run">${escapeHtml(t('migration.planAndRun'))}</button>
                <button class="button secondary" type="button" data-migration-btn="refresh">${escapeHtml(t('migration.refreshJobs'))}</button>
              </div>
              <p class="timeline-note">${escapeHtml(t('migration.exportBundleHint'))}</p>
              <label class="migration-check"><input type="checkbox" data-migration-encrypted /> <span>${escapeHtml(t('migration.exportEncryptedOption'))}</span></label>
              <div class="recovery-actions">
                <button class="button secondary" type="button" data-migration-btn="export-bundle">${escapeHtml(t('migration.exportBtn'))}</button>
              </div>
              <p class="timeline-note">${escapeHtml(t('migration.exportEncryptedNote'))}</p>
              <div class="timeline-group">
                <h3 class="timeline-group-title">${escapeHtml(t('migration.takeoverTitle'))}</h3>
                <p class="timeline-note">${escapeHtml(t('migration.takeoverHint'))}</p>
                <label class="search-field migration-bundle-field"><span>${escapeHtml(t('migration.takeoverSource'))}</span><input data-takeover-source type="text" placeholder="${escapeHtml(t('migration.takeoverPlaceholder'))}" autocomplete="off" spellcheck="false" /></label>
                <div class="recovery-actions migration-actions">
                  <button class="button secondary" type="button" data-migration-btn="browse-takeover">${escapeHtml(t('migration.takeoverBrowse'))}</button>
                  <button class="button primary" type="button" data-migration-btn="takeover">${escapeHtml(t('migration.takeoverBtn'))}</button>
                </div>
              </div>
              <div class="recovery-report" data-migration-report hidden role="status"></div>
              <div class="timeline-group">
                <h3 class="timeline-group-title">${escapeHtml(t('migration.jobsTitle'))}</h3>
                <div class="trash-list" data-migration-jobs><p class="space-empty">${escapeHtml(t('migration.jobsEmpty'))}</p></div>
              </div>
              <div class="timeline-group" data-migration-detail-wrap hidden>
                <h3 class="timeline-group-title" data-migration-detail-title></h3>
                <div class="trash-list" data-migration-detail-list></div>
              </div>
            </section>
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
        <button class="settings-nav-item" type="button" data-settings-jump="settings-diagnostics">${escapeHtml(t('settings.nav.diagnostics'))}</button>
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
    <div class="settings-section" id="settings-diagnostics">
      <h3>${escapeHtml(t('settings.section.diagnostics'))}</h3>
      <p class="settings-hint">${escapeHtml(t('settings.diagnostics.hint'))}</p>
      <div class="settings-inline">
        <button class="setting-button" type="button" data-settings-action="diagnostics-export">${escapeHtml(t('settings.diagnostics.export'))}<span>${escapeHtml(t('settings.diagnostics.exportSub'))}</span></button>
        <button class="setting-button" type="button" data-settings-action="logs-view">${escapeHtml(t('settings.logs.view'))}<span>${escapeHtml(t('settings.logs.viewSub'))}</span></button>
        <button class="setting-button" type="button" data-settings-action="licenses-open">${escapeHtml(t('settings.openLicenses'))}<span>${escapeHtml(t('settings.openLicensesSub'))}</span></button>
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
    } else if (action === 'licenses-open') {
      settings.close()
      void openLicensesDialog()
    } else if (action === 'diagnostics-export') {
      settings.close()
      void exportDiagnosticsFlow()
    } else if (action === 'logs-view') {
      settings.close()
      void openActivityLogDialog()    } else if (action === 'vault-unlock') {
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

  const licensesDialog = document.createElement('dialog')
  licensesDialog.id = 'licenses-dialog'
  licensesDialog.className = 'settings-dialog license-dialog'
  licensesDialog.innerHTML = `<form method="dialog" class="settings-card license-card">
    <div class="settings-heading"><div><span class="eyebrow">${escapeHtml(t('settings.openLicenses'))}</span><h2>${escapeHtml(t('licenses.title'))}</h2></div><button class="icon-button" value="cancel" aria-label="${escapeHtml(t('common.close'))}">${icon('close')}</button></div>
    <div class="settings-section">
      <p class="settings-hint">${escapeHtml(t('licenses.meta'))}</p>
      <label class="search-field license-filter-field"><input type="search" data-license-filter placeholder="${escapeHtml(t('licenses.filterPlaceholder'))}" autocomplete="off" spellcheck="false" /></label>
      <pre class="license-pre" data-license-content tabindex="0">${escapeHtml(t('licenses.loading'))}</pre>
    </div>
    <div class="settings-footer"><button class="button secondary" value="cancel">${escapeHtml(t('common.close'))}</button></div>
  </form>`
  licensesDialog.querySelector<HTMLInputElement>('[data-license-filter]')?.addEventListener('input', () => renderLicenseFilter())
  document.body.append(licensesDialog)

  applySettingsValues()
  applyFileViewMode()
  applyNetworkForm()
  updateTransfers()
  // The shell is rebuilt from scratch (boot and locale/theme rerenders), so the
  // inner list caches are reset before re-applying the current main page.
  taskLocalSignature = ''
  taskRemoteSignature = ''
  taskEmptySignature = ''
  trashPageSignature = ''
  applyMainPageVisibility()
  renderTaskCenter()
  renderTrashPage(trashEntries)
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
    const drawer = document.querySelector<HTMLElement>('.transfer-drawer')
    drawer?.classList.remove('is-hidden')
    drawer?.classList.add('is-expanded')
    document.querySelector<HTMLElement>('#transfer-heading')?.focus()
  })
  document.querySelector<HTMLButtonElement>('#close-transfers')?.addEventListener('click', () => {
    const drawer = document.querySelector<HTMLElement>('.transfer-drawer')
    drawer?.classList.remove('is-expanded')
    drawer?.classList.add('is-hidden')
    document.querySelector<HTMLAnchorElement>('a[href="#transfers"]')?.focus()
    showNotice(t('notice.panelHidden'))
  })
  document.querySelectorAll<HTMLAnchorElement>('[data-main-nav]').forEach((link) => {
    link.addEventListener('click', (event) => {
      event.preventDefault()
      const page = link.dataset.mainNav
      if (page === 'files' || page === 'tasks' || page === 'trash' || page === 'sync' || page === 'recent' || page === 'search' || page === 'recovery') switchMainPage(page)
    })
  })
  document.querySelector<HTMLButtonElement>('.avatar')?.addEventListener('click', () => openSettingsDialog())
  document.querySelector<HTMLButtonElement>('[data-account-export]')?.addEventListener('click', () => void exportRecoveryFlow())
  document.querySelector<HTMLButtonElement>('[data-account-dismiss]')?.addEventListener('click', () => {
    bannerDismissed = true
    renderAccountBanner()
  })
  const search = document.querySelector<HTMLInputElement>('#file-search')
  search?.addEventListener('input', () => {
    const query = search.value.trim()
    // Global search belongs to the files page: return there synchronously so the
    // existing directory/search logic below never competes with another page.
    if (activeMainPage !== 'files') {
      activeMainPage = 'files'
      applyMainPageVisibility()
    }
    window.clearTimeout(localSearchTimer)
    if (!invoke || activeSpaceId) {
      // Browser preview and remote spaces keep the original DOM row filter.
      const lower = query.toLocaleLowerCase()
      document.querySelectorAll<HTMLTableRowElement>('tbody tr').forEach((row) => {
        row.hidden = lower.length > 0 && !row.textContent?.toLocaleLowerCase().includes(lower)
      })
      return
    }
    if (!query) {
      localSearch = { query: '', total: 0, items: [] }
      currentLocalView = 'directory'
      const sameDirectory = localDirectory.path.toLowerCase() === currentPath.toLowerCase()
      visibleRows = sameDirectory ? localDirectory.items : []
      updateRows()
      void loadLocalDirectory(currentPath, sameDirectory ? localDirectory.offset : 0)
      return
    }
    localViewToken += 1
    localSearchTimer = window.setTimeout(() => {
      void loadLocalSearch(query)
    }, 120)
  })
  search?.addEventListener('keydown', (event) => {
    if (event.key !== 'Enter') return
    event.preventDefault()
    openGlobalSearchPage(search.value.trim())
  })
  document.querySelector<HTMLButtonElement>('[data-open-global-search]')?.addEventListener('click', () => {
    const value = document.querySelector<HTMLInputElement>('#file-search')?.value.trim() ?? ''
    openGlobalSearchPage(value)
  })
  document.querySelector<HTMLButtonElement>('[data-page-prev]')?.addEventListener('click', () => {
    if (activeSpaceId || currentLocalView !== 'directory' || localDirectory.offset <= 0) return
    void loadLocalDirectory(currentPath, Math.max(0, localDirectory.offset - LOCAL_PAGE_SIZE))
  })
  document.querySelector<HTMLButtonElement>('[data-page-next]')?.addEventListener('click', () => {
    if (activeSpaceId || currentLocalView !== 'directory') return
    if (localDirectory.offset + localDirectory.items.length >= localDirectory.total) return
    void loadLocalDirectory(currentPath, localDirectory.offset + LOCAL_PAGE_SIZE)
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
    if (invoke && !activeSpaceId) {
      // Local pages are ordered by SQLite (folders first, then name); sorting
      // only the current window would contradict the page boundaries.
      showNotice(t('notice.sortBackendOrder'))
      return
    }
    visibleRows = [...visibleRows].sort((left, right) => left.name.localeCompare(right.name, getLocale()))
    updateRows()
    showNotice(t('notice.sortApplied'))
  })
  document.querySelectorAll<HTMLButtonElement>('[data-file-view]').forEach((button) => {
    button.addEventListener('click', () => setFileViewMode(button.dataset.fileView === 'grid' ? 'grid' : 'list'))
  })
  bindTaskCenterPanel()
  bindTrashPanel()
  bindSyncCenterPanel()
  bindRecentSearchPanels()
  bindRecoveryPanel()
  bindMigrationPanel()
}

// Delegated handlers are attached once per shell render: task rows and trash rows
// are replaced by background polling, so per-row listeners would be lost or
// duplicated on every refresh.
function bindTaskCenterPanel() {
  const panel = document.querySelector<HTMLElement>('[data-main-panel="tasks"]')
  if (!panel) return
  panel.addEventListener('click', (event) => {
    if (!(event.target instanceof Element)) return
    const button = event.target.closest<HTMLButtonElement>('button')
    if (!button || button.disabled || !panel.contains(button)) return
    if (button.dataset.taskStatus !== undefined) {
      setTaskStatusFilter(button.dataset.taskStatus as TaskStatusFilter)
    } else if (button.dataset.taskLocalPrev !== undefined) {
      stepTaskPage(-1)
    } else if (button.dataset.taskLocalNext !== undefined) {
      stepTaskPage(1)
    } else if (button.dataset.taskRefresh !== undefined) {
      void loadTaskCenter(false)
    } else if (button.dataset.taskRetryFailed !== undefined) {
      void confirmRetryFailedTasks()
    } else if (button.dataset.localTaskStart !== undefined) {
      void setLocalTaskCommand(button, 'task_start', Number(button.dataset.localTaskStart))
    } else if (button.dataset.localTaskPause !== undefined) {
      void setLocalTaskCommand(button, 'task_pause', Number(button.dataset.localTaskPause))
    } else if (button.dataset.localTaskRetry !== undefined) {
      void setLocalTaskCommand(button, 'task_retry', Number(button.dataset.localTaskRetry))
    } else if (button.dataset.localTaskCancel !== undefined) {
      requestCancelLocalTask(Number(button.dataset.localTaskCancel))
    } else if (button.dataset.cancelJob !== undefined) {
      requestCancelJob(button.dataset.cancelJob)
    } else if (button.dataset.retryJob !== undefined) {
      requestRetryJob(button.dataset.retryJob)
    }
  })
  panel.addEventListener('change', (event) => {
    const target = event.target
    if (!(target instanceof HTMLSelectElement) || !target.matches('[data-task-source]')) return
    const value = target.value
    if (value === 'all' || value === 'remote' || value === 'local') setTaskSourceFilter(value)
  })
}

function bindTrashPanel() {
  const panel = document.querySelector<HTMLElement>('[data-main-panel="trash"]')
  if (!panel) return
  panel.addEventListener('click', (event) => {
    if (!(event.target instanceof Element)) return
    const button = event.target.closest<HTMLButtonElement>('button')
    if (!button || button.disabled || !panel.contains(button)) return
    if (button.dataset.trashPageRefresh !== undefined) {
      void loadTrash()
      return
    }
    if (button.dataset.trashPageEmpty !== undefined) {
      confirmEmptyTrash()
      return
    }
    const entries = trashEntries ?? []
    const restoreId = button.dataset.trashPageRestore
    if (restoreId !== undefined) {
      const entry = entries.find((item) => item.id === Number(restoreId))
      if (entry) void restoreTrashEntry(entry)
      return
    }
    const copyId = button.dataset.trashPageCopy
    if (copyId !== undefined) {
      const entry = entries.find((item) => item.id === Number(copyId))
      if (entry) confirmRestoreTrashCopy(entry)
      return
    }
    const deleteId = button.dataset.trashPageDelete
    if (deleteId !== undefined) {
      const entry = entries.find((item) => item.id === Number(deleteId))
      if (entry) confirmDeleteTrashEntry(entry)
    }
  })
}

function bindSyncCenterPanel() {
  const panel = document.querySelector<HTMLElement>('[data-main-panel="sync"]')
  if (!panel) return
  panel.addEventListener('click', (event) => {
    if (!(event.target instanceof Element)) return
    const button = event.target.closest<HTMLButtonElement>('button')
    if (!button || button.disabled || !panel.contains(button)) return
    if (button.dataset.syncRefresh !== undefined) {
      void loadSyncCenter()
      return
    }
    if (button.dataset.syncOpenSettings !== undefined) {
      openSettingsDialog()
      document.querySelector<HTMLButtonElement>('#settings-dialog [data-settings-jump="settings-imports"]')?.click()
      return
    }
    if (button.dataset.syncNew !== undefined) {
      openSyncDialog()
      return
    }
    const findProfile = (id?: string) => id !== undefined ? syncProfiles.find((item) => item.id === Number(id)) : undefined
    const previewProfile = findProfile(button.dataset.syncPreview)
    if (previewProfile) {
      void previewSyncProfile(previewProfile)
      return
    }
    const runsProfile = findProfile(button.dataset.syncRuns)
    if (runsProfile) {
      openSyncRuns(runsProfile)
      return
    }
    const editProfile = findProfile(button.dataset.syncEdit)
    if (editProfile) {
      openSyncDialog(editProfile)
      return
    }
    const deleteProfile = findProfile(button.dataset.syncDelete)
    if (deleteProfile) {
      confirmDeleteSyncProfile(deleteProfile)
      return
    }
    if (button.dataset.syncPreviewRun !== undefined) {
      confirmSyncPreviewRun()
      return
    }
    if (button.dataset.syncPreviewClose !== undefined) {
      closeSyncPreview()
      return
    }
    if (button.dataset.syncResolveResolution !== undefined) {
      const profileId = Number(button.dataset.syncResolveProfile)
      const relativePath = button.dataset.syncResolvePath ?? ''
      const raw = button.dataset.syncResolveResolution
      if (Number.isFinite(profileId) && relativePath !== '' && (raw === 'keep_local' || raw === 'keep_remote' || raw === 'both')) {
        void resolveSyncConflict(profileId, relativePath, raw)
      }
    }
  })
}

function bindRecentSearchPanels() {
  const recentPanel = document.querySelector<HTMLElement>('[data-main-panel="recent"]')
  recentPanel?.addEventListener('click', (event) => {
    if (!(event.target instanceof Element)) return
    const button = event.target.closest<HTMLButtonElement>('button')
    if (!button || button.disabled || !recentPanel.contains(button)) return
    if (button.dataset.recentRefresh !== undefined) {
      void loadRecentFiles()
      return
    }
    if (button.dataset.recentClear !== undefined) {
      confirmClearRecentFiles()
      return
    }
    if (button.dataset.recentPrev !== undefined) {
      recentFileOffset = Math.max(0, recentFileOffset - RECENT_FILE_PAGE_SIZE)
      void loadRecentFiles()
      return
    }
    if (button.dataset.recentNext !== undefined) {
      if (recentFilePage && recentFileOffset + RECENT_FILE_PAGE_SIZE < recentFilePage.total) {
        recentFileOffset += RECENT_FILE_PAGE_SIZE
        void loadRecentFiles()
      }
      return
    }
    const indexAttr = button.dataset.resultIndex
    if (indexAttr !== undefined) {
      const item = recentFilePage?.items[Number(indexAttr)]
      if (!item) return
      handleResultAction(item, button.dataset.resultAction ?? 'locate')
    }
  })

  const searchPanel = document.querySelector<HTMLElement>('[data-main-panel="search"]')
  searchPanel?.addEventListener('click', (event) => {
    if (!(event.target instanceof Element)) return
    const button = event.target.closest<HTMLButtonElement>('button')
    if (!button || button.disabled || !searchPanel.contains(button)) return
    if (button.dataset.searchRefresh !== undefined) {
      void runGlobalSearch()
      return
    }
    if (button.dataset.searchPrev !== undefined) {
      globalSearchOffset = Math.max(0, globalSearchOffset - GLOBAL_SEARCH_PAGE_SIZE)
      void runGlobalSearch()
      return
    }
    if (button.dataset.searchNext !== undefined) {
      if (globalSearchPage && globalSearchOffset + GLOBAL_SEARCH_PAGE_SIZE < globalSearchPage.total) {
        globalSearchOffset += GLOBAL_SEARCH_PAGE_SIZE
        void runGlobalSearch()
      }
      return
    }
    const indexAttr = button.dataset.resultIndex
    if (indexAttr !== undefined) {
      const item = globalSearchPage?.items[Number(indexAttr)]
      if (!item) return
      handleResultAction(item, button.dataset.resultAction ?? 'locate')
    }
  })
  searchPanel?.addEventListener('input', (event) => {
    const target = event.target
    if (!(target instanceof HTMLInputElement) || !target.matches('[data-search-query]')) return
    globalSearchQuery = target.value
    const topbarInput = document.querySelector<HTMLInputElement>('#file-search')
    if (topbarInput) topbarInput.value = target.value
    window.clearTimeout(globalSearchTimer)
    globalSearchTimer = window.setTimeout(() => {
      globalSearchOffset = 0
      void runGlobalSearch()
    }, 200)
  })
  searchPanel?.addEventListener('keydown', (event) => {
    if (event.key !== 'Enter') return
    const target = event.target
    if (target instanceof HTMLInputElement && target.matches('[data-search-query]')) {
      event.preventDefault()
      window.clearTimeout(globalSearchTimer)
      globalSearchOffset = 0
      void runGlobalSearch()
    }
  })
  searchPanel?.addEventListener('change', (event) => {
    const target = event.target
    if (!(target instanceof HTMLSelectElement) || !target.matches('[data-search-scope]')) return
    const value = target.value
    if (value === 'all' || value === 'local' || value === 'remote' || value === 'imported') {
      globalSearchScope = value
      globalSearchOffset = 0
      void runGlobalSearch()
    }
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
  renderSyncCenterProfiles(profiles)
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
  // All manual sync execution paths go through the plan preview first.
  document.querySelector<HTMLDialogElement>('#settings-dialog')?.close()
  switchMainPage('sync')
  void previewSyncProfile(profile)
}

async function startSyncRun(profile: SyncProfile, forceMassDelete = false) {
  if (!invoke) return
  try {
    await invoke('sync_run_start', {
      dataDir: await repositoryRoot(),
      profileId: profile.id,
      forceMassDelete,
    })
    syncPreview = null
    renderSyncPreview()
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
    const runs = await invoke<SyncRun[]>('sync_runs', { dataDir: await repositoryRoot(), profileId: profileId })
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
    const entries = await invoke<SyncDiffEntry[]>('sync_run_entries', { dataDir: await repositoryRoot(), runId })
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

function searchItemToFileRow(item: FileResultItem): FileRow {
  if (item.source === 'remote') {
    return {
      name: item.name,
      path: item.path,
      kind: item.path.toLowerCase().endsWith('.mp4') ? 'video' : 'file',
      modified: t('table.remoteVersion', { version: item.version ?? 1 }),
      size: item.size != null ? formatBytes(item.size) : t('table.sizeUnknown'),
      status: 'remote',
      remote: true,
    }
  }
  return localDirectoryRow({
    name: item.name,
    path: item.path,
    kind: 'file',
    size: item.size ?? 0,
    staging_state: item.staging_state ?? undefined,
  })
}

function fileResultRowsMarkup(items: FileResultItem[]) {
  return items.map((item, index) => {
    const meta: string[] = []
    meta.push(item.size != null ? formatBytes(item.size) : t('table.sizeUnknown'))
    if (item.source === 'remote' && item.version != null) meta.push(t('searchPage.version', { version: item.version }))
    if (item.staging_state) meta.push(stagedLabel(item.staging_state))
    if (item.source === 'imported') {
      if (item.source_title) meta.push(t('searchPage.fromChat', { title: item.source_title }))
      if (item.status && ['available', 'missing', 'inaccessible'].includes(item.status)) {
        meta.push(t(`imports.status.${item.status}` as Parameters<typeof t>[0]))
      }
      if (item.timestamp) meta.push(formatTrashTime(item.timestamp))
    }
    if (item.last_at != null) {
      const actionKey = item.last_action === 'preview'
        ? 'recentPage.action.preview'
        : item.last_action === 'download'
          ? 'recentPage.action.download'
          : 'recentPage.action.open'
      meta.push(`${t('recentPage.timeLabel')}: ${t(actionKey)} · ${formatTrashTime(item.last_at)}`)
    }
    const sourceLabel = t(`searchPage.source.${item.source}` as Parameters<typeof t>[0])
    const buttons = item.source === 'imported'
      ? `<button class="button secondary" type="button" data-result-index="${index}" data-result-action="imports">${escapeHtml(t('searchPage.locateImported'))}</button>`
      : `<button class="button secondary" type="button" data-result-index="${index}" data-result-action="locate">${escapeHtml(t('searchPage.locate'))}</button><button class="button secondary" type="button" data-result-index="${index}" data-result-action="actions">${escapeHtml(t('searchPage.actions'))}</button>`
    return `<li class="file-result-item" data-result-source="${item.source}" data-result-path="${escapeHtml(item.path)}">
      <div class="file-result-main">
        <div class="file-result-title"><span class="task-kind" data-source="${item.source}">${escapeHtml(sourceLabel)}</span><strong>${escapeHtml(item.name)}</strong></div>
        <div class="file-result-path">${escapeHtml(item.path)}</div>
        <div class="file-result-meta">${escapeHtml(meta.join(' · '))}</div>
      </div>
      <div class="file-result-actions">${buttons}</div>
    </li>`
  }).join('')
}

function handleResultAction(item: FileResultItem, action: string) {
  if (action === 'imports') {
    openImportedDialog()
    return
  }
  if (action === 'actions') {
    openFileActions(searchItemToFileRow(item))
    return
  }
  locateFileResult(item)
}

function locateFileResult(item: FileResultItem) {
  window.clearTimeout(localSearchTimer)
  window.clearTimeout(globalSearchTimer)
  const input = document.querySelector<HTMLInputElement>('#file-search')
  if (input) input.value = ''
  localSearch = { query: '', total: 0, items: [] }
  const lastSlash = item.path.lastIndexOf('/')
  const parent = lastSlash > 0 ? item.path.slice(0, lastSlash) : '/'
  if (item.source === 'imported') {
    openImportedDialog()
    return
  }
  if (item.source === 'remote') {
    const binding = remoteBindings
      .filter((candidate) => item.path === candidate.logical_path || item.path.startsWith(`${candidate.logical_path}/`))
      .sort((left, right) => right.logical_path.length - left.logical_path.length)[0]
    activeSpaceId = binding?.space_id ?? remoteSpaces[0]?.space_id
    currentPath = binding && parent.length < binding.logical_path.length ? binding.logical_path : parent
    switchMainPage('files')
    renderSpaceSwitcher()
    applyRemoteRows()
    window.setTimeout(() => highlightLocatedRow(item.path, currentPath, 0), 80)
    return
  }
  activeSpaceId = undefined
  switchMainPage('files')
  navigateTo(parent)
  window.setTimeout(() => highlightLocatedRow(item.path, parent, 0), 200)
}

function highlightLocatedRow(targetPath: string, parentPath: string, attempt: number) {
  const row = document.querySelector<HTMLTableRowElement>(`tbody tr[data-path="${CSS.escape(targetPath)}"]`)
  if (row && !row.hidden) {
    row.classList.add('is-located')
    row.scrollIntoView({ block: 'nearest' })
    window.setTimeout(() => row.classList.remove('is-located'), 3200)
    showNotice(t('searchPage.locatedFile', { name: fileName(targetPath) }))
    return
  }
  if (attempt < 6) {
    window.setTimeout(() => highlightLocatedRow(targetPath, parentPath, attempt + 1), 200)
    return
  }
  showNotice(t('searchPage.locateFolderOnly', { path: parentPath }))
}

async function loadRecentFiles() {
  const list = document.querySelector<HTMLElement>('[data-recent-list]')
  if (!list) return
  if (!invoke) {
    list.innerHTML = `<li class="space-empty">${escapeHtml(t('notice.actionUnavailable'))}</li>`
    setText('[data-recent-summary]', t('notice.actionUnavailable'))
    return
  }
  try {
    const token = ++recentFileToken
    const page = await invoke<RecentFilePage>('recent_files', {
      dataDir: await repositoryRoot(),
      offset: recentFileOffset,
      limit: RECENT_FILE_PAGE_SIZE,
    })
    if (token !== recentFileToken) return
    recentFilePage = page
    if (page.total === 0 && recentFileOffset > 0) {
      recentFileOffset = 0
      return loadRecentFiles()
    }
    setText('[data-recent-summary]', t('recentPage.summary', { count: page.total }))
    const signature = JSON.stringify(page)
    if (signature !== recentFileSignature) {
      recentFileSignature = signature
      list.innerHTML = page.items.length === 0
        ? `<li class="space-empty" data-recent-empty>${escapeHtml(t('recentPage.empty'))}</li>`
        : fileResultRowsMarkup(page.items)
    }
    const clear = document.querySelector<HTMLButtonElement>('[data-recent-clear]')
    if (clear) clear.disabled = page.total === 0
    const pager = document.querySelector<HTMLElement>('[data-recent-pager]')
    if (pager) pager.hidden = page.total === 0
    setText('[data-recent-page-status]', t('pagination.range', {
      start: page.total === 0 ? 0 : page.offset + 1,
      end: Math.min(page.offset + page.items.length, page.total),
      total: page.total,
    }))
    const prev = document.querySelector<HTMLButtonElement>('[data-recent-prev]')
    const next = document.querySelector<HTMLButtonElement>('[data-recent-next]')
    if (prev) prev.disabled = page.offset <= 0
    if (next) next.disabled = page.offset + page.items.length >= page.total
  } catch (error) {
    list.innerHTML = `<li class="space-empty">${escapeHtml(friendlyError(error))}</li>`
    setText('[data-recent-summary]', t('recentPage.failed', { error: friendlyError(error) }))
  }
}

function confirmClearRecentFiles() {
  if (!invoke) return
  openRiskDialog({
    level: 'yellow',
    title: t('recentPage.clearTitle'),
    body: t('recentPage.clearBody'),
    action: t('recentPage.clearAction'),
    risk: t('recentPage.clearRisk'),
    onConfirm: () => void clearRecentFiles(),
  })
}

async function clearRecentFiles() {
  if (!invoke) return
  try {
    await invoke('clear_recent_files', { dataDir: await repositoryRoot() })
    recentFileOffset = 0
    recentFileSignature = ''
    showNotice(t('recentPage.clearDone'))
    await loadRecentFiles()
  } catch (error) {
    showNotice(t('recentPage.failed', { error: friendlyError(error) }))
  }
}

function openGlobalSearchPage(query: string) {
  globalSearchQuery = query
  globalSearchOffset = 0
  globalSearchSignature = ''
  const topbarInput = document.querySelector<HTMLInputElement>('#file-search')
  if (topbarInput) topbarInput.value = query
  const pageInput = document.querySelector<HTMLInputElement>('[data-search-query]')
  if (pageInput) pageInput.value = query
  switchMainPage('search')
}

async function runGlobalSearch() {
  const list = document.querySelector<HTMLElement>('[data-search-results]')
  if (!list) return
  const pager = document.querySelector<HTMLElement>('[data-search-pager]')
  if (pager) pager.hidden = true
  if (!invoke) {
    list.innerHTML = `<li class="space-empty">${escapeHtml(t('notice.actionUnavailable'))}</li>`
    setText('[data-search-summary]', t('notice.actionUnavailable'))
    return
  }
  const query = globalSearchQuery.trim()
  globalSearchQuery = query
  const pageInput = document.querySelector<HTMLInputElement>('[data-search-query]')
  if (pageInput && pageInput.value !== query && document.activeElement !== pageInput) pageInput.value = query
  if (!query) {
    globalSearchToken += 1
    globalSearchPage = null
    globalSearchSignature = ''
    list.innerHTML = `<li class="space-empty">${escapeHtml(t('searchPage.prompt'))}</li>`
    setText('[data-search-summary]', t('searchPage.prompt'))
    setText('[data-search-scope-counts]', '')
    return
  }
  const token = ++globalSearchToken
  try {
    const page = await invoke<GlobalSearchPage>('global_search', {
      dataDir: await repositoryRoot(),
      query,
      scope: globalSearchScope,
      offset: globalSearchOffset,
      limit: GLOBAL_SEARCH_PAGE_SIZE,
    })
    if (token !== globalSearchToken) return
    if (page.total > 0 && page.items.length === 0 && globalSearchOffset > 0) {
      globalSearchOffset = Math.floor((page.total - 1) / GLOBAL_SEARCH_PAGE_SIZE) * GLOBAL_SEARCH_PAGE_SIZE
      void runGlobalSearch()
      return
    }
    globalSearchPage = page
    setText('[data-search-summary]', t('searchPage.summary', { total: page.total }))
    setText('[data-search-scope-counts]', t('searchPage.scopeCounts', {
      local: page.local_total,
      remote: page.remote_total,
      imported: page.imported_total,
    }))
    const signature = JSON.stringify({ offset: page.offset, items: page.items, scope: page.scope })
    if (signature !== globalSearchSignature) {
      globalSearchSignature = signature
      list.innerHTML = page.items.length === 0
        ? `<li class="space-empty" data-search-empty>${escapeHtml(t('searchPage.empty', { query: page.query }))}</li>`
        : fileResultRowsMarkup(page.items)
    }
    if (pager) pager.hidden = page.total === 0
    setText('[data-search-page-status]', t('pagination.range', {
      start: page.total === 0 ? 0 : page.offset + 1,
      end: Math.min(page.offset + page.items.length, page.total),
      total: page.total,
    }))
    const prev = document.querySelector<HTMLButtonElement>('[data-search-prev]')
    const next = document.querySelector<HTMLButtonElement>('[data-search-next]')
    if (prev) prev.disabled = page.offset <= 0
    if (next) next.disabled = page.offset + page.items.length >= page.total
  } catch (error) {
    if (token !== globalSearchToken) return
    list.innerHTML = `<li class="space-empty">${escapeHtml(friendlyError(error))}</li>`
    setText('[data-search-summary]', t('searchPage.failed', { error: friendlyError(error) }))
  }
}

function bindRecoveryPanel() {
  const panel = document.querySelector<HTMLElement>('[data-main-panel="recovery"]')
  if (!panel) return
  panel.addEventListener('click', (event) => {
    if (!(event.target instanceof Element)) return
    const button = event.target.closest<HTMLButtonElement>('button')
    if (!button || button.disabled || !panel.contains(button)) return
    if (button.dataset.recoverySettings !== undefined) {
      openSettingsDialog()
      document.querySelector<HTMLButtonElement>('#settings-dialog [data-settings-jump="settings-recovery"]')?.click()
      return
    }
    if (button.dataset.recoveryRefresh !== undefined) {
      void loadTimelineOptions()
      void loadRecoveryAuditPreview()
      if (timelinePath) void loadVersionTimeline(timelinePath)
      return
    }
    if (button.dataset.timelineLoad !== undefined) {
      const value = document.querySelector<HTMLInputElement>('[data-timeline-path]')?.value.trim() ?? ''
      timelinePath = value
      void loadVersionTimeline(value)
      return
    }
    const version = button.dataset.versionDownload
    if (version !== undefined && versionTimeline) {
      void downloadRemoteVersion(versionTimeline.path, Number(version))
      return
    }
    if (button.dataset.versionLocate !== undefined && versionTimeline) {
      locateFileResult({ source: 'remote', name: fileName(versionTimeline.path), path: versionTimeline.path })
      return
    }
    const trashIndex = button.dataset.trashTimelineIndex
    if (trashIndex !== undefined && versionTimeline) {
      const entry = versionTimeline.trash[Number(trashIndex)]
      if (!entry) return
      if (button.dataset.trashTimelineRestore === 'copy') {
        openRiskDialog({
          level: 'yellow',
          title: t('risk.restoreTrash.title'),
          body: t('risk.restoreTrash.body'),
          action: t('risk.restoreTrash.action'),
          risk: t('risk.restoreTrash.level'),
          input: { label: t('risk.restoreTrash.label'), placeholder: t('risk.restoreTrash.placeholder'), required: true },
          onConfirm: (value) => {
            if (value) void restoreTrashEntry(entry, value).then(() => loadVersionTimeline())
          },
        })
      } else {
        void restoreTrashEntry(entry).then(() => loadVersionTimeline())
      }
      return
    }
    if (button.dataset.recoveryAction !== undefined) {
      void runRecoveryCenterAction(button.dataset.recoveryAction)
    }
  })
  panel.addEventListener('keydown', (event) => {
    if (event.key !== 'Enter') return
    const target = event.target
    if (target instanceof HTMLInputElement && target.matches('[data-timeline-path]')) {
      event.preventDefault()
      timelinePath = target.value.trim()
      void loadVersionTimeline(timelinePath)
    }
  })
}

function openVersionTimeline(path: string) {
  timelinePath = path
  const input = document.querySelector<HTMLInputElement>('[data-timeline-path]')
  if (input) input.value = path
  switchMainPage('recovery')
  void loadVersionTimeline(path)
}

function loadTimelineOptions() {
  const datalist = document.querySelector<HTMLDataListElement>('[data-timeline-options]')
  if (!datalist) return
  const paths = [...new Set(remoteVersions.map((version) => version.path))]
  datalist.innerHTML = paths.map((path) => `<option value="${escapeHtml(path)}"></option>`).join('')
}

async function loadVersionTimeline(pathOverride?: string) {
  const status = document.querySelector<HTMLElement>('[data-timeline-status]')
  if (!status) return
  if (!invoke) {
    status.textContent = t('notice.actionUnavailable')
    return
  }
  const input = document.querySelector<HTMLInputElement>('[data-timeline-path]')
  const path = (pathOverride ?? input?.value ?? timelinePath).trim()
  if (!path) {
    versionTimeline = null
    setText('[data-timeline-summary]', '')
    status.textContent = t('recoveryPage.timelineEmpty')
    document.querySelectorAll<HTMLElement>('[data-timeline-remote-group], [data-timeline-trash-group], [data-timeline-draft]').forEach((el) => { el.hidden = true })
    return
  }
  timelinePath = path
  if (input && input.value !== path) input.value = path
  const token = ++timelineToken
  status.textContent = t('common.loading')
  try {
    const result = await invoke<FileVersionTimeline>('file_version_timeline', {
      dataDir: await repositoryRoot(),
      path,
    })
    if (token !== timelineToken) return
    versionTimeline = result
    renderVersionTimeline(result)
  } catch (error) {
    if (token !== timelineToken) return
    status.textContent = t('recoveryPage.failed', { error: friendlyError(error) })
  }
}

function renderVersionTimeline(result: FileVersionTimeline) {
  const status = document.querySelector<HTMLElement>('[data-timeline-status]')
  setText('[data-timeline-summary]', t('recoveryPage.timelineSummary', { remote: result.remote.length, trash: result.trash.length }))
  if (status) status.textContent = result.remote.length === 0 && result.trash.length === 0 ? t('recoveryPage.timelineNotFound') : ''
  const draft = document.querySelector<HTMLElement>('[data-timeline-draft]')
  if (draft) {
    draft.hidden = !result.staged
    draft.textContent = result.staged
      ? t('recoveryPage.stagedDraft', { size: formatBytes(result.staged.size), state: stagedLabel(result.staged.state) })
      : ''
  }
  const remoteGroup = document.querySelector<HTMLElement>('[data-timeline-remote-group]')
  const remoteList = document.querySelector<HTMLElement>('[data-timeline-remote]')
  if (remoteGroup && remoteList) {
    remoteGroup.hidden = result.remote.length === 0
    const latest = result.remote.reduce((max, item) => Math.max(max, item.version), 0)
    remoteList.innerHTML = result.remote.map((item) => {
      const tags = [
        item.multipart ? t('recoveryPage.multipartTag') : '',
        item.encrypted ? t('recoveryPage.encryptedTag') : '',
      ].filter(Boolean).join(' · ')
      const shaShort = `${item.sha256.slice(0, 16)}…`
      return `<li class="file-result-item version-timeline-row" data-remote-version="${item.version}">
        <div class="file-result-main">
          <div class="file-result-title"><span class="task-kind" data-source="remote">${escapeHtml(t('searchPage.version', { version: item.version }))}</span><strong>${escapeHtml(fileName(item.path))}</strong>${item.version === latest ? `<span class="task-kind" data-source="local">${escapeHtml(t('recoveryPage.latestBadge'))}</span>` : ''}</div>
          <div class="file-result-path">${escapeHtml(t('recoveryPage.messageRef', { message: item.message_id, chat: item.chat_id }))}${tags ? ` · ${escapeHtml(tags)}` : ''}</div>
          <div class="file-result-meta"><code title="${escapeHtml(item.sha256)}">SHA-256 ${escapeHtml(shaShort)}</code></div>
        </div>
        <div class="file-result-actions"><button class="button secondary" type="button" data-version-download="${item.version}">${escapeHtml(t('recoveryPage.downloadVersion'))}</button><button class="button secondary" type="button" data-version-locate="1">${escapeHtml(t('searchPage.locate'))}</button></div>
      </li>`
    }).join('')
  }
  const trashGroup = document.querySelector<HTMLElement>('[data-timeline-trash-group]')
  const trashList = document.querySelector<HTMLElement>('[data-timeline-trash]')
  if (trashGroup && trashList) {
    trashGroup.hidden = result.trash.length === 0
    trashList.innerHTML = result.trash.map((entry, index) => `<li class="file-result-item version-timeline-row" data-timeline-trash-id="${entry.id}">
      <div class="file-result-main">
        <div class="file-result-title"><strong>${escapeHtml(entry.name)}</strong></div>
        <div class="file-result-path">${escapeHtml(entry.original_path)} · ${escapeHtml(t('recoveryPage.deletedAt', { time: formatTrashTime(entry.deleted_at) }))}</div>
        <div class="file-result-meta">${escapeHtml(formatBytes(entry.size))}${entry.sha256 ? ` · SHA-256 ${escapeHtml(entry.sha256.slice(0, 16))}…` : ''}</div>
      </div>
      <div class="file-result-actions"><button class="button secondary" type="button" data-trash-timeline-index="${index}" data-trash-timeline-restore="original">${escapeHtml(t('recoveryPage.restoreOriginal'))}</button><button class="button secondary" type="button" data-trash-timeline-index="${index}" data-trash-timeline-restore="copy">${escapeHtml(t('recoveryPage.restoreCopy'))}</button></div>
    </li>`).join('')
  }
}

async function downloadRemoteVersion(path: string, version: number) {
  if (!invoke || !saveFile) {
    showNotice(t('notice.actionUnavailable'))
    return
  }
  if (!desktopStatus.session?.credentials_loaded) {
    showNotice(t('login.requiredForAction'))
    openLoginDialog()
    return
  }
  const destination = await saveFile({ defaultPath: fileName(path) })
  if (!destination) return
  openRiskDialog({
    level: 'yellow',
    title: t('recoveryPage.downloadVersionTitle'),
    body: t('recoveryPage.downloadVersionBody', { version }),
    action: t('recoveryPage.downloadVersion'),
    risk: t('risk.downloadRemote.level'),
    onConfirm: () => void startRemoteVersionDownload(path, destination, version),
  })
}

async function startRemoteVersionDownload(path: string, destination: string, version: number) {
  if (!invoke) return
  try {
    await invoke('remote_download_start', { dataDir: await repositoryRoot(), path, destination, version })
    showNotice(t('recoveryPage.downloadQueued', { version }))
    setText('[data-timeline-status]', t('recoveryPage.downloadQueued', { version }))
    await loadJobs()
  } catch (error) {
    showNotice(t('notice.remoteActionFailed', { error: friendlyError(error) }))
  }
}

function showRecoveryReport(selector: string, lines: string[], ok = true) {
  const box = document.querySelector<HTMLElement>(selector)
  if (!box) return
  box.hidden = false
  box.classList.toggle('is-error', !ok)
  box.innerHTML = lines.map((line) => `<p>${escapeHtml(line)}</p>`).join('')
}

function pickSinglePath(selected: string | string[] | null): string | undefined {
  const value = Array.isArray(selected) ? selected[0] : selected
  return value && value.trim() ? value : undefined
}

async function runRecoveryCenterAction(action: string) {
  if (!invoke) {
    showNotice(t('notice.actionUnavailable'))
    return
  }
  try {
    if (action === 'coverage') {
      const coverage = await invoke<{
        local_files?: number
        local_bytes?: number
        remote_references?: number
        remote_covered?: number
        remote_only?: number
        coverage_basis_points?: number
      }>('content_backup_coverage', { dataDir: await repositoryRoot() })
      showRecoveryReport('[data-backup-report]', [t('settings.recovery.backupCoverageResult', {
        files: coverage.local_files ?? 0,
        bytes: formatBytes(coverage.local_bytes ?? 0),
        remote: coverage.remote_references ?? 0,
        covered: coverage.remote_covered ?? 0,
        only: coverage.remote_only ?? 0,
        percent: Math.round((coverage.coverage_basis_points ?? 0) / 100),
      })])
      return
    }
    if (action === 'verify-backup') {
      if (!openFiles) return showNotice(t('notice.actionUnavailable'))
      const directory = pickSinglePath(await openFiles({ directory: true, multiple: false }))
      if (!directory) return
      try {
        const report = await invoke<{ valid?: boolean; files?: number; bytes?: number; mismatches?: string[]; missing?: string[]; remote_only_references?: number }>('content_backup_verify', { directory })
        const lines = [t('recoveryPage.verifySummary', {
          status: report.valid ? t('recoveryPage.verifyOk') : t('recoveryPage.verifyBad'),
          files: report.files ?? 0,
          bytes: formatBytes(report.bytes ?? 0),
          mismatches: report.mismatches?.length ?? 0,
          missing: report.missing?.length ?? 0,
          only: report.remote_only_references ?? 0,
        })]
        if (report.mismatches?.length) lines.push(t('recoveryPage.mismatchList', { list: report.mismatches.slice(0, 10).join(', ') }))
        if (report.missing?.length) lines.push(t('recoveryPage.missingList', { list: report.missing.slice(0, 10).join(', ') }))
        showRecoveryReport('[data-backup-report]', lines, Boolean(report.valid))
      } catch (error) {
        showRecoveryReport('[data-backup-report]', [t('recoveryPage.verifyFailed', { error: friendlyError(error) })], false)
      }
      return
    }
    if (action === 'inspect-package') {
      if (!openFiles) return showNotice(t('notice.actionUnavailable'))
      const path = pickSinglePath(await openFiles({ multiple: false }))
      if (!path) return
      const pkg = await invoke<{ files?: unknown[]; directories?: unknown[] }>('recovery_inspect', { path })
      showRecoveryReport('[data-recovery-package-report]', [t('recoveryPage.inspectResult', { files: pkg.files?.length ?? 0, dirs: pkg.directories?.length ?? 0 })])
      return
    }
    if (action === 'export-package') {
      if (!saveFile) return showNotice(t('notice.actionUnavailable'))
      const output = await saveFile({ defaultPath: 'tele-drive-recovery.json' })
      if (!output) return
      openRiskDialog({
        level: 'yellow',
        title: t('risk.recoveryExport.title'),
        body: t('risk.recoveryExport.body'),
        action: t('risk.recoveryExport.action'),
        risk: t('risk.recoveryExport.level'),
        onConfirm: () => void doExportPackageReport(output),
      })
      return
    }
    if (action === 'export-backup') {
      if (!saveFile) return showNotice(t('notice.actionUnavailable'))
      const output = await saveFile({ defaultPath: 'tele-drive-content-backup' })
      if (!output) return
      openRiskDialog({
        level: 'yellow',
        title: t('risk.backupExport.title'),
        body: t('risk.backupExport.body'),
        action: t('risk.backupExport.action'),
        risk: t('risk.backupExport.level'),
        onConfirm: () => void doExportBackupReport(output),
      })
      return
    }
    if (action === 'restore-package') {
      if (!openFiles) return showNotice(t('notice.actionUnavailable'))
      const packagePath = pickSinglePath(await openFiles({ multiple: false }))
      if (!packagePath) return
      const destination = pickSinglePath(await openFiles({ directory: true, multiple: false }))
      if (!destination) return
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
        onConfirm: () => void doRestorePackageReport(packagePath, destination),
      })
      return
    }
    if (action === 'restore-backup') {
      if (!openFiles) return showNotice(t('notice.actionUnavailable'))
      if (isMounted()) {
        showNotice(t('notice.mountBlocksWrites'))
        return
      }
      const directory = pickSinglePath(await openFiles({ directory: true, multiple: false }))
      if (!directory) return
      openRiskDialog({
        level: 'yellow',
        title: t('recoveryPage.restoreBackupTitle'),
        body: t('recoveryPage.restoreBackupBody'),
        action: t('recoveryPage.restoreBackupAction'),
        risk: t('recoveryPage.restoreBackupRisk'),
        acknowledge: true,
        onConfirm: () => void doRestoreBackupReport(directory),
      })
    }
  } catch (error) {
    showNotice(t('recoveryPage.failed', { error: friendlyError(error) }))
  }
}

async function doExportPackageReport(output: string) {
  if (!invoke) return
  try {
    const report = await invoke<{ package?: { files?: number }; catalogue?: { directories?: number } }>('recovery_export', { dataDir: await repositoryRoot(), output })
    const text = t('notice.recoveryExported', { files: report.package?.files ?? 0, dirs: report.catalogue?.directories ?? 0 })
    showRecoveryReport('[data-recovery-package-report]', [text])
    showNotice(text)
  } catch (error) {
    showRecoveryReport('[data-recovery-package-report]', [t('notice.recoveryExportFailed', { error: friendlyError(error) })], false)
  }
}

async function doExportBackupReport(output: string) {
  if (!invoke) return
  try {
    const report = await invoke<{ files?: number; bytes?: number; remote_only_references?: number; total_remote_references?: number }>('content_backup_export', { dataDir: await repositoryRoot(), destination: output })
    const text = t('settings.recovery.backupExported', {
      files: report.files ?? 0,
      bytes: formatBytes(report.bytes ?? 0),
      only: report.remote_only_references ?? 0,
      remote: report.total_remote_references ?? 0,
    })
    showRecoveryReport('[data-backup-report]', [text])
    showNotice(text)
  } catch (error) {
    showRecoveryReport('[data-backup-report]', [t('settings.recovery.backupExportFailed', { error: friendlyError(error) })], false)
  }
}

async function doRestorePackageReport(packagePath: string, destination: string) {
  if (!invoke) return
  if (!desktopStatus.session?.credentials_loaded) {
    showNotice(t('login.requiredForAction'))
    openLoginDialog()
    return
  }
  try {
    await invoke('remote_restore_start', { dataDir: await repositoryRoot(), package: packagePath, destination })
    showRecoveryReport('[data-recovery-package-report]', [t('recoveryPage.restoreQueued')])
    showNotice(t('notice.recoveryRestoreQueued'))
    await loadJobs()
  } catch (error) {
    showRecoveryReport('[data-recovery-package-report]', [t('notice.remoteActionFailed', { error: friendlyError(error) })], false)
  }
}

async function doRestoreBackupReport(directory: string) {
  if (!invoke) return
  try {
    const report = await invoke<{ restored?: number; skipped_existing?: number; bytes?: number }>('content_backup_restore', { dataDir: await repositoryRoot(), directory })
    showRecoveryReport('[data-backup-report]', [t('recoveryPage.restoreSummary', {
      restored: report.restored ?? 0,
      bytes: formatBytes(report.bytes ?? 0),
      skipped: report.skipped_existing ?? 0,
    })])
    await Promise.all([loadLocalCatalogue(true), loadDesktopStatus()])
    if (timelinePath) await loadVersionTimeline(timelinePath)
  } catch (error) {
    showRecoveryReport('[data-backup-report]', [t('recoveryPage.restoreBackupFailed', { error: friendlyError(error) })], false)
  }
}

async function loadRecoveryAuditPreview() {
  const list = document.querySelector<HTMLElement>('[data-recovery-audit-list]')
  if (!list) return
  if (!invoke) {
    list.innerHTML = `<p class="space-empty">${escapeHtml(t('notice.actionUnavailable'))}</p>`
    return
  }
  try {
    const runs = await invoke<BackupAuditRun[]>('backup_audit_history', { dataDir: await repositoryRoot(), limit: 10 })
    setText('[data-recovery-audit-count]', String(runs.length))
    if (runs.length === 0) {
      list.innerHTML = `<p class="space-empty">${escapeHtml(t('recoveryPage.noAudit'))}</p>`
      return
    }
    list.innerHTML = runs.map((run) => {
      const time = formatTrashTime(run.checked_at)
      const meta = t('recoveryPage.auditRow', {
        percent: Math.round((run.coverage_basis_points ?? 0) / 100),
        files: run.local_files ?? 0,
        alerts: (run.alerts ?? []).length,
      })
      const alerts = (run.alerts ?? []).slice(0, 3).map((alert) => alert.message || alert.code).filter(Boolean).join(' · ')
      return `<article class="trash-row"><div class="trash-info"><strong>#${run.id} · ${escapeHtml(auditStatusLabel(run.status))} · ${escapeHtml(time)}</strong><span>${escapeHtml(meta)}</span><em>${escapeHtml(alerts)}</em></div></article>`
    }).join('')
  } catch (error) {
    list.innerHTML = `<p class="space-empty">${escapeHtml(friendlyError(error))}</p>`
  }
}

let licensesCacheText: string | null = null

async function openLicensesDialog() {
  const dialog = document.querySelector<HTMLDialogElement>('#licenses-dialog')
  if (!dialog) return
  dialog.showModal()
  if (licensesCacheText !== null) {
    renderLicenseFilter()
    return
  }
  const pre = dialog.querySelector<HTMLElement>('[data-license-content]')
  if (pre) pre.textContent = t('licenses.loading')
  if (!invoke) {
    if (pre) pre.textContent = t('notice.actionUnavailable')
    return
  }
  try {
    licensesCacheText = await invoke<string>('third_party_notices')
    renderLicenseFilter()
  } catch (error) {
    if (pre) pre.textContent = friendlyError(error)
  }
}

function renderLicenseFilter() {
  const pre = document.querySelector<HTMLElement>('[data-license-content]')
  if (!pre || licensesCacheText === null) return
  const query = document.querySelector<HTMLInputElement>('[data-license-filter]')?.value.trim().toLowerCase() ?? ''
  if (!query) {
    pre.textContent = licensesCacheText
    return
  }
  const blocks = licensesCacheText.split(/\n\n+/)
  const matched = blocks.filter((block) => block.toLowerCase().includes(query)).slice(0, 150)
  pre.textContent = matched.length > 0 ? matched.join('\n\n') : t('migration.jobsEmpty')
}

type MigrationJobInfo = {
  id: number
  source_account_id: string
  target_account_id: string
  path: string
  status: string
  bundle_path?: string | null
}
type MigrationJobEntry = {
  job: MigrationJobInfo
  summary: { job_id: number; total_items: number; pending_items: number; failed_items: number; verified_items: number; uploaded_items: number; skipped_items: number }
}
type MigrationItemRow = {
  source_path: string
  target_path: string
  status: string
  size?: number
  target_message_id?: number | null
  target_version?: number | null
  error?: string | null
}

let migrationJobsCache: MigrationJobEntry[] = []
let migrationDetailId: number | null = null
let migrationDetailCache: MigrationItemRow[] = []

function bindMigrationPanel() {
  const panel = document.querySelector<HTMLElement>('[data-migration-card]')
  if (!panel) return
  panel.addEventListener('click', (event) => {
    if (!(event.target instanceof Element)) return
    const button = event.target.closest<HTMLButtonElement>('button')
    if (!button || button.disabled || !panel.contains(button)) return
    const runJobId = button.dataset.migrationRunJob
    if (runJobId !== undefined) {
      const entry = migrationJobsCache.find((item) => item.job.id === Number(runJobId))
      if (entry?.job.bundle_path) confirmRunMigrationBundle(entry.job.bundle_path)
      return
    }
    const detailId = button.dataset.migrationDetail
    if (detailId !== undefined) {
      void loadMigrationDetail(Number(detailId))
      return
    }
    const action = button.dataset.migrationBtn
    if (!action) return
    if (action === 'browse-bundle') {
      void browseMigrationBundle()
    } else if (action === 'use-current') {
      const userId = desktopStatus.session?.user_id
      if (userId) {
        const input = panel.querySelector<HTMLInputElement>('[data-migration-target]')
        if (input) input.value = String(userId)
        const source = panel.querySelector<HTMLInputElement>('[data-migration-source]')
        if (source && !source.value) source.focus()
      } else {
        showNotice(t('login.requiredForAction'))
      }
    } else if (action === 'plan') {
      void planMigrationFromForm(false)
    } else if (action === 'plan-run') {
      void planMigrationFromForm(true)
    } else if (action === 'refresh') {
      void loadMigrationJobs()
    } else if (action === 'export-bundle') {
      void exportMigrationBundleFromForm()
    } else if (action === 'browse-takeover') {
      void browseTakeoverSource()
    } else if (action === 'takeover') {
      confirmSpaceTakeover()
    }
  })
}

function showMigrationReport(lines: string[], ok = true) {
  showRecoveryReport('[data-migration-report]', lines, ok)
}

function migrationFormIds(requireBoth = true): { source: string; target: string; bundle: string; serverCopy: boolean } | null {
  const card = document.querySelector<HTMLElement>('[data-migration-card]')
  const source = card?.querySelector<HTMLInputElement>('[data-migration-source]')?.value.trim() ?? ''
  const target = (card?.querySelector<HTMLInputElement>('[data-migration-target]')?.value.trim() ?? '') || String(desktopStatus.session?.user_id ?? '')
  const bundle = card?.querySelector<HTMLInputElement>('[data-migration-bundle]')?.value.trim() ?? ''
  const serverCopy = card?.querySelector<HTMLInputElement>('[data-migration-server-copy]')?.checked ?? false
  if ((requireBoth && (!source || !target)) || (source && !/^\d+$/.test(source)) || (target && !/^\d+$/.test(target))) {
    showMigrationReport([t('migration.invalidIds')], false)
    return null
  }
  return { source, target, bundle, serverCopy }
}

async function browseTakeoverSource() {
  if (!openFiles) {
    showNotice(t('notice.actionUnavailable'))
    return
  }
  const selected = pickSinglePath(await openFiles({ directory: false, multiple: false }))
  if (!selected) return
  const input = document.querySelector<HTMLInputElement>('[data-takeover-source]')
  if (input) input.value = selected
}

function confirmSpaceTakeover() {
  if (!invoke) {
    showNotice(t('notice.actionUnavailable'))
    return
  }
  const source = document.querySelector<HTMLInputElement>('[data-takeover-source]')?.value.trim() ?? ''
  if (!source) {
    showMigrationReport([t('migration.takeoverNeedSource')], false)
    return
  }
  openRiskDialog({
    level: 'yellow',
    title: t('migration.takeoverConfirmTitle'),
    body: t('migration.takeoverConfirmBody'),
    action: t('migration.takeoverBtn'),
    risk: t('migration.takeoverConfirmRisk'),
    onConfirm: () => void runSpaceTakeover(source),
  })
}

async function runSpaceTakeover(sourceSpace: string) {
  if (!invoke) return
  try {
    const result = await invoke<{ space?: { directories?: number; target_account_id?: string } }>('space_takeover', {
      dataDir: await repositoryRoot(),
      sourceSpace,
    })
    const space = result.space
    showMigrationReport([t('migration.takeoverDone', {
      directories: space?.directories ?? 0,
      target: space?.target_account_id ?? String(desktopStatus.session?.user_id ?? ''),
    })])
    showNotice(t('migration.takeoverDoneShort'))
    await Promise.all([loadDesktopStatus(), loadRemoteCatalogue()])
  } catch (error) {
    showMigrationReport([t('migration.loadJobsFailed', { error: friendlyError(error) })], false)
  }
}

function migrationPathLabel(path: string) {
  const key = `migration.path.${path}` as Parameters<typeof t>[0]
  const label = t(key)
  return label === key ? path : label
}

async function browseMigrationBundle() {
  if (!openFiles) {
    showNotice(t('notice.actionUnavailable'))
    return
  }
  const selected = pickSinglePath(await openFiles({ directory: true, multiple: false }))
  if (!selected) return
  const input = document.querySelector<HTMLInputElement>('[data-migration-bundle]')
  if (input) input.value = selected
}

async function planMigrationFromForm(runNow: boolean) {
  if (!invoke) {
    showNotice(t('notice.actionUnavailable'))
    return
  }
  const form = migrationFormIds(true)
  if (!form || !form.source || !form.target) {
    showMigrationReport([t('migration.invalidIds')], false)
    return
  }
  try {
    const plan = await invoke<{ path?: string; job?: { id: number; source_account_id?: string; target_account_id?: string } }>('migration_plan', {
      dataDir: await repositoryRoot(),
      sourceAccount: form.source,
      targetAccount: form.target,
      sourceSpace: null,
      targetSpace: null,
      serverCopyAvailable: form.serverCopy,
      bundle: form.bundle || null,
    })
    const path = String(plan.path ?? '')
    showMigrationReport([t('migration.planResult', {
      path: migrationPathLabel(path),
      id: plan.job?.id ?? 0,
      source: plan.job?.source_account_id ?? form.source,
      target: plan.job?.target_account_id ?? form.target,
    })])
    await loadMigrationJobs()
    if (runNow) {
      if (path !== 'download_reupload') {
        showMigrationReport([t('migration.notExecutable', { path: migrationPathLabel(path) })], false)
        return
      }
      if (!form.bundle) {
        showMigrationReport([t('migration.needBundle')], false)
        return
      }
      confirmRunMigrationBundle(form.bundle)
    }
  } catch (error) {
    showMigrationReport([t('migration.loadJobsFailed', { error: friendlyError(error) })], false)
  }
}

function confirmRunMigrationBundle(bundlePath: string) {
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
    level: 'red',
    title: t('migration.runConfirmTitle'),
    body: t('migration.runConfirmBody'),
    action: t('migration.planAndRun'),
    risk: t('migration.runConfirmRisk'),
    acknowledge: true,
    onConfirm: () => void startMigrationBundle(bundlePath),
  })
}

async function startMigrationBundle(bundlePath: string) {
  if (!invoke) return
  try {
    const result = await invoke<{ job?: { title?: string; id?: string } }>('migration_run_start', {
      dataDir: await repositoryRoot(),
      bundlePath,
      partSize: 8 * 1024 * 1024,
    })
    const title = result.job?.title ?? bundlePath
    showMigrationReport([t('migration.queued', { title })])
    showNotice(t('migration.queued', { title }))
    await Promise.all([loadJobs(), loadMigrationJobs()])
  } catch (error) {
    showMigrationReport([t('migration.loadJobsFailed', { error: friendlyError(error) })], false)
  }
}

async function exportMigrationBundleFromForm() {
  if (!invoke || !saveFile) {
    showNotice(t('notice.actionUnavailable'))
    return
  }
  const card = document.querySelector<HTMLElement>('[data-migration-card]')
  let source = card?.querySelector<HTMLInputElement>('[data-migration-source]')?.value.trim() ?? ''
  const target = card?.querySelector<HTMLInputElement>('[data-migration-target]')?.value.trim() ?? ''
  if (!source && desktopStatus.session?.user_id) source = String(desktopStatus.session.user_id)
  if (!/^\d+$/.test(source) || !/^\d+$/.test(target)) {
    showMigrationReport([t('migration.invalidIds')], false)
    return
  }
  if (source === target) {
    showMigrationReport([t('migration.idsMustDiffer')], false)
    return
  }
  const destination = await saveFile({ defaultPath: `migration-bundle-${source}-to-${target}` })
  if (!destination) return
  const encrypted = card?.querySelector<HTMLInputElement>('[data-migration-encrypted]')?.checked ?? false
  openRiskDialog({
    level: 'yellow',
    title: t('migration.exportBtn'),
    body: t(encrypted ? 'migration.exportEncryptedHint' : 'migration.exportBundleHint'),
    action: t('migration.exportBtn'),
    risk: t(encrypted ? 'migration.exportEncryptedRisk' : 'migration.exportRisk'),
    onConfirm: () => void runExportMigrationBundle(destination, source, target, encrypted),
  })
}

async function runExportMigrationBundle(destination: string, sourceAccount: string, targetAccount: string, encrypted = false) {
  if (!invoke) return
  try {
    const report = await invoke<{ backup?: { directory?: string; files?: number; bytes?: number }; manifest?: string; encrypted?: boolean }>('migration_bundle_export', {
      dataDir: await repositoryRoot(),
      destination,
      sourceAccount,
      targetAccount,
      encrypted,
    })
    const dir = report.backup?.directory ?? destination
    const input = document.querySelector<HTMLInputElement>('[data-migration-bundle]')
    if (input) input.value = dir
    const wasEncrypted = report.encrypted ?? encrypted
    showMigrationReport([t(wasEncrypted ? 'migration.exportedEncrypted' : 'migration.exported', {
      files: report.backup?.files ?? 0,
      bytes: formatBytes(report.backup?.bytes ?? 0),
      path: report.manifest ?? dir,
    })])
  } catch (error) {
    showMigrationReport([t('migration.loadJobsFailed', { error: friendlyError(error) })], false)
  }
}

async function loadMigrationJobs() {
  const list = document.querySelector<HTMLElement>('[data-migration-jobs]')
  if (!list) return
  if (!invoke) {
    list.innerHTML = `<p class="space-empty">${escapeHtml(t('notice.actionUnavailable'))}</p>`
    return
  }
  try {
    const entries = await invoke<MigrationJobEntry[]>('migration_jobs', { dataDir: await repositoryRoot() })
    migrationJobsCache = entries
    setText('[data-migration-job-count]', String(entries.length))
    list.innerHTML = entries.length === 0
      ? `<p class="space-empty">${escapeHtml(t('migration.jobsEmpty'))}</p>`
      : entries.map(({ job, summary }) => {
          const statusKey = `migration.status.${job.status}` as Parameters<typeof t>[0]
          const statusLabel = t(statusKey) === statusKey ? job.status : t(statusKey)
          const canRun = job.path === 'download_reupload' && Boolean(job.bundle_path) && job.status !== 'completed'
          return `<article class="trash-row migration-job-row" data-migration-job-id="${job.id}">
            <div class="trash-info"><strong>#${job.id} · ${escapeHtml(statusLabel)} · ${escapeHtml(migrationPathLabel(job.path))}</strong><span>${escapeHtml(`${job.source_account_id} → ${job.target_account_id}`)}${job.bundle_path ? ` · ${escapeHtml(job.bundle_path)}` : ''}</span><em>${escapeHtml(t('migration.summary', { total: summary.total_items, verified: summary.verified_items, pending: summary.pending_items, failed: summary.failed_items }))}</em></div>
            <div class="trash-actions">${canRun ? `<button class="button secondary" type="button" data-migration-run-job="${job.id}">${escapeHtml(t('migration.runJob'))}</button>` : ''}<button class="button secondary" type="button" data-migration-detail="${job.id}">${escapeHtml(t('migration.detailBtn'))}</button></div>
          </article>`
        }).join('')
    if (migrationDetailId !== null) renderMigrationDetailItems()
  } catch (error) {
    list.innerHTML = `<p class="space-empty">${escapeHtml(friendlyError(error))}</p>`
  }
}

async function loadMigrationDetail(jobId: number) {
  if (!invoke) return
  migrationDetailId = jobId
  try {
    const status = await invoke<{ items?: MigrationItemRow[] }>('migration_status', {
      dataDir: await repositoryRoot(),
      jobId,
    })
    if (migrationDetailId !== jobId) return
    migrationDetailCache = status.items ?? []
    renderMigrationDetailItems()
  } catch (error) {
    showMigrationReport([t('migration.loadJobsFailed', { error: friendlyError(error) })], false)
  }
}

function renderMigrationDetailItems() {
  const wrap = document.querySelector<HTMLElement>('[data-migration-detail-wrap]')
  const list = document.querySelector<HTMLElement>('[data-migration-detail-list]')
  const title = document.querySelector<HTMLElement>('[data-migration-detail-title]')
  if (!wrap || !list) return
  wrap.hidden = false
  if (title) title.textContent = `${t('migration.jobsTitle')} #${migrationDetailId}`
  list.innerHTML = migrationDetailCache.length === 0
    ? `<p class="space-empty">${escapeHtml(t('migration.jobsEmpty'))}</p>`
    : migrationDetailCache.slice(0, 100).map((item) => {
        const key = `migration.itemStatus.${item.status}` as Parameters<typeof t>[0]
        const label = t(key) === key ? item.status : t(key)
        const targetRef = item.target_message_id ? t('migration.targetMsg', { message: item.target_message_id, version: item.target_version ?? '' }) : ''
        return `<article class="trash-row"><div class="trash-info"><strong>${escapeHtml(item.source_path)}</strong><span>${escapeHtml(`${label}${targetRef ? ` · ${targetRef}` : ''}`)}</span><em>${escapeHtml(item.error ?? item.target_path)}</em></div></article>`
      }).join('')
}

function syncActionLabel(action: SyncDiffEntry['action']) {
  return t(`settings.sync.action.${action}` as Parameters<typeof t>[0])
}

function syncDiffStatusLabel(status: string) {
  const key = `settings.sync.diffStatus.${status}` as Parameters<typeof t>[0]
  const label = t(key)
  return label === key ? status : label
}

function syncReasonLabel(reason: string) {
  const key = `syncCenter.reason.${reason}` as Parameters<typeof t>[0]
  const label = t(key)
  return label === key ? reason : label
}

function syncResolutionLabel(resolution: SyncConflictResolutionValue) {
  return t(`syncCenter.resolution.${resolution}` as Parameters<typeof t>[0])
}

async function loadSyncCenter() {
  const list = document.querySelector<HTMLElement>('[data-sync-center-list]')
  if (!invoke) {
    if (list) list.innerHTML = `<p class="space-empty">${escapeHtml(t('notice.actionUnavailable'))}</p>`
    setText('[data-sync-center-summary]', t('notice.actionUnavailable'))
    return
  }
  try {
    const dataDir = await repositoryRoot()
    const [profiles, conflicts] = await Promise.all([
      invoke<SyncProfile[]>('sync_profiles', { dataDir }),
      invoke<SyncConflictCenter>('sync_conflict_center', { dataDir }),
    ])
    syncProfiles = profiles
    syncConflictCenter = conflicts ?? { pending: [], history: [] }
    renderSyncCenterProfiles(profiles)
    renderSyncConflictCenter()
    if (syncPreview) renderSyncPreview()
    setText('[data-sync-center-summary]', t('syncCenter.summary', {
      profiles: profiles.length,
      conflicts: syncConflictCenter.pending.length,
    }))
  } catch (error) {
    if (list) list.innerHTML = `<p class="space-empty">${escapeHtml(friendlyError(error))}</p>`
    setText('[data-sync-center-summary]', friendlyError(error))
  }
}

function renderSyncCenterProfiles(profiles: SyncProfile[]) {
  const list = document.querySelector<HTMLElement>('[data-sync-center-list]')
  if (!list) return
  setText('[data-sync-center-count]', String(profiles.length))
  if (profiles.length === 0) {
    list.innerHTML = `<div class="sync-profile-empty"><p class="space-empty">${escapeHtml(t('settings.sync.empty'))}</p><button class="button primary" type="button" data-sync-new>${escapeHtml(t('syncCenter.newProfile'))}</button></div>`
    return
  }
  list.innerHTML = profiles.map((profile) => {
    const enabled = profile.enabled ? t('settings.sync.enabledLabel') : t('settings.sync.disabledLabel')
    const last = profile.last_status && profile.last_run_at
      ? ` · ${t('settings.sync.lastRun', { status: syncStatusLabel(profile.last_status), time: formatTrashTime(profile.last_run_at) })}`
      : ''
    const deleteLabel = profile.allow_delete ? ` · ${t('settings.sync.allowDelete')}` : ''
    return `<article class="trash-row sync-profile-row" data-sync-profile-id="${profile.id}">
      <div class="trash-info"><strong>${escapeHtml(profile.name)}</strong><span>${escapeHtml(profile.local_root)} → ${escapeHtml(profile.destination_root)}</span><em>${escapeHtml(`${syncModeLabel(profile.mode)} · ${enabled}${deleteLabel}${last}`)}</em></div>
      <div class="trash-actions">
        <button class="button primary" type="button" data-sync-preview="${profile.id}">${escapeHtml(t('syncCenter.preview'))}</button>
        <button class="button secondary" type="button" data-sync-runs="${profile.id}">${escapeHtml(t('settings.sync.runs'))}</button>
        <button class="button secondary" type="button" data-sync-edit="${profile.id}">${escapeHtml(t('settings.sync.edit'))}</button>
        <button class="button danger" type="button" data-sync-delete="${profile.id}">${escapeHtml(t('settings.sync.delete'))}</button>
      </div>
    </article>`
  }).join('')
}

function renderSyncPreview() {
  const panel = document.querySelector<HTMLElement>('[data-sync-preview-panel]')
  if (!panel) return
  if (!syncPreview) {
    panel.hidden = true
    panel.innerHTML = ''
    return
  }
  const { profileId, plan } = syncPreview
  const profile = syncProfiles.find((item) => item.id === profileId)
  const name = profile?.name ?? `#${profileId}`
  const counts: Record<SyncDiffEntry['action'], number> = {
    upload: 0,
    download: 0,
    delete_remote: 0,
    delete_local: 0,
    conflict: 0,
    skip: 0,
  }
  let totalBytes = 0
  for (const entry of plan.entries) {
    counts[entry.action] += 1
    if (entry.size) totalBytes += entry.size
  }
  const deleteCount = counts.delete_remote + counts.delete_local
  const needsConfirmation = plan.run.status === 'needs_confirmation'
  const empty = plan.entries.length === 0
  panel.hidden = false
  const countOrder: SyncDiffEntry['action'][] = ['upload', 'download', 'delete_remote', 'delete_local', 'conflict', 'skip']
  const banners = [
    needsConfirmation ? `<div class="sync-plan-banner is-danger" data-sync-mass-delete-warning role="alert">${escapeHtml(t('syncCenter.bulkDeleteRisk'))}</div>` : '',
    !needsConfirmation && deleteCount > 0 ? `<div class="sync-plan-banner is-warning" data-sync-delete-warning role="status">${escapeHtml(t('syncCenter.deleteWarning'))}</div>` : '',
  ].join('')
  const rows = empty
    ? `<p class="sync-empty-plan" data-sync-empty-plan>${escapeHtml(t('syncCenter.emptyPlan'))}</p>`
    : `<ul class="sync-plan-entries">${plan.entries.map((entry) => {
        const statusClass = entry.status === 'failed' ? 'failed' : entry.status === 'done' ? 'completed' : entry.action === 'conflict' ? 'paused' : 'queued'
        let resolutionLine = ''
        if (entry.action === 'conflict') {
          const pending = syncConflictCenter.pending.find((item) => item.profile_id === profileId && item.entry.relative_path.toLowerCase() === entry.relative_path.toLowerCase())
          const chosen = pending?.resolution ? syncResolutionLabel(pending.resolution) : t('syncCenter.resolutionUnset')
          resolutionLine = `<span class="sync-entry-resolution" data-entry-resolution>${escapeHtml(t('syncCenter.conflictResolution', { resolution: chosen }))}</span>`
        }
        const meta = [
          syncReasonLabel(entry.reason),
          entry.size != null ? formatBytes(entry.size) : '',
          syncDiffStatusLabel(entry.status),
        ].filter(Boolean).join(' · ')
        return `<li class="sync-plan-entry" data-sync-entry-action="${entry.action}" data-sync-entry-path="${escapeHtml(entry.relative_path)}">
          <div class="sync-plan-entry-head"><span class="task-kind" data-kind="${entry.action}">${escapeHtml(syncActionLabel(entry.action))}</span><strong class="sync-entry-path">${escapeHtml(entry.relative_path)}</strong><span class="task-status-pill" data-state="${statusClass}">${escapeHtml(syncDiffStatusLabel(entry.status))}</span></div>
          <div class="sync-plan-entry-meta">${escapeHtml(meta)}</div>
          ${resolutionLine}
          ${entry.error ? `<p class="job-error">${escapeHtml(entry.error)}</p>` : ''}
        </li>`
      }).join('')}</ul>`
  panel.innerHTML = `
    <div class="sync-preview-heading">
      <div><span class="eyebrow">${escapeHtml(t('syncCenter.planTitle'))}</span><h2 id="sync-preview-title">${escapeHtml(name)}</h2><p class="sync-preview-sub">#${plan.run.id} · ${escapeHtml(formatTrashTime(plan.run.planned_at))}${profile ? ` · ${escapeHtml(syncModeLabel(profile.mode))}` : ''}</p></div>
      <div class="sync-preview-tools"><span class="task-status-pill" data-state="${needsConfirmation ? 'paused' : 'queued'}">${escapeHtml(syncStatusLabel(plan.run.status))}</span><button class="icon-button" type="button" data-sync-preview-close aria-label="${escapeHtml(t('syncCenter.closePreview'))}">${icon('close')}</button></div>
    </div>
    <div class="sync-plan-counts" aria-label="${escapeHtml(t('syncCenter.planTitle'))}">
      ${countOrder.map((kind) => `<span class="sync-count-chip" data-sync-count-kind="${kind}">${escapeHtml(t(`syncCenter.count.${kind}` as Parameters<typeof t>[0]))} <strong>${counts[kind]}</strong></span>`).join('')}
      <span class="sync-total-bytes">${escapeHtml(t('syncCenter.totalBytes', { bytes: formatBytes(totalBytes) }))}</span>
    </div>
    ${banners}
    ${rows}
    <div class="sync-preview-actions">
      <button class="button secondary" type="button" data-sync-preview-close>${escapeHtml(t('syncCenter.closePreview'))}</button>
      <button class="button ${deleteCount > 0 ? 'danger' : 'primary'}" type="button" data-sync-preview-run ${empty ? 'disabled' : ''}>${escapeHtml(t('syncCenter.execute'))}</button>
    </div>`
}

async function previewSyncProfile(profile: SyncProfile) {
  if (!invoke) {
    showNotice(t('notice.actionUnavailable'))
    return
  }
  try {
    const dataDir = await repositoryRoot()
    const plan = await invoke<SyncPlan>('sync_plan', { dataDir, profileId: profile.id, forceMassDelete: false })
    syncPreview = { profileId: profile.id, plan }
    syncConflictCenter = await invoke<SyncConflictCenter>('sync_conflict_center', { dataDir }) ?? { pending: [], history: [] }
    renderSyncConflictCenter()
    renderSyncPreview()
  } catch (error) {
    showNotice(t('syncCenter.planFailed', { error: friendlyError(error) }))
  }
}

function closeSyncPreview() {
  syncPreview = null
  renderSyncPreview()
}

function confirmSyncPreviewRun() {
  if (!syncPreview || !invoke) return
  if (isMounted()) {
    showNotice(t('notice.mountBlocksWrites'))
    return
  }
  if (!desktopStatus.session?.credentials_loaded) {
    showNotice(t('login.requiredForAction'))
    openLoginDialog()
    return
  }
  const { profileId, plan } = syncPreview
  const profile = syncProfiles.find((item) => item.id === profileId)
  if (!profile) {
    showNotice(t('syncCenter.planFailed', { error: profileId }))
    return
  }
  if (plan.entries.length === 0) {
    showNotice(t('syncCenter.nothingToRun'))
    return
  }
  const needsConfirmation = plan.run.status === 'needs_confirmation'
  const hasDeletes = plan.run.deletes_remote > 0 || plan.run.deletes_local > 0
  openRiskDialog({
    level: needsConfirmation || hasDeletes ? 'red' : 'yellow',
    title: t('risk.syncRun.title'),
    body: t(needsConfirmation ? 'syncCenter.bulkDeleteRisk' : hasDeletes ? 'risk.syncRun.bodyDelete' : 'risk.syncRun.bodySafe'),
    action: t('risk.syncRun.action'),
    risk: t(needsConfirmation ? 'syncCenter.bulkDeleteRisk' : hasDeletes ? 'risk.syncRun.levelDelete' : 'risk.syncRun.levelSafe'),
    acknowledge: needsConfirmation || hasDeletes || undefined,
    onConfirm: () => void startSyncRun(profile, needsConfirmation),
  })
}

function renderSyncConflictCenter() {
  const pendingHost = document.querySelector<HTMLElement>('[data-sync-conflict-pending]')
  const historyHost = document.querySelector<HTMLElement>('[data-sync-conflict-history]')
  if (!pendingHost || !historyHost) return
  const { pending, history } = syncConflictCenter
  setText('[data-sync-conflict-count]', t('syncCenter.conflictCount', { pending: pending.length, history: history.length }))
  if (pending.length === 0) {
    pendingHost.innerHTML = `<p class="space-empty">${escapeHtml(t('syncCenter.conflictEmpty'))}</p>`
  } else {
    pendingHost.innerHTML = pending.map((item) => {
      const entry = item.entry
      const selected = item.resolution ?? 'both'
      const badgeResolution = item.resolution ? syncResolutionLabel(item.resolution) : t('syncCenter.resolutionUnset')
      const localTime = item.local_modified_at ? formatTrashTime(item.local_modified_at) : t('syncCenter.unknown')
      const versionText = item.remote_version != null ? t('syncCenter.version', { version: item.remote_version }) : ''
      const button = (value: SyncConflictResolutionValue, label: string) =>
        `<button class="button ${value === selected ? 'primary' : 'secondary'}" type="button" data-sync-resolve-profile="${item.profile_id}" data-sync-resolve-path="${escapeHtml(entry.relative_path)}" data-sync-resolve-resolution="${value}" aria-pressed="${value === selected}">${escapeHtml(label)}</button>`
      return `<article class="sync-conflict-item" data-conflict-path="${escapeHtml(entry.relative_path)}" data-conflict-profile="${item.profile_id}">
        <div class="sync-conflict-head">
          <div><strong>${escapeHtml(entry.relative_path)}</strong><span>${escapeHtml(`${item.profile_name} · ${syncReasonLabel(entry.reason)}`)}</span></div>
          <span class="task-status-pill" data-state="paused">${escapeHtml(t('syncCenter.conflictResolution', { resolution: badgeResolution }))}</span>
        </div>
        <div class="sync-conflict-versions">
          <div class="sync-version">
            <h4>${escapeHtml(t('syncCenter.localVersion'))}</h4>
            <dl class="sync-version-fields">
              <dt>${escapeHtml(t('syncCenter.source'))}</dt><dd>${escapeHtml(entry.local_path ?? t('syncCenter.unknown'))}</dd>
              <dt>${escapeHtml(t('syncCenter.time'))}</dt><dd>${escapeHtml(localTime)}</dd>
              <dt>${escapeHtml(t('syncCenter.size'))}</dt><dd>${escapeHtml(entry.size != null ? formatBytes(entry.size) : t('syncCenter.unknown'))}</dd>
              <dt>${escapeHtml(t('syncCenter.sha256'))}</dt><dd><code>${escapeHtml(entry.local_sha256 ?? t('syncCenter.unknown'))}</code></dd>
            </dl>
          </div>
          <div class="sync-version">
            <h4>${escapeHtml(versionText || t('syncCenter.remoteVersionTitle'))}</h4>
            <dl class="sync-version-fields">
              <dt>${escapeHtml(t('syncCenter.source'))}</dt><dd>${escapeHtml(entry.remote_path ?? t('syncCenter.unknown'))}</dd>
              <dt>${escapeHtml(t('syncCenter.time'))}</dt><dd>${escapeHtml(formatTrashTime(item.planned_at))}</dd>
              <dt>${escapeHtml(t('syncCenter.size'))}</dt><dd>${escapeHtml(t('syncCenter.unknown'))}</dd>
              <dt>${escapeHtml(t('syncCenter.sha256'))}</dt><dd><code>${escapeHtml(entry.remote_sha256 ?? t('syncCenter.unknown'))}</code></dd>
            </dl>
          </div>
        </div>
        <div class="sync-conflict-actions" role="group" aria-label="${escapeHtml(t('syncCenter.actionGroup'))}">
          ${button('keep_local', t('syncCenter.resolution.keep_local'))}
          ${button('keep_remote', t('syncCenter.resolution.keep_remote'))}
          ${button('both', t('syncCenter.resolution.both'))}
        </div>
      </article>`
    }).join('')
  }
  if (history.length === 0) {
    historyHost.innerHTML = `<p class="space-empty">${escapeHtml(t('syncCenter.historyEmpty'))}</p>`
    return
  }
  historyHost.innerHTML = history.map((item) => {
    let detailText = ''
    try {
      const parsed = JSON.parse(item.details) as Record<string, unknown>
      if (item.kind === 'conflict_kept_both' && typeof parsed.conflict_path === 'string') {
        detailText = t('syncCenter.historyKeepBothDetail', { path: parsed.conflict_path })
      } else if (item.kind === 'conflict_resolved') {
        const resolution = parsed.resolution === 'keep_remote' ? t('syncCenter.resolution.keep_remote') : parsed.resolution === 'keep_local' ? t('syncCenter.resolution.keep_local') : item.details
        detailText = t('syncCenter.historyResolvedDetail', { resolution })
      }
    } catch {
      detailText = item.details
    }
    if (!detailText) detailText = item.kind === 'content_auto_merged' ? t('syncCenter.historyAutoMergedDetail') : item.details
    const kindKey = item.kind === 'conflict_kept_both'
      ? 'syncCenter.history.keep_both'
      : item.kind === 'content_auto_merged'
        ? 'syncCenter.history.content_auto_merged'
        : 'syncCenter.history.conflict_resolved'
    const label = t(kindKey)
    const runText = item.run_id != null ? ` · #${item.run_id}` : ''
    return `<article class="trash-row sync-history-row" data-history-kind="${escapeHtml(item.kind)}"><div class="trash-info"><strong>${escapeHtml(item.relative_path ?? item.profile_name)} · ${escapeHtml(label)}</strong><span>${escapeHtml(item.profile_name)} · ${escapeHtml(formatTrashTime(item.created_at))}${escapeHtml(runText)}</span><em>${escapeHtml(detailText)}</em></div></article>`
  }).join('')
}

async function resolveSyncConflict(profileId: number, relativePath: string, resolution: SyncConflictResolutionValue) {
  if (!invoke) {
    showNotice(t('notice.actionUnavailable'))
    return
  }
  try {
    const dataDir = await repositoryRoot()
    await invoke('sync_conflict_resolve', {
      dataDir,
      profileId,
      relativePath,
      resolution,
    })
    const nextPlan = syncPreview && syncPreview.profileId === profileId
      ? await invoke<SyncPlan>('sync_plan', { dataDir, profileId, forceMassDelete: false })
      : null
    syncConflictCenter = await invoke<SyncConflictCenter>('sync_conflict_center', { dataDir }) ?? { pending: [], history: [] }
    if (nextPlan) {
      syncPreview = { profileId, plan: nextPlan }
      renderSyncPreview()
    }
    renderSyncConflictCenter()
    setText('[data-sync-center-summary]', t('syncCenter.summary', {
      profiles: syncProfiles.length,
      conflicts: syncConflictCenter.pending.length,
    }))
    showNotice(t('syncCenter.resolutionSaved'))
  } catch (error) {
    showNotice(t('notice.syncActionFailed', { error: friendlyError(error) }))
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
    await invoke('imported_relink', { dataDir: await repositoryRoot(), id, chatId: chat, messageId: message, fileId })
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
  const dialogList = document.querySelector<HTMLElement>('[data-trash-list]')
  const pageList = document.querySelector<HTMLElement>('[data-trash-page-list]')
  if (!dialogList && !pageList) return
  if (!invoke) {
    trashEntries = null
    const message = t('notice.actionUnavailable')
    if (dialogList) dialogList.innerHTML = `<p class="space-empty">${escapeHtml(message)}</p>`
    renderTrashPage(null, message)
    return
  }
  try {
    const entries = await invoke<TrashEntry[]>('trash_list', { dataDir: await repositoryRoot() })
    trashEntries = entries
    renderTrash(entries)
    renderTrashPage(entries)
  } catch (error) {
    trashEntries = null
    const message = t('notice.trashLoadFailed', { error: friendlyError(error) })
    if (dialogList) dialogList.innerHTML = `<p class="space-empty">${escapeHtml(message)}</p>`
    renderTrashPage(null, message)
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
  list.innerHTML = trashRowsMarkup(entries, 'data-trash')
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
    // Task Center polls its own SQLite page; unchanged data is skipped by the
    // render signature, so this never rebuilds rows or steals focus needlessly.
    if (activeMainPage === 'tasks') void loadTaskCenter(true)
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
}

void boot()
