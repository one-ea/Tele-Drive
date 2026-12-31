import { test, expect, type Page } from '@playwright/test'

type MockLocalItem = {
  name: string
  path: string
  kind: 'folder' | 'file'
  size?: number
  staging_state?: string
}

type MockLocalTask = {
  id: number
  path: string
  size: number
  state: string
  completed_chunks: number
  last_error?: string | null
  chunk_size?: number
  source?: string
  processed_bytes?: number
  total_chunks?: number
  sha256?: string
}

type MockRemoteJob = {
  id: string
  kind?: string
  title?: string
  path?: string | null
  state?: string
  phase?: string
  bytes_done?: number
  bytes_total?: number
  speed_bps?: number
  eta_seconds?: number | null
  error_code?: string | null
  error?: string | null
  created_at?: number
  updated_at?: number
  attempts?: number
  open_on_complete?: boolean
}

type MockTrashEntry = {
  id: number
  original_path: string
  name?: string
  kind?: 'file' | 'directory'
  size?: number
  sha256?: string | null
  deleted_at?: number
}

type MockSyncEntry = {
  action: 'upload' | 'download' | 'delete_remote' | 'delete_local' | 'conflict' | 'skip'
  relative_path: string
  reason?: string
  size?: number
  local_path?: string
  remote_path?: string
  local_sha256?: string
  remote_sha256?: string
  remote_content_sha256?: string
  status?: string
  error?: string | null
}

type MockSyncProfile = {
  id: number
  name: string
  local_root?: string
  destination_root?: string
  mode?: 'backup' | 'mirror' | 'two_way'
  allow_delete?: boolean
  allow_mass_delete?: boolean
  enabled?: boolean
  last_status?: string | null
  last_run_at?: number | null
}

type MockSyncPlanSpec = { status?: string; entries?: MockSyncEntry[] }

type MockSyncHistory = {
  kind: string
  relative_path?: string | null
  profile_name?: string
  details?: string | Record<string, unknown>
  created_at?: number
  run_id?: number
}

type MockFileResultItem = {
  source: 'local' | 'remote' | 'imported'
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

type MockTimelineRemote = {
  path: string
  version: number
  chat_id?: number
  message_id: number
  sha256?: string
  content_sha256?: string
  multipart?: boolean
  encrypted?: boolean
}

async function mockTauri(
  page: Page,
  options: {
    remote?: boolean
    winfspInstalled?: boolean
    vcRuntimeInstalled?: boolean
    localItems?: MockLocalItem[]
    localTasks?: MockLocalTask[]
    remoteJobs?: MockRemoteJob[]
    trashEntries?: MockTrashEntry[]
    runningTaskIds?: number[]
    syncProfiles?: MockSyncProfile[]
    syncPlans?: Record<number, MockSyncPlanSpec>
    syncHistory?: MockSyncHistory[]
    searchItems?: MockFileResultItem[]
    recentItems?: MockFileResultItem[]
    timelineRemote?: MockTimelineRemote[]
    timelineTrash?: MockTrashEntry[]
    timelineStaged?: { id: number; path: string; size: number; state: string; updated_at: number } | null
    dialogQueue?: string[]
    verifyReport?: Record<string, unknown>
    auditRuns?: Array<Record<string, unknown>>
    licensesText?: string
    migrationJobs?: Array<Record<string, unknown>>
    importedItems?: Array<Record<string, unknown>>
  } = {},
) {
  await page.addInitScript((runtime) => {
    const remote = runtime.remote
    const localItems: MockLocalItem[] = runtime.localItems ?? []
    const localTasks: MockLocalTask[] = runtime.localTasks ?? []
    const remoteJobs = (runtime.remoteJobs ?? []).map((job) => ({
      kind: 'upload',
      title: job.id,
      path: null,
      state: 'queued',
      phase: 'queued',
      bytes_done: 0,
      bytes_total: 0,
      speed_bps: 0,
      eta_seconds: null,
      error_code: null,
      error: null,
      created_at: 1,
      updated_at: 1,
      attempts: 0,
      open_on_complete: false,
      ...job,
    }))
    const trashEntries = (runtime.trashEntries ?? []).map((entry, index) => ({
      name: entry.original_path.split('/').filter(Boolean).pop() ?? entry.original_path,
      kind: 'file',
      size: 0,
      sha256: null,
      deleted_at: 1700000000 + index,
      ...entry,
    }))
    const runningTaskIds = new Set<number>(runtime.runningTaskIds ?? [])
    const syncProfiles = (runtime.syncProfiles ?? []).map((profile) => ({
      local_root: 'C:\\mockdata\\source',
      destination_root: '/Backup',
      mode: 'backup',
      allow_delete: false,
      allow_mass_delete: false,
      interval_seconds: null,
      schedule_time: null,
      schedule_cron: null,
      include_patterns: [],
      exclude_patterns: [],
      enabled: true,
      created_at: 1700000000,
      updated_at: 1700000000,
      last_run_at: null,
      last_status: null,
      ...profile,
    }))
    const syncPlanSpecs: Record<number, MockSyncPlanSpec> = runtime.syncPlans ?? {}
    const syncHistory: MockSyncHistory[] = runtime.syncHistory ?? []
    const syncResolutions: Record<string, 'keep_local' | 'keep_remote'> = {}
    const defaultSyncReason = (action: MockSyncEntry['action']) => ({
      upload: 'new_local',
      download: 'new_remote',
      delete_remote: 'remote_extra',
      delete_local: 'local_deleted',
      conflict: 'both_changed',
      skip: 'delete_disabled',
    })[action] ?? 'new_local'
    const syncEntries = (profileId: number) => (syncPlanSpecs[profileId]?.entries ?? []).map((entry, index) => ({
      id: index + 1,
      run_id: 1,
      action: entry.action,
      relative_path: entry.relative_path,
      local_path: entry.local_path ?? `C:\\mockdata\\source\\${entry.relative_path}`,
      remote_path: entry.remote_path ?? `/Backup/${entry.relative_path}`,
      reason: entry.reason ?? defaultSyncReason(entry.action),
      size: entry.size ?? 2048,
      local_sha256: entry.local_sha256 ?? 'a'.repeat(64),
      remote_sha256: entry.remote_sha256 ?? 'b'.repeat(64),
      remote_content_sha256: entry.remote_content_sha256 ?? 'b'.repeat(64),
      remote_chat_id: -100,
      remote_message_id: 10,
      remote_multipart: false,
      status: entry.status ?? (entry.action === 'skip' ? 'skipped' : 'planned'),
      error: entry.error ?? null,
    }))
    const searchItems: MockFileResultItem[] = (runtime.searchItems ?? []).map((item) => ({ ...item }))
    const recentItems: MockFileResultItem[] = (runtime.recentItems ?? []).map((item) => ({
      size: 1024,
      last_at: 1700000000,
      last_action: 'open',
      ...item,
    }))
    let recentClock = 1700100000
    const timelineRemote: MockTimelineRemote[] = (runtime.timelineRemote ?? []).map((item) => ({
      chat_id: -100,
      sha256: 'a'.repeat(64),
      content_sha256: 'a'.repeat(64),
      multipart: false,
      encrypted: false,
      ...item,
    }))
    const timelineTrash: MockTrashEntry[] = (runtime.timelineTrash ?? []).map((entry) => ({ ...entry }))
    const dialogQueue: string[] = [...(runtime.dialogQueue ?? [])]
    const migrationJobsState: Array<Record<string, unknown>> = (runtime.migrationJobs ?? []).map((entry) => ({ ...entry }))
    const importedMockItems = (runtime.importedItems ?? []).map((item) => ({ ...item }))
    const buildSyncPlan = (profileId: number, forceMassDelete: boolean) => {      const spec = syncPlanSpecs[profileId] ?? { entries: [] }
      const entries = syncEntries(profileId)
      const counts = { upload: 0, download: 0, delete_remote: 0, delete_local: 0, conflict: 0, skip: 0 }
      for (const entry of entries) counts[entry.action] += 1
      const profile = syncProfiles.find((item) => item.id === profileId)
      const deleteCount = counts.delete_remote + counts.delete_local
      const status = forceMassDelete
        ? 'planned'
        : (spec.status ?? (deleteCount > 0 && !profile?.allow_mass_delete ? 'needs_confirmation' : 'planned'))
      return {
        run: {
          id: 1,
          profile_id: profileId,
          mode: profile?.mode ?? 'backup',
          status,
          planned_at: 1700001000,
          started_at: null,
          finished_at: null,
          local_files: entries.length,
          remote_files: entries.length,
          uploads: counts.upload,
          downloads: counts.download,
          deletes_remote: counts.delete_remote,
          deletes_local: counts.delete_local,
          conflicts: counts.conflict,
          error: null,
        },
        entries,
      }
    }
    const normalizeTaskItem = (task: MockLocalTask) => {
      const size = Number(task.size ?? 0)
      const chunkSize = Number(task.chunk_size ?? 1048576)
      const completed = Number(task.completed_chunks ?? 0)
      return {
        id: task.id,
        path: task.path,
        size,
        sha256: task.sha256 ?? '0'.repeat(64),
        chunk_size: chunkSize,
        state: task.state,
        completed_chunks: completed,
        last_error: task.last_error ?? null,
        source: task.source ?? `C:\\mockdata\\source-${task.id}.bin`,
        processed_bytes: task.processed_bytes ?? (task.state === 'completed' ? size : Math.min(size, completed * chunkSize)),
        total_chunks: task.total_chunks ?? Math.max(1, Math.ceil(size / Math.max(1, chunkSize))),
      }
    }
    const taskStatusMatches = (task: MockLocalTask, status: string) => {
      if (status === 'all') return true
      if (status === 'active') return task.state === 'queued' || task.state === 'uploading'
      return task.state === status
    }
    const localTaskById = (taskId: number) => localTasks.find((task) => task.id === taskId)
    const localDirectoryPage = (args: { path?: string; offset?: number; limit?: number } | undefined) => {
      const directory = (args?.path ?? '/').replace(/\/+$/, '') || '/'
      const prefix = directory === '/' ? '/' : `${directory}/`
      const children = new Map<string, MockLocalItem>()
      for (const item of localItems) {
        if (!item.path.startsWith(prefix)) continue
        const rest = item.path.slice(prefix.length)
        if (!rest) continue
        const parts = rest.split('/')
        if (parts.length > 1) {
          const childPath = `${prefix}${parts[0]}`
          if (!children.has(childPath)) children.set(childPath, { name: parts[0], path: childPath, kind: 'folder' })
        } else {
          children.set(item.path, item)
        }
      }
      const sorted = [...children.values()].sort((left, right) => {
        if (left.kind === 'folder' && right.kind !== 'folder') return -1
        if (right.kind === 'folder' && left.kind !== 'folder') return 1
        return left.name.localeCompare(right.name)
      })
      const offset = Number(args?.offset ?? 0)
      const limit = Number(args?.limit ?? 100)
      return { path: directory, offset, limit, total: sorted.length, items: sorted.slice(offset, offset + limit) }
    }
    const localSearchFiles = (args: { query?: string; limit?: number } | undefined) => {
      const rawQuery = String(args?.query ?? '').trim()
      const query = rawQuery.toLowerCase()
      const limit = Number(args?.limit ?? 50)
      const matches = localItems
        .filter((item) => item.kind !== 'folder' && (item.path.split('/').pop() ?? '').toLowerCase().includes(query))
        .sort((left, right) => left.path.toLowerCase().localeCompare(right.path.toLowerCase()))
      return { query: rawQuery, limit, total: matches.length, items: matches.slice(0, limit) }
    }
    const state = {
      vault: {
        configured: false,
        enabled: false,
        vault_configured: false,
        vault_present: false,
        chunk_size: 1048576,
        unlocked: false,
      },
      calls: [],
      convertCalls: [],
      callbacks: new Map(),
      nextCallback: 1,
      winfspInstalled: runtime.winfspInstalled,
      vcRuntimeInstalled: runtime.vcRuntimeInstalled,
      dependencyFailure: false,
    }
    window.__testState = state
    window.isTauri = true
    window.__TAURI_EVENT_PLUGIN_INTERNALS__ = { unregisterListener: () => {} }
    window.__TAURI_INTERNALS__ = {
      transformCallback(callback, once) {
        const id = state.nextCallback++
        state.callbacks.set(id, callback)
        if (once) state.callbacks.delete(id)
        return id
      },
      unregisterCallback(id) {
        state.callbacks.delete(id)
      },
      convertFileSrc(filePath, protocol = 'asset') {
        state.convertCalls.push({ filePath, protocol })
        return `http://${protocol}.invalid/${encodeURIComponent(filePath)}`
      },
      async invoke(cmd, args) {
        state.calls.push({ cmd, args })
        if (cmd.startsWith('plugin:path|')) return 'C:\\mockdata'
        if (cmd.startsWith('plugin:event|')) return 1
        if (cmd.startsWith('plugin:dialog|')) return dialogQueue.length > 0 ? dialogQueue.shift() : null
        switch (cmd) {
          case 'load_ui_settings':
            return {
              locale: 'zh-CN',
              theme: 'light',
              close_to_tray: true,
              mountpoint: 'T:',
              tdlib_path: '',
              auto_start: false,
              auto_mount: false,
              file_view: 'list',
            }
          case 'save_ui_settings':
            return null
          case 'local_catalogue':
            return {
              directories: localItems.filter((item) => item.kind === 'folder').map((item) => ({ id: 1, path: item.path })),
              files: localItems.filter((item) => item.kind !== 'folder' && !item.staging_state).map((item, index) => ({ id: index + 1, path: item.path, size: item.size ?? 0, sha256: '0'.repeat(64) })),
              tasks: localTasks,
              staging: localItems.filter((item) => item.staging_state).map((item, index) => ({
                id: index + 1,
                path: item.path,
                size: item.size ?? 0,
                sha256: null,
                state: item.staging_state,
                last_error: null,
                uploaded_sha256: null,
                updated_at: 0,
              })),
            }
          case 'local_overview': {
            const taskLimit = Number(args?.taskLimit ?? 6)
            return {
              directories: localItems.filter((item) => item.kind === 'folder').length,
              files: localItems.filter((item) => item.kind !== 'folder' && !item.staging_state).length,
              staging: localItems.filter((item) => item.staging_state).length,
              tasks: localTasks.length,
              completed_tasks: localTasks.filter((task) => task.state === 'completed').length,
              task_items: localTasks.slice(0, taskLimit),
            }
          }
          case 'local_directory_page':
            return localDirectoryPage(args)
          case 'local_search_files':
            return localSearchFiles(args)
          case 'remote_catalogue':
            if (!remote) return { spaces: [], bindings: [], versions: [] }
            return {
              spaces: [{ space_id: 'space-1', account_id: 1, chat_id: -100, directory_count: 1 }],
              bindings: [{
                space_id: 'space-1',
                directory_id: 'dir-1',
                name: 'Docs',
                logical_path: '/Docs',
                chat_id: -100,
                topic_id: 2,
                account_id: 1,
              }],
              versions: [{
                path: '/Docs/video.mp4',
                version: 1,
                chat_id: -100,
                message_id: 100,
                sha256: 'a'.repeat(64),
                content_sha256: 'b'.repeat(64),
                multipart: true,
              }],
            }
          case 'desktop_status':
            return {
              data_dir: 'C:\\mockdata\\repository',
              cache_policy: {
                download_budget_bytes: null,
                tdlib_budget_bytes: null,
                upload_staging_max_age_seconds: null,
                upload_staging_budget_bytes: null,
                trash_max_age_seconds: null,
                trash_max_bytes: null,
                upload_mode: 'staged',
              },
              cache: { status: 'ok', bytes: 0 },
              account: { authorization: 'ready', restriction: 'normal', access: 'ok' },
              network: { configured: false, valid: true, mode: 'direct' },
              session: { credentials_loaded: true, user_id: 1 },
              space: { exists: false },
              mount: { mounted: false },
            }
          case 'remote_jobs':
            return { jobs: remoteJobs.map((job) => ({ ...job })), active: null }
          case 'task_page': {
            const status = String(args?.status ?? 'all')
            const offset = Math.max(0, Number(args?.offset ?? 0))
            const limit = Math.max(1, Number(args?.limit ?? 25))
            const counts = {
              all: localTasks.length,
              active: localTasks.filter((task) => taskStatusMatches(task, 'active')).length,
              paused: localTasks.filter((task) => task.state === 'paused').length,
              failed: localTasks.filter((task) => task.state === 'failed').length,
              completed: localTasks.filter((task) => task.state === 'completed').length,
              cancelled: localTasks.filter((task) => task.state === 'cancelled').length,
            }
            const filtered = localTasks
              .filter((task) => taskStatusMatches(task, status))
              .sort((left, right) => right.id - left.id)
            return {
              items: filtered.slice(offset, offset + limit).map(normalizeTaskItem),
              offset,
              limit,
              total: filtered.length,
              counts,
              running: [...runningTaskIds],
            }
          }
          case 'task_start': {
            const task = localTaskById(Number(args?.taskId))
            if (!task) throw new Error('task not found')
            if (task.state === 'completed') throw new Error('task already completed')
            task.state = 'uploading'
            runningTaskIds.add(task.id)
            return { ...task }
          }
          case 'task_pause': {
            const task = localTaskById(Number(args?.taskId))
            if (!task) throw new Error('task not found')
            if (task.state === 'completed') throw new Error('task already completed')
            runningTaskIds.delete(task.id)
            task.state = 'paused'
            return { ...task }
          }
          case 'task_cancel': {
            const task = localTaskById(Number(args?.taskId))
            if (!task) throw new Error('task not found')
            if (task.state === 'completed') throw new Error('completed task cannot be cancelled')
            runningTaskIds.delete(task.id)
            task.state = 'cancelled'
            return { ...task }
          }
          case 'task_retry': {
            const task = localTaskById(Number(args?.taskId))
            if (!task) throw new Error('task not found')
            task.last_error = null
            task.state = 'uploading'
            runningTaskIds.add(task.id)
            return { ...task }
          }
          case 'remote_cancel': {
            const job = remoteJobs.find((item) => item.id === args?.jobId)
            if (!job) throw new Error('remote job not found')
            if (job.state === 'completed') throw new Error('completed job cannot be cancelled')
            job.state = 'cancelled'
            return { job: { ...job } }
          }
          case 'remote_retry': {
            const job = remoteJobs.find((item) => item.id === args?.jobId)
            if (!job) throw new Error('remote job not found')
            job.state = 'queued'
            job.error = null
            job.error_code = null
            return { job: { ...job } }
          }
          case 'trash_list':
            return trashEntries.map((entry) => ({ ...entry }))
          case 'trash_restore': {
            const index = trashEntries.findIndex((entry) => entry.id === Number(args?.id))
            const timelineIndex = timelineTrash.findIndex((entry) => entry.id === Number(args?.id))
            if (timelineIndex >= 0) timelineTrash.splice(timelineIndex, 1)
            if (index < 0) throw new Error('trash entry not found')
            const [entry] = trashEntries.splice(index, 1)
            return { path: args?.destination ?? entry.original_path }
          }
          case 'trash_empty': {
            if (args?.id === null || args?.id === undefined) {
              const removed = trashEntries.length
              trashEntries.splice(0, trashEntries.length)
              return { removed }
            }
            const index = trashEntries.findIndex((entry) => entry.id === Number(args?.id))
            if (index >= 0) trashEntries.splice(index, 1)
            return { removed: index >= 0 ? 1 : 0 }
          }
          case 'sync_profiles':
            return syncProfiles.map((profile) => ({ ...profile }))
          case 'file_version_timeline':
            return {
              path: String(args?.path ?? ''),
              remote: timelineRemote.filter((item) => item.path.toLowerCase() === String(args?.path ?? '').toLowerCase()).map((item) => ({ ...item })),
              trash: timelineTrash.filter((entry) => entry.original_path.toLowerCase() === String(args?.path ?? '').toLowerCase()).map((entry) => ({ ...entry })),
              staged: runtime.timelineStaged ?? null,
            }
          case 'backup_audit_history':
            return (runtime.auditRuns ?? []).map((run) => ({ ...run }))
          case 'content_backup_verify':
            return runtime.verifyReport ?? { valid: true, files: 5, bytes: 1024, mismatches: [], missing: [], remote_only_references: 0 }
          case 'content_backup_restore':
            return { restored: 5, skipped_existing: 2, bytes: 2048, files: [] }
          case 'content_backup_coverage':
            return { local_files: 20, local_bytes: 40960, remote_references: 25, remote_covered: 20, remote_only: 5, coverage_basis_points: 8000 }
          case 'recovery_inspect':
            return { files: [{}, {}, {}], directories: [{}, {}] }
          case 'remote_restore_start':
            return { job: { id: 'restore-job-1', kind: 'restore', state: 'queued' } }
          case 'third_party_notices':
            return typeof runtime.licensesText === 'string'
              ? runtime.licensesText
              : 'Default Notices\n\nMIT block for alpha\n\nOpenSSL Apache block'
          case 'imported_list':
            return importedMockItems.map((item) => ({ ...item }))
          case 'imported_relink':
            return { status: 'relinked' }
          case 'migration_plan': {
            const job = {
              id: 7,
              source_account_id: String(args?.sourceAccount ?? ''),
              target_account_id: String(args?.targetAccount ?? ''),
              path: args?.serverCopyAvailable ? 'server_side_copy' : 'download_reupload',
              status: 'planned',
              bundle_path: args?.bundle ?? null,
            }
            migrationJobsState.splice(0, migrationJobsState.length, {
              job,
              summary: { job_id: 7, total_items: 2, pending_items: 2, failed_items: 0, verified_items: 0, uploaded_items: 0, skipped_items: 0 },
              items: [],
            })
            return { status: 'planned', path: job.path, job }
          }
          case 'migration_jobs':
            return migrationJobsState.map((entry) => ({ job: entry.job, summary: entry.summary }))
          case 'migration_status': {
            const entry = migrationJobsState.find((item) => (item.job as { id: number })?.id === Number(args?.jobId)) as { job?: unknown; summary?: unknown; items?: unknown[] } | undefined
            return {
              job: entry?.job ?? null,
              summary: entry?.summary ?? {},
              items: entry?.items && entry.items.length > 0 ? entry.items : [
                { source_path: '/Docs/a.txt', target_path: '/Docs/a.txt', status: 'verified', size: 10, target_message_id: 88, target_version: 1 },
              ],
            }
          }
          case 'migration_run_start':
            return { job: { id: 'mig-queued-1', title: 'bundle-dir', kind: 'migration', state: 'queued' } }
          case 'space_takeover':
            return {
              space: {
                status: 'ready',
                path: 'same_group_takeover',
                already_verified: false,
                source_account_id: '111',
                target_account_id: '222',
                directories: 2,
                remote_mutations_performed: false,
              },
            }
          case 'migration_bundle_export':
            return {
              backup: { directory: String(args?.destination ?? ''), files: 4, bytes: 8192 },
              manifest: `${String(args?.destination ?? '')}\\migration.json`,
              source_account_id: String(args?.sourceAccount ?? ''),
              target_account_id: String(args?.targetAccount ?? ''),
              encrypted: Boolean(args?.encrypted),
            }
          case 'global_search': {
            const rawQuery = String(args?.query ?? '').trim()
            const query = rawQuery.toLowerCase()
            const scope = String(args?.scope ?? 'all')
            const offset = Math.max(0, Number(args?.offset ?? 0))
            const limit = Math.max(1, Number(args?.limit ?? 50))
            const matched = query ? searchItems.filter((item) => item.name.toLowerCase().includes(query)) : []
            const localTotal = matched.filter((item) => item.source === 'local').length
            const remoteTotal = matched.filter((item) => item.source === 'remote').length
            const importedTotal = matched.filter((item) => item.source === 'imported').length
            const scoped = scope === 'all' ? matched : matched.filter((item) => item.source === scope)
            return {
              query: rawQuery,
              scope,
              offset,
              limit,
              total: scoped.length,
              local_total: localTotal,
              remote_total: remoteTotal,
              imported_total: importedTotal,
              items: scoped.slice(offset, offset + limit).map((item) => ({ ...item })),
            }
          }
          case 'recent_files': {
            const offset = Math.max(0, Number(args?.offset ?? 0))
            const limit = Math.max(1, Number(args?.limit ?? 30))
            const sorted = [...recentItems].sort((a, b) => Number(b.last_at ?? 0) - Number(a.last_at ?? 0))
            return {
              offset,
              limit,
              total: sorted.length,
              items: sorted.slice(offset, offset + limit).map((item) => ({ ...item })),
            }
          }
          case 'record_recent_file': {
            const path = String(args?.path ?? '')
            const source = args?.source === 'remote' ? 'remote' : 'local'
            const action = String(args?.action ?? 'open')
            const existing = recentItems.findIndex((item) => item.path.toLowerCase() === path.toLowerCase())
            const base = searchItems.find((item) => item.path.toLowerCase() === path.toLowerCase())
            const entry: MockFileResultItem = {
              source,
              name: path.split('/').pop() ?? path,
              path,
              size: base?.size ?? 1024,
              version: base?.version ?? null,
              last_at: recentClock++,
              last_action: action,
            }
            if (existing >= 0) recentItems.splice(existing, 1)
            recentItems.unshift(entry)
            return { status: 'recorded' }
          }
          case 'clear_recent_files': {
            const removed = recentItems.length
            recentItems.splice(0, recentItems.length)
            return { removed }
          }
          case 'sync_plan': {
            const profileId = Number(args?.profileId)
            return buildSyncPlan(profileId, Boolean(args?.forceMassDelete))
          }
          case 'sync_run_start':
            return { job: { id: 'sync-job-1', kind: 'sync', title: 'sync', state: 'queued' } }
          case 'sync_conflict_center': {
            const pending = []
            for (const profile of syncProfiles) {
              for (const entry of syncEntries(profile.id)) {
                if (entry.action !== 'conflict' || entry.status === 'skipped') continue
                const key = `${profile.id}:${entry.relative_path.toLowerCase()}`
                pending.push({
                  profile_id: profile.id,
                  profile_name: profile.name,
                  profile_mode: profile.mode,
                  run_id: 1,
                  planned_at: 1700001000,
                  entry,
                  resolution: syncResolutions[key] ?? null,
                  local_modified_at: 1700000000,
                  remote_version: 2,
                })
              }
            }
            return {
              pending,
              history: syncHistory.map((item, index) => ({
                id: index + 1,
                profile_id: syncProfiles[0]?.id ?? 1,
                profile_name: item.profile_name ?? syncProfiles[0]?.name ?? 'Sync',
                kind: item.kind,
                relative_path: item.relative_path ?? null,
                run_id: item.run_id ?? 1,
                details: typeof item.details === 'string' ? item.details : JSON.stringify(item.details ?? {}),
                created_at: item.created_at ?? 1700000500,
              })),
            }
          }
          case 'sync_conflict_resolve': {
            const key = `${Number(args?.profileId)}:${String(args?.relativePath ?? '').toLowerCase()}`
            const resolution = args?.resolution
            if (resolution === 'keep_local' || resolution === 'keep_remote') syncResolutions[key] = resolution
            else delete syncResolutions[key]
            return { status: 'updated', resolution }
          }
          case 'sync_runs':
            return []
          case 'vault_status':
            return { ...state.vault }
          case 'vault_create_enable': {
            if (!args || !args.passphrase) throw new Error('vault passphrase required')
            state.vault = {
              configured: true,
              enabled: true,
              vault_configured: true,
              vault_present: true,
              chunk_size: 1048576,
              unlocked: true,
            }
            return { ...state.vault }
          }
          case 'vault_unlock': {
            if (!args || !args.passphrase) throw new Error('vault passphrase required')
            state.vault.unlocked = true
            return { ...state.vault }
          }
          case 'vault_lock':
            state.vault.unlocked = false
            return { ...state.vault }
          case 'dependency_status':
            if (state.dependencyFailure) throw new Error('unavailable')
            return {
              vc_runtime: { installed: state.vcRuntimeInstalled },
              webview2: { installed: true },
              winfsp: { installed: state.winfspInstalled },
            }
          case 'open_dependency_download':
            return null
          case 'vc_runtime_status':
            return {
              installed: state.vcRuntimeInstalled,
              missing: state.vcRuntimeInstalled ? [] : ['msvcp140.dll', 'vcruntime140.dll', 'vcruntime140_1.dll'],
            }
          case 'winfsp_status':
            return {
              installed: state.winfspInstalled,
              download_url: 'https://winfsp.dev/',
            }
          case 'open_winfsp_repository':
          case 'open_winfsp_site':
            return null
          case 'mount_start':
            return { status: 'mounted', mountpoint: args?.mountpoint ?? 'T:' }
          case 'mount_stop':
            return { status: 'unmounted' }
          default:
            return null
        }
      },
    }
  }, {
    remote: Boolean(options.remote),
    winfspInstalled: options.winfspInstalled ?? true,
    vcRuntimeInstalled: options.vcRuntimeInstalled ?? true,
    localItems: options.localItems ?? [],
    localTasks: options.localTasks ?? [],
    remoteJobs: options.remoteJobs ?? [],
    trashEntries: options.trashEntries ?? [],
    runningTaskIds: options.runningTaskIds ?? [],
    syncProfiles: options.syncProfiles ?? [],
    syncPlans: options.syncPlans ?? {},
    syncHistory: options.syncHistory ?? [],
    searchItems: options.searchItems ?? [],
    recentItems: options.recentItems ?? [],
    timelineRemote: options.timelineRemote ?? [],
    timelineTrash: options.timelineTrash ?? [],
    timelineStaged: options.timelineStaged ?? null,
    dialogQueue: options.dialogQueue ?? [],
    verifyReport: options.verifyReport,
    auditRuns: options.auditRuns ?? [],
    licensesText: options.licensesText,
    migrationJobs: options.migrationJobs ?? [],
    importedItems: options.importedItems ?? [],
  })
}

test('unconfigured vault exposes passphrase, confirms risk and creates/unlocks', async ({ page }) => {
  await mockTauri(page)
  await page.goto('/')
  await page.locator('a[href="#settings"]').click()
  const status = page.locator('[data-setting-encryption]')
  await expect(status).toContainText('尚未启用客户端加密')
  const input = page.locator('#vault-passphrase')
  await expect(input).toBeVisible()
  await expect(page.locator('[data-settings-action="vault-unlock"]')).toBeHidden()
  await expect(page.locator('[data-settings-action="vault-lock"]')).toBeHidden()
  const enable = page.locator('[data-settings-action="vault-enable"]')
  await expect(enable).toBeVisible()

  await input.fill('test passphrase')
  await enable.click()
  const risk = page.locator('#risk-dialog')
  await expect(risk).toBeVisible()
  await expect(risk).toHaveClass(/risk-yellow/)
  await expect(risk.locator('[data-risk-title]')).toContainText('创建并启用客户端加密')
  await risk.locator('[data-risk-confirm]').click()

  await expect(status).toContainText('客户端加密已启用 · 保险库已解锁')
  await expect(input).toBeHidden()
  await expect(enable).toBeHidden()
  await expect(page.locator('[data-settings-action="vault-unlock"]')).toBeHidden()
  await expect(page.locator('[data-settings-action="vault-lock"]')).toBeVisible()

  const calls = await page.evaluate(() => window.__testState.calls)
  const createCall = calls.find((call: { cmd: string }) => call.cmd === 'vault_create_enable')
  expect(createCall?.args?.passphrase).toBe('test passphrase')

  await page.locator('[data-settings-action="vault-lock"]').click()
  await expect(status).toContainText('客户端加密已启用 · 保险库已锁定')
  await expect(input).toBeVisible()
  await expect(page.locator('[data-settings-action="vault-unlock"]')).toBeVisible()
  await expect(page.locator('[data-settings-action="vault-lock"]')).toBeHidden()
})

test('missing WinFsp points to the official download page without auto-install', async ({ page }) => {
  await mockTauri(page, { winfspInstalled: false })
  await page.goto('/')
  await page.locator('a[href="#settings"]').click()
  await expect(page.locator('#settings-dialog')).toContainText('WinFsp - Windows File System Proxy, Copyright (C) Bill Zissimopoulos')
  await expect(page.locator('[data-setting-winfsp]')).toContainText('winfsp.dev')
  const downloadButton = page.locator('[data-settings-action="winfsp-download"]')
  await expect(downloadButton).toBeVisible()
  await downloadButton.click()
  await page.locator('[data-open-winfsp-link]').click()

  await page.locator('[data-settings-action="mount-start"]').click()
  const risk = page.locator('#risk-dialog')
  await expect(risk).toBeVisible()
  await expect(risk).not.toContainText('WinFsp')
  await risk.locator('[data-risk-confirm]').click()
  await expect(risk).toContainText('WinFsp')
  await expect(risk).toContainText('winfsp.dev')
  await expect(risk).toContainText('https://github.com/winfsp/winfsp')
  await risk.locator('[data-risk-confirm]').click()

  await expect.poll(async () => {
    const calls = await page.evaluate(() => window.__testState.calls)
    return calls.map((call: { cmd: string }) => call.cmd)
  }).toEqual(expect.arrayContaining(['open_winfsp_repository', 'open_winfsp_site', 'winfsp_status']))
  const calls = await page.evaluate(() => window.__testState.calls)
  const commands = calls.map((call: { cmd: string }) => call.cmd)
  expect(commands).not.toContain('winfsp_install')
  expect(commands).not.toContain('mount_start')
})

test('missing VC++ runtime shows reminder before Telegram sign-in', async ({ page }) => {
  await mockTauri(page, { vcRuntimeInstalled: false })
  await page.goto('/')
  await expect(page.locator('[data-dependency-banner]')).toContainText('Visual C++')
  await page.locator('a[href="#settings"]').click()
  await page.locator('[data-settings-action="login"]').click()
  const login = page.locator('#login-dialog')
  await expect(login).toBeVisible()
  const hint = login.locator('[data-login-vc-hint]')
  await expect(hint).toBeVisible()
  await expect(hint).toContainText('Visual C++')
  await expect(hint).toContainText('learn.microsoft.com')
})

test('settings navigation and search shortcut work', async ({ page }) => {
  await mockTauri(page)
  await page.goto('/')
  await page.locator('a[href="#settings"]').waitFor()
  await page.keyboard.press('Control+K')
  await expect(page.locator('#file-search')).toBeFocused()
  await page.locator('a[href="#settings"]').click()
  const dependencyNav = page.locator('[data-settings-jump="settings-dependencies"]')
  await dependencyNav.click()
  await expect(dependencyNav).toHaveClass(/is-active/)
  await expect(page.locator('#settings-dependencies')).toBeVisible()
  await expect(page.locator('#settings-dependencies')).toContainText('Visual C++')
})

test('video preview retries once after a transient media error before showing failure', async ({ page }) => {
  const pageErrors: string[] = []
  page.on('pageerror', (error) => pageErrors.push(error.message))
  await mockTauri(page, { remote: true })
  await page.goto('/')
  await page.locator('.space-switcher').click()
  await page.locator('[data-space-id="space-1"]').click()
  await page.locator('[data-open-folder="/Docs"]').click()
  await page.locator('[data-row-action="/Docs/video.mp4"]').click()
  expect(pageErrors).toEqual([])
  const actions = await page.locator('#actions-dialog').evaluate((element) => ({
    open: (element as HTMLDialogElement).open,
    text: element.textContent,
  }))
  expect(actions.open, JSON.stringify(actions)).toBe(true)
  await page.locator('[data-file-action="preview"]').click()

  const video = page.locator('#preview-dialog video')
  await expect(video).toBeVisible()
  await video.dispatchEvent('error')
  await expect.poll(async () => {
    const calls = await page.evaluate(() => window.__testState.convertCalls)
    return calls.map((call: { filePath: string }) => call.filePath)
  }).toEqual(expect.arrayContaining([
    expect.stringContaining('attempt=0'),
    expect.stringContaining('attempt=1'),
  ]))
  await expect(page.locator('#preview-dialog video')).toBeVisible()
  await page.locator('#preview-dialog video').dispatchEvent('error')
  await expect(page.locator('#preview-dialog [data-preview-body]')).toContainText('无法加载预览')
})

test('dependency notice and settings link to official pages and refresh after installation', async ({ page }) => {
  await mockTauri(page, { winfspInstalled: false, vcRuntimeInstalled: false })
  await page.goto('/')
  const banner = page.locator('[data-dependency-banner]')
  await expect(banner).toContainText('Telegram')
  await expect(banner).toContainText('可写盘符')
  await expect(banner).not.toContainText('WebView2')
  await banner.locator('[data-dependency-download="vc_runtime"]').click()
  await page.locator('a[href="#settings"]').click()
  await page.locator('[data-settings-jump="settings-dependencies"]').click()
  const panel = page.locator('#settings-dependencies')
  await expect(panel).toContainText('WebView2')
  await panel.locator('[data-dependency-download="winfsp"]').click()
  const downloads = await page.evaluate(() => window.__testState.calls.filter((c: { cmd: string }) => c.cmd === 'open_dependency_download').map((c: { args: { component: string } }) => c.args.component))
  expect(downloads).toEqual(['vc_runtime', 'winfsp'])
  await page.evaluate(() => {
    window.__testState.winfspInstalled = true
    window.__testState.vcRuntimeInstalled = true
  })
  await panel.locator('[data-settings-action="dependency-check"]').click()
  await expect(panel).toContainText('均已检测到')
  await expect(panel).not.toContainText('未安装')
  await page.keyboard.press('Escape')
  await expect(banner).toBeHidden()
})

test('dismissing the optional dependency notice keeps the settings check available', async ({ page }) => {
  await mockTauri(page, { winfspInstalled: false })
  await page.goto('/')
  await page.locator('[data-dependency-dismiss]').click()
  await expect(page.locator('[data-dependency-banner]')).toBeHidden()
  await page.locator('a[href="#settings"]').click()
  await page.locator('[data-settings-action="dependency-check"]').click()
  await expect(page.locator('[data-dependency-check-result]')).toContainText('WinFsp')
  await page.keyboard.press('Escape')
  await expect(page.locator('[data-dependency-banner]')).toBeHidden()
})

test('failed dependency checks show unknown status and allow a retry', async ({ page }) => {
  await mockTauri(page)
  await page.goto('/')
  await page.locator('a[href="#settings"]').click()
  await page.locator('[data-settings-jump="settings-dependencies"]').click()
  const result = page.locator('[data-dependency-check-result]')
  const check = page.locator('[data-settings-action="dependency-check"]')
  await expect(result).toContainText('均已检测到')
  await page.evaluate(() => { window.__testState.dependencyFailure = true })
  await check.click()
  await expect(result).toContainText('检查依赖失败')
  await expect(page.locator('[data-settings-dependencies]')).toContainText('未能检测')
  await page.evaluate(() => { window.__testState.dependencyFailure = false })
  await check.click()
  await expect(result).toContainText('均已检测到')
  await page.keyboard.press('Escape')
  await expect(page.locator('[data-dependency-banner]')).toBeHidden()
})

test('compact windows can open, close and reopen the transfer queue', async ({ page }) => {
  await mockTauri(page)
  await page.goto('/')
  const transfers = page.locator('a[href="#transfers"]')
  const drawer = page.locator('.transfer-drawer')
  for (const [width, height] of [[1024, 620], [820, 480]]) {
    await page.setViewportSize({ width, height })
    await transfers.click()
    await expect(drawer).toBeInViewport()
    await page.locator('#close-transfers').click()
    await expect(drawer).toBeHidden()
    await expect(transfers).toBeFocused()
  }
})

test('local browsing uses SQLite pages and backend search without full catalogue IPC', async ({ page }) => {
  const items: MockLocalItem[] = [
    { name: 'Hot', path: '/Hot', kind: 'folder' },
    { name: 'Child', path: '/Hot/Child', kind: 'folder' },
    { name: 'nested.txt', path: '/Hot/Child/nested.txt', kind: 'file', size: 12 },
    { name: 'special-report.pdf', path: '/Hot/special-report.pdf', kind: 'file', size: 2048 },
  ]
  for (let index = 1; index <= 150; index += 1) {
    const suffix = String(index).padStart(3, '0')
    items.push({ name: `file-${suffix}.txt`, path: `/Hot/file-${suffix}.txt`, kind: 'file', size: index })
  }
  const tasks: MockLocalTask[] = [
    { id: 1, path: '/Hot/file-001.txt', size: 1, state: 'completed', completed_chunks: 1 },
    { id: 2, path: '/Queue/pending.bin', size: 4, state: 'queued', completed_chunks: 0 },
  ]
  await mockTauri(page, { localItems: items, localTasks: tasks })
  await page.goto('/')

  await expect(page.locator('tbody tr[data-path="/Hot"]')).toBeVisible()
  await expect(page.locator('#nav-task-count')).toHaveText('2')
  const bootCalls = await page.evaluate(() => window.__testState.calls)
  const bootCommands = bootCalls.map((call: { cmd: string }) => call.cmd)
  expect(bootCommands).toContain('local_overview')
  expect(bootCommands).toContain('local_directory_page')
  expect(bootCommands).not.toContain('local_catalogue')
  const rootPageCall = bootCalls.find((call: { cmd: string }) => call.cmd === 'local_directory_page')
  expect(rootPageCall?.args).toMatchObject({ path: '/', offset: 0, limit: 100 })
  await expect(page.locator('[data-page-status]')).toContainText('第 1–1 项，共 1 项')

  await page.locator('[data-open-folder="/Hot"]').click()
  await expect(page.locator('tbody tr')).toHaveCount(100)
  await expect(page.locator('[data-page-status]')).toContainText('第 1–100 项，共 152 项')
  await expect(page.locator('[data-page-prev]')).toBeDisabled()
  await page.locator('[data-page-next]').click()
  await expect(page.locator('tbody tr')).toHaveCount(52)
  await expect(page.locator('[data-page-status]')).toContainText('第 101–152 项，共 152 项')
  await expect(page.locator('[data-page-next]')).toBeDisabled()
  await page.locator('[data-page-prev]').click()
  await expect(page.locator('tbody tr')).toHaveCount(100)

  await page.locator('[data-open-folder="/Hot/Child"]').click()
  await expect(page.locator('tbody tr[data-path="/Hot/Child/nested.txt"]')).toBeVisible()

  // Local search is global across the local catalogue and runs in SQLite.
  await page.locator('#file-search').fill('REPORT')
  await expect.poll(async () => {
    const calls = await page.evaluate(() => window.__testState.calls)
    const searchCall = calls.find((call: { cmd: string }) => call.cmd === 'local_search_files')
    return searchCall?.args
  }).toMatchObject({ query: 'REPORT', limit: 50 })
  await expect(page.locator('tbody tr[data-path="/Hot/special-report.pdf"]')).toBeVisible()
  await expect(page.locator('[data-page-summary]')).toContainText('找到 1 个匹配文件')
  await expect(page.locator('[data-page-next]')).toBeHidden()

  await page.locator('#file-search').fill('')
  await expect(page.locator('tbody tr[data-path="/Hot/Child/nested.txt"]')).toBeVisible()
  await expect(page.locator('[data-page-status]')).toContainText('第 1–1 项，共 1 项')

  const allCalls = await page.evaluate(() => window.__testState.calls.map((call: { cmd: string }) => call.cmd))
  expect(allCalls).not.toContain('local_catalogue')
})

test('file grid view toggles cards, keeps selection and persists the chosen layout', async ({ page }) => {
  const items: MockLocalItem[] = [
    { name: 'Docs', path: '/Docs', kind: 'folder' },
    { name: 'report.pdf', path: '/report.pdf', kind: 'file', size: 2048 },
    { name: 'notes.txt', path: '/notes.txt', kind: 'file', size: 12 },
  ]
  await mockTauri(page, { localItems: items })
  await page.goto('/')
  await expect(page.locator('tbody tr[data-path="/Docs"]')).toBeVisible()
  const wrapper = page.locator('.table-wrapper')
  const listButton = page.locator('[data-file-view="list"]')
  const gridButton = page.locator('[data-file-view="grid"]')
  await expect(wrapper).not.toHaveClass(/is-grid/)
  await expect(listButton).toHaveClass(/active/)
  await expect(listButton).toHaveAttribute('aria-pressed', 'true')
  await expect(gridButton).toHaveAttribute('aria-pressed', 'false')

  await gridButton.click()
  await expect(wrapper).toHaveClass(/is-grid/)
  await expect(gridButton).toHaveClass(/active/)
  await expect(gridButton).toHaveAttribute('aria-pressed', 'true')
  await expect(listButton).not.toHaveClass(/active/)
  await expect(page.locator('.table-wrapper.is-grid tbody')).toHaveCSS('display', 'grid')
  await expect(page.locator('thead')).toBeHidden()
  await expect(page.locator('tbody tr[data-path="/Docs"]')).toBeVisible()

  // Selection and action controls keep working inside grid cards.
  await page.locator('tbody tr[data-path="/Docs"] .file-name input[type="checkbox"]').check()
  await expect(page.locator('#selection-count')).toContainText('1')
  await expect(page.locator('tbody tr[data-path="/Docs"]')).toHaveClass(/is-selected/)
  await page.locator('tbody tr[data-path="/report.pdf"] [data-row-action="/report.pdf"]').click()
  await expect(page.locator('dialog[open]')).toBeVisible()
  await page.keyboard.press('Escape')

  await gridButton.click()
  await expect(wrapper).toHaveClass(/is-grid/)
  await listButton.click()
  await expect(wrapper).not.toHaveClass(/is-grid/)
  await expect(listButton).toHaveClass(/active/)
  await expect(gridButton).toHaveAttribute('aria-pressed', 'false')
  await expect.poll(async () => page.evaluate(() => window.__testState.calls
    .filter((call: { cmd: string }) => call.cmd === 'save_ui_settings')
    .map((call: { args: { settings?: { file_view?: string } } }) => call.args.settings?.file_view))).toEqual(['grid', 'list'])
})

test('task center navigates, filters, pages and controls local tasks without full catalogue IPC', async ({ page }) => {
  const tasks: MockLocalTask[] = [
    { id: 1, path: '/Docs/failed-one.bin', size: 4096, state: 'failed', completed_chunks: 2, chunk_size: 1024, last_error: 'checksum mismatch' },
    { id: 2, path: '/Docs/failed-two.bin', size: 2048, state: 'failed', completed_chunks: 1, chunk_size: 1024, last_error: 'source file missing' },
    { id: 3, path: '/Docs/cancelled-one.bin', size: 2048, state: 'cancelled', completed_chunks: 1, chunk_size: 1024 },
    { id: 4, path: '/Docs/cancelled-two.bin', size: 2048, state: 'cancelled', completed_chunks: 1, chunk_size: 1024 },
    { id: 5, path: '/Docs/paused-one.bin', size: 4096, state: 'paused', completed_chunks: 2, chunk_size: 1024 },
    { id: 6, path: '/Docs/paused-two.bin', size: 4096, state: 'paused', completed_chunks: 1, chunk_size: 1024 },
    { id: 7, path: '/Docs/active-upload.bin', size: 8192, state: 'uploading', completed_chunks: 3, chunk_size: 1024 },
    { id: 8, path: '/Docs/queued-one.bin', size: 1024, state: 'queued', completed_chunks: 0, chunk_size: 1024 },
  ]
  for (let id = 9; id <= 60; id += 1) {
    tasks.push({ id, path: `/Docs/done-${id}.bin`, size: 2048, state: 'completed', completed_chunks: 2, chunk_size: 1024 })
  }
  await mockTauri(page, { localTasks: tasks, runningTaskIds: [7] })
  await page.goto('/')
  await expect(page.locator('#nav-task-count')).toHaveText('60')

  const taskPageCalls = async () => page.evaluate(() => window.__testState.calls
    .filter((call: { cmd: string }) => call.cmd === 'task_page')
    .map((call: { args: { status?: string; offset?: number; limit?: number } }) => call.args))
  const commandCalls = async (cmd: string) => page.evaluate((name) => window.__testState.calls
    .filter((call: { cmd: string }) => call.cmd === name)
    .map((call: { args: Record<string, unknown> }) => call.args), cmd)

  const navTasks = page.locator('a[href="#task-center"]')
  await navTasks.click()
  await expect(page.locator('[data-main-panel="tasks"]')).toBeVisible()
  await expect(page.locator('[data-main-panel="files"]')).toBeHidden()
  await expect(navTasks).toHaveAttribute('aria-current', 'page')
  await expect(navTasks).toHaveClass(/active/)
  await expect(page.locator('a[href="#files"]')).not.toHaveAttribute('aria-current', 'page')
  await expect(page.locator('#nav-task-count')).toHaveText('60')

  await expect.poll(async () => (await taskPageCalls()).some((args) => args.status === 'all' && args.offset === 0 && args.limit === 25)).toBe(true)
  const rows = page.locator('[data-task-local-list] li.task-item')
  await expect(rows).toHaveCount(25)
  await expect(page.locator('[data-task-local-list] tbody')).toHaveCount(0)
  await expect(page.locator('[data-task-local-page-status]')).toHaveText('第 1–25 项，共 60 项')
  await expect(page.locator('[data-task-local-prev]')).toBeDisabled()
  await expect(page.locator('[data-task-local-next]')).toBeEnabled()
  await expect(page.locator('[data-task-filter-count="all"]')).toHaveText('60')
  await expect(page.locator('[data-task-filter-count="active"]')).toHaveText('2')
  await expect(page.locator('[data-task-filter-count="failed"]')).toHaveText('2')

  await page.locator('[data-task-local-next]').click()
  await expect.poll(async () => (await taskPageCalls()).some((args) => args.status === 'all' && args.offset === 25 && args.limit === 25)).toBe(true)
  await expect(page.locator('[data-task-local-page-status]')).toHaveText('第 26–50 项，共 60 项')
  await expect(rows).toHaveCount(25)
  await page.locator('[data-task-local-prev]').click()
  await expect.poll(async () => (await taskPageCalls()).filter((args) => args.status === 'all' && args.offset === 0).length).toBeGreaterThanOrEqual(2)
  await expect(page.locator('[data-task-local-page-status]')).toHaveText('第 1–25 项，共 60 项')

  await page.locator('[data-task-status="failed"]').click()
  await expect(page.locator('[data-task-status="failed"]')).toHaveAttribute('aria-pressed', 'true')
  await expect.poll(async () => (await taskPageCalls()).some((args) => args.status === 'failed' && args.offset === 0)).toBe(true)
  await expect(rows).toHaveCount(2)
  await expect(page.locator('[data-task-local-list] li[data-task-id="1"]')).toContainText('checksum mismatch')
  await expect(page.locator('[data-task-local-list] li[data-task-id="2"]')).toContainText('source file missing')
  await expect(page.locator('[data-task-local-list] li[data-task-id="2"] .task-status-pill')).toHaveText('失败')

  await page.locator('[data-task-local-list] li[data-task-id="1"] [data-local-task-retry]').click()
  await expect.poll(async () => (await commandCalls('task_retry')).some((args) => args.taskId === 1)).toBe(true)
  await expect(rows).toHaveCount(1)
  await expect(page.locator('[data-task-local-list] li[data-task-id="1"]')).toHaveCount(0)
  await expect(page.locator('[data-task-filter-count="failed"]')).toHaveText('1')

  await page.locator('[data-task-status="paused"]').click()
  await expect(rows).toHaveCount(2)
  await page.locator('[data-task-local-list] li[data-task-id="5"] [data-local-task-start]').click()
  await expect.poll(async () => (await commandCalls('task_start')).some((args) => args.taskId === 5)).toBe(true)
  await expect(rows).toHaveCount(1)
  await expect(page.locator('[data-task-local-list] li[data-task-id="5"]')).toHaveCount(0)

  await page.locator('[data-task-status="active"]').click()
  await expect(rows).toHaveCount(4)
  const runningRow = page.locator('[data-task-local-list] li[data-task-id="7"]')
  await expect(runningRow.locator('.task-status-pill')).toHaveText('处理中')
  await expect(runningRow.locator('.task-status-pill')).toHaveAttribute('data-state', 'uploading')
  await expect(runningRow.locator('[data-local-task-pause]')).toBeVisible()
  await runningRow.locator('[data-local-task-pause]').click()
  await expect.poll(async () => (await commandCalls('task_pause')).some((args) => args.taskId === 7)).toBe(true)
  await expect(rows).toHaveCount(3)
  await expect(runningRow).toHaveCount(0)

  await page.locator('[data-task-local-list] li[data-task-id="8"] [data-local-task-cancel]').click()
  const risk = page.locator('#risk-dialog')
  await expect(risk).toBeVisible()
  await expect(risk).toHaveClass(/risk-yellow/)
  await expect(risk.locator('[data-risk-title]')).toContainText('取消本地任务')
  await risk.locator('[data-risk-confirm]').click()
  await expect.poll(async () => (await commandCalls('task_cancel')).some((args) => args.taskId === 8)).toBe(true)
  await expect(rows).toHaveCount(2)

  await page.locator('[data-task-status="cancelled"]').click()
  await expect(rows).toHaveCount(3)
  const cancelledRow = page.locator('[data-task-local-list] li[data-task-id="8"]')
  await expect(cancelledRow).toBeVisible()
  await expect(cancelledRow.locator('.task-status-pill')).toHaveText('已取消')
  await expect(cancelledRow.locator('[data-local-task-retry]')).toHaveText('重新加入队列')

  const allCalls = await page.evaluate(() => window.__testState.calls.map((call: { cmd: string }) => call.cmd))
  expect(allCalls).not.toContain('local_catalogue')
})

test('task center filters remote jobs by source and controls retry and cancel', async ({ page }) => {
  await mockTauri(page, {
    localTasks: [
      { id: 1, path: '/Docs/done.bin', size: 2048, state: 'completed', completed_chunks: 1 },
      { id: 2, path: '/Docs/queued.bin', size: 2048, state: 'queued', completed_chunks: 0 },
    ],
    remoteJobs: [
      {
        id: 'job-run',
        kind: 'upload',
        title: 'upload-archive.bin',
        path: '/Docs/upload-archive.bin',
        state: 'running',
        phase: 'uploading',
        bytes_done: 5000000,
        bytes_total: 12000000,
        speed_bps: 1500000,
        eta_seconds: 5,
        attempts: 1,
      },
      {
        id: 'job-fail',
        kind: 'download',
        title: 'download-report.pdf',
        path: '/Docs/download-report.pdf',
        state: 'failed',
        phase: 'failed',
        bytes_done: 1024,
        bytes_total: 4096,
        error_code: 'network',
        error: 'connection reset',
        attempts: 1,
      },
    ],
  })
  await page.goto('/')
  await expect(page.locator('#nav-task-count')).toHaveText('4')
  await page.locator('a[href="#task-center"]').click()
  const remoteSection = page.locator('[data-task-remote-section]')
  const localSection = page.locator('[data-task-local-section]')
  const remoteRows = page.locator('[data-task-remote-rows] .remote-job')
  await expect(remoteSection).toBeVisible()
  await expect(remoteRows).toHaveCount(2)
  await expect(localSection).toBeVisible()
  await expect(page.locator('[data-task-local-list] li.task-item')).toHaveCount(2)
  await expect(page.locator('[data-task-local-list] li[data-task-id="2"] [data-local-task-start]')).toHaveText('开始')

  const commandCalls = async (cmd: string) => page.evaluate((name) => window.__testState.calls
    .filter((call: { cmd: string }) => call.cmd === name)
    .map((call: { args: Record<string, unknown> }) => call.args), cmd)

  await page.locator('[data-task-source]').selectOption('remote')
  await expect(localSection).toBeHidden()
  await expect(remoteSection).toBeVisible()
  await expect(remoteRows).toHaveCount(2)
  await expect(page.locator('[data-task-filter-count="all"]')).toHaveText('2')
  await expect(page.locator('[data-task-filter-count="active"]')).toHaveText('1')
  await expect(page.locator('[data-task-filter-count="failed"]')).toHaveText('1')

  const failedJob = remoteSection.locator('.remote-job[data-job-id="job-fail"]')
  await expect(failedJob).toHaveClass(/failed/)
  await failedJob.locator('[data-retry-job]').click()
  const risk = page.locator('#risk-dialog')
  await expect(risk).toBeVisible()
  await expect(risk).toHaveClass(/risk-yellow/)
  await expect(risk.locator('[data-risk-title]')).toContainText('重试远端任务')
  await risk.locator('[data-risk-confirm]').click()
  await expect.poll(async () => (await commandCalls('remote_retry')).some((args) => args.jobId === 'job-fail')).toBe(true)
  await expect(failedJob).toHaveClass(/queued/)
  await expect(failedJob.locator('[data-retry-job]')).toHaveCount(0)

  const runningJob = remoteSection.locator('.remote-job[data-job-id="job-run"]')
  await expect(runningJob.locator('[data-cancel-job]')).toBeVisible()
  await runningJob.locator('[data-cancel-job]').click()
  await expect(risk).toBeVisible()
  await expect(risk).toHaveClass(/risk-yellow/)
  await expect(risk.locator('[data-risk-title]')).toContainText('取消远端任务')
  await risk.locator('[data-risk-confirm]').click()
  await expect.poll(async () => (await commandCalls('remote_cancel')).some((args) => args.jobId === 'job-run')).toBe(true)
  await expect(runningJob).toHaveClass(/cancelled/)
  await expect(runningJob.locator('[data-cancel-job]')).toHaveCount(0)

  await page.locator('[data-task-source]').selectOption('all')
  await expect(localSection).toBeVisible()
  await expect(page.locator('[data-task-local-list] li.task-item')).toHaveCount(2)
  await expect(remoteRows).toHaveCount(2)
  await expect(page.locator('[data-task-filter-count="all"]')).toHaveText('4')
})

test('trash page restores entries and empties trash with risk confirmation', async ({ page }) => {
  await mockTauri(page, {
    trashEntries: [
      { id: 11, original_path: '/Docs/deleted-report.pdf', name: 'deleted-report.pdf', kind: 'file', size: 4096, deleted_at: 1700000000 },
      { id: 12, original_path: '/Docs/old-folder', name: 'old-folder', kind: 'directory', deleted_at: 1700000100 },
    ],
  })
  await page.goto('/')
  const navTrash = page.locator('a[href="#trash"]')
  await navTrash.click()
  await expect(page.locator('[data-main-panel="trash"]')).toBeVisible()
  await expect(page.locator('[data-main-panel="files"]')).toBeHidden()
  await expect(navTrash).toHaveAttribute('aria-current', 'page')
  const pageRows = page.locator('[data-trash-page-list] .trash-row')
  await expect(pageRows).toHaveCount(2)
  await expect(pageRows.first()).toContainText('deleted-report.pdf')
  await expect(pageRows.first()).toContainText('/Docs/deleted-report.pdf')
  await expect(page.locator('[data-trash-page-summary]')).toContainText('共 2 项')
  await expect(page.locator('[data-trash-page-empty]')).toBeEnabled()
  await expect.poll(async () => page.evaluate(() => window.__testState.calls.some((call: { cmd: string }) => call.cmd === 'trash_list'))).toBe(true)

  await page.locator('[data-trash-page-list] .trash-row[data-trash-id="11"] [data-trash-page-restore]').click()
  await expect.poll(async () => page.evaluate(() => window.__testState.calls.some((call: { cmd: string; args?: { id?: number; destination?: unknown } }) => call.cmd === 'trash_restore' && call.args?.id === 11 && call.args?.destination === null))).toBe(true)
  await expect(pageRows).toHaveCount(1)
  await expect(pageRows.first()).toContainText('/Docs/old-folder')
  await expect(page.locator('[data-trash-page-summary]')).toContainText('共 1 项')

  await page.locator('[data-trash-page-empty]').click()
  const risk = page.locator('#risk-dialog')
  await expect(risk).toBeVisible()
  await expect(risk).toHaveClass(/risk-red/)
  await expect(risk.locator('[data-risk-confirm]')).toBeDisabled()
  await risk.locator('[data-risk-ack]').check()
  await risk.locator('[data-risk-confirm]').click()
  await expect.poll(async () => page.evaluate(() => window.__testState.calls.some((call: { cmd: string; args?: { id?: unknown } }) => call.cmd === 'trash_empty' && call.args?.id === null))).toBe(true)
  await expect(pageRows).toHaveCount(0)
  await expect(page.locator('[data-trash-page-list]')).toContainText('回收站为空')
  await expect(page.locator('[data-trash-page-summary]')).toContainText('共 0 项')
  await expect(page.locator('[data-trash-page-empty]')).toBeDisabled()

  await page.locator('a[href="#files"]').click()
  await expect(page.locator('[data-main-panel="files"]')).toBeVisible()
  await expect(page.locator('[data-main-panel="trash"]')).toBeHidden()
  await expect(page.locator('a[href="#files"]')).toHaveAttribute('aria-current', 'page')
})

test('topbar search from task center returns to files search', async ({ page }) => {
  await mockTauri(page, {
    localItems: [
      { name: 'Docs', path: '/Docs', kind: 'folder' },
      { name: 'special-report.pdf', path: '/Docs/special-report.pdf', kind: 'file', size: 2048 },
    ],
    localTasks: [{ id: 1, path: '/Docs/special-report.pdf', size: 2048, state: 'completed', completed_chunks: 1 }],
  })
  await page.goto('/')
  await expect(page.locator('tbody tr[data-path="/Docs"]')).toBeVisible()
  await page.locator('a[href="#task-center"]').click()
  await expect(page.locator('[data-main-panel="tasks"]')).toBeVisible()
  await expect(page.locator('[data-main-panel="files"]')).toBeHidden()

  await page.locator('#file-search').fill('REPORT')
  await expect(page.locator('[data-main-panel="files"]')).toBeVisible()
  await expect(page.locator('[data-main-panel="tasks"]')).toBeHidden()
  await expect(page.locator('a[href="#files"]')).toHaveAttribute('aria-current', 'page')
  await expect.poll(async () => {
    const calls = await page.evaluate(() => window.__testState.calls)
    const searchCall = calls.find((call: { cmd: string }) => call.cmd === 'local_search_files')
    return searchCall?.args
  }).toMatchObject({ query: 'REPORT', limit: 50 })
  await expect(page.locator('tbody tr[data-path="/Docs/special-report.pdf"]')).toBeVisible()
  await expect(page.locator('[data-page-summary]')).toContainText('找到 1 个匹配文件')
})

test('sync center previews a plan before execution and enqueues confirmed runs', async ({ page }) => {
  await mockTauri(page, {
    syncProfiles: [{ id: 1, name: 'docs-backup', mode: 'backup' }],
    syncPlans: {
      1: {
        entries: [
          { action: 'upload', relative_path: 'docs/new.txt', reason: 'new_local', size: 4096 },
          { action: 'skip', relative_path: 'tmp/ignore.txt', reason: 'delete_disabled' },
        ],
      },
    },
  })
  await page.goto('/')
  const nav = page.locator('a[data-main-nav="sync"]')
  await nav.click()
  await expect(page.locator('[data-main-panel="sync"]')).toBeVisible()
  await expect(page.locator('[data-main-panel="files"]')).toBeHidden()
  await expect(nav).toHaveAttribute('aria-current', 'page')

  await page.locator('[data-sync-preview="1"]').click()
  const preview = page.locator('[data-sync-preview-panel]')
  await expect(preview).toBeVisible()
  await expect(preview.locator('[data-sync-count-kind="upload"] strong')).toHaveText('1')
  await expect(preview.locator('[data-sync-count-kind="skip"] strong')).toHaveText('1')
  await expect(preview.locator('[data-sync-entry-path="docs/new.txt"]')).toBeVisible()
  await expect(page.locator('[data-sync-empty-plan]')).toHaveCount(0)

  await preview.locator('[data-sync-preview-run]').click()
  const risk = page.locator('#risk-dialog')
  await expect(risk).toBeVisible()
  await expect(risk).toHaveClass(/risk-yellow/)
  await risk.locator('[data-risk-confirm]').click()
  await expect.poll(async () => page.evaluate(() => window.__testState.calls
    .filter((call: { cmd: string }) => call.cmd === 'sync_run_start')
    .map((call: { args: Record<string, unknown> }) => call.args))).toEqual([
    expect.objectContaining({ profileId: 1, forceMassDelete: false }),
  ])
  await expect(preview).toBeHidden()
})

test('sync center requires second acknowledgement for bulk deletes and confirmation for mirror deletes', async ({ page }) => {
  await mockTauri(page, {
    syncProfiles: [
      { id: 1, name: 'bulk-mirror', mode: 'mirror', allow_delete: true },
      { id: 2, name: 'small-mirror', mode: 'mirror', allow_delete: true, allow_mass_delete: true },
    ],
    syncPlans: {
      1: {
        entries: [
          { action: 'delete_remote', relative_path: 'gone-1.txt' },
          { action: 'delete_remote', relative_path: 'gone-2.txt' },
          { action: 'upload', relative_path: 'keep.txt' },
        ],
      },
      2: {
        status: 'planned',
        entries: [{ action: 'delete_remote', relative_path: 'extra.txt' }],
      },
    },
  })
  await page.goto('/')
  await page.locator('a[data-main-nav="sync"]').click()
  await expect(page.locator('[data-sync-preview="1"]')).toBeVisible()

  await page.locator('[data-sync-preview="1"]').click()
  const preview = page.locator('[data-sync-preview-panel]')
  await expect(preview.locator('[data-sync-mass-delete-warning]')).toBeVisible()
  await preview.locator('[data-sync-preview-run]').click()
  let risk = page.locator('#risk-dialog')
  await expect(risk).toBeVisible()
  await expect(risk).toHaveClass(/risk-red/)
  await expect(risk.locator('[data-risk-ack-wrap]')).toBeVisible()
  await expect(risk.locator('[data-risk-confirm]')).toBeDisabled()
  await risk.locator('[data-risk-ack]').check()
  await expect(risk.locator('[data-risk-confirm]')).toBeEnabled()
  await risk.locator('[data-risk-confirm]').click()
  await expect.poll(async () => page.evaluate(() => window.__testState.calls
    .filter((call: { cmd: string }) => call.cmd === 'sync_run_start')
    .map((call: { args: Record<string, unknown> }) => call.args))).toEqual([
    expect.objectContaining({ profileId: 1, forceMassDelete: true }),
  ])

  await page.locator('[data-sync-preview="2"]').click()
  await expect(preview.locator('[data-sync-delete-warning]')).toBeVisible()
  await expect(preview.locator('[data-sync-mass-delete-warning]')).toHaveCount(0)
  await preview.locator('[data-sync-preview-run]').click()
  risk = page.locator('#risk-dialog')
  await expect(risk).toBeVisible()
  await expect(risk).toHaveClass(/risk-red/)
  await risk.locator('[data-risk-ack]').check()
  await risk.locator('[data-risk-confirm]').click()
  await expect.poll(async () => page.evaluate(() => window.__testState.calls
    .filter((call: { cmd: string }) => call.cmd === 'sync_run_start')
    .map((call: { args: Record<string, unknown> }) => call.args))).toHaveLength(2)
  const argsList = await page.evaluate(() => window.__testState.calls
    .filter((call: { cmd: string }) => call.cmd === 'sync_run_start')
    .map((call: { args: { profileId?: number; forceMassDelete?: boolean } }) => call.args))
  expect(argsList[1]).toMatchObject({ profileId: 2, forceMassDelete: false })
})

test('sync center renders an empty plan when the profile is converged', async ({ page }) => {
  await mockTauri(page, {
    syncProfiles: [{ id: 7, name: 'converged', mode: 'two_way' }],
    syncPlans: { 7: { entries: [] } },
  })
  await page.goto('/')
  await page.locator('a[data-main-nav="sync"]').click()
  await page.locator('[data-sync-preview="7"]').click()
  const preview = page.locator('[data-sync-preview-panel]')
  await expect(preview).toBeVisible()
  await expect(preview.locator('[data-sync-empty-plan]')).toContainText('空计划')
  await expect(preview.locator('[data-sync-preview-run]')).toBeDisabled()
})

test('conflict center shows both versions, saves conflict resolution and lists keep-both history', async ({ page }) => {
  await mockTauri(page, {
    syncProfiles: [{ id: 3, name: 'docs-two-way', mode: 'two_way' }],
    syncPlans: {
      3: {
        entries: [
          { action: 'conflict', relative_path: 'docs/report.txt', reason: 'both_changed', size: 4096, local_sha256: 'a'.repeat(64), remote_sha256: 'c'.repeat(64) },
        ],
      },
    },
    syncHistory: [
      {
        kind: 'conflict_kept_both',
        relative_path: 'docs/both.txt',
        details: { resolution: 'keep_both', conflict_path: 'docs/both (conflict 9).txt' },
        created_at: 1700000600,
      },
    ],
  })
  await page.goto('/')
  await page.locator('a[data-main-nav="sync"]').click()
  const conflict = page.locator('.sync-conflict-item[data-conflict-path="docs/report.txt"]')
  await expect(conflict).toBeVisible()
  await expect(conflict).toContainText('a'.repeat(64))
  await expect(conflict).toContainText('c'.repeat(64))
  await expect(conflict.locator('[data-sync-resolve-resolution="keep_local"]')).toHaveAttribute('aria-pressed', 'false')
  await expect(page.locator('.sync-history-row')).toContainText('docs/both (conflict 9).txt')

  await conflict.locator('[data-sync-resolve-resolution="keep_local"]').click()
  await expect.poll(async () => page.evaluate(() => window.__testState.calls
    .filter((call: { cmd: string }) => call.cmd === 'sync_conflict_resolve')
    .map((call: { args: Record<string, unknown> }) => call.args))).toEqual([
    expect.objectContaining({ profileId: 3, relativePath: 'docs/report.txt', resolution: 'keep_local' }),
  ])
  await expect(page.locator('.sync-conflict-item[data-conflict-path="docs/report.txt"] [data-sync-resolve-resolution="keep_local"]')).toHaveAttribute('aria-pressed', 'true')

  await page.locator('[data-sync-preview="3"]').click()
  const preview = page.locator('[data-sync-preview-panel]')
  await expect(preview.locator('[data-entry-resolution]')).toContainText('保留本地')

  await page.locator('.sync-conflict-item [data-sync-resolve-resolution="keep_remote"]').click()
  await expect(page.locator('.sync-conflict-item [data-sync-resolve-resolution="keep_remote"]')).toHaveAttribute('aria-pressed', 'true')
})

test('recent files page paginates and clears history through risk confirmation', async ({ page }) => {
  const recentItems: MockFileResultItem[] = Array.from({ length: 32 }, (_, index) => ({
    source: 'local',
    name: `doc-${index + 1}.txt`,
    path: `/Docs/doc-${index + 1}.txt`,
    size: 1024,
    last_at: 1700000000 + index,
    last_action: index % 2 === 0 ? 'open' : 'download',
  }))
  await mockTauri(page, { recentItems })
  await page.goto('/')
  const nav = page.locator('a[data-main-nav="recent"]')
  await nav.click()
  await expect(page.locator('[data-main-panel="recent"]')).toBeVisible()
  await expect(page.locator('[data-main-panel="files"]')).toBeHidden()
  await expect(nav).toHaveAttribute('aria-current', 'page')
  const rows = page.locator('[data-recent-list] .file-result-item')
  await expect(rows).toHaveCount(30)
  await expect(page.locator('[data-recent-prev]')).toBeDisabled()
  await expect(page.locator('[data-recent-next]')).toBeEnabled()
  await expect(page.locator('[data-recent-page-status]')).toContainText('共 32 项')

  await page.locator('[data-recent-next]').click()
  await expect(rows).toHaveCount(2)
  await expect(page.locator('[data-recent-prev]')).toBeEnabled()
  await expect.poll(async () => page.evaluate(() => window.__testState.calls
    .filter((call: { cmd: string }) => call.cmd === 'recent_files')
    .map((call: { args: Record<string, unknown> }) => call.args)
    .some((args: Record<string, unknown>) => args.offset === 30))).toBe(true)

  await page.locator('[data-recent-clear]').click()
  const risk = page.locator('#risk-dialog')
  await expect(risk).toBeVisible()
  await expect(risk).toHaveClass(/risk-yellow/)
  await risk.locator('[data-risk-confirm]').click()
  await expect(page.locator('[data-recent-empty]')).toBeVisible()
  await expect(page.locator('[data-recent-clear]')).toBeDisabled()
  await expect.poll(async () => page.evaluate(() => window.__testState.calls.some((call: { cmd: string }) => call.cmd === 'clear_recent_files'))).toBe(true)
})

test('global search opens with Enter and filters by scope dropdown with live counts', async ({ page }) => {
  await mockTauri(page, {
    searchItems: [
      { source: 'local', name: 'report-a.txt', path: '/Docs/report-a.txt', size: 2048 },
      { source: 'remote', name: 'report-b.mp4', path: '/Remote/report-b.mp4', version: 3 },
      { source: 'imported', name: 'report-c.pdf', path: '/Imported/收藏夹/report-c.pdf', size: 4096, source_title: '收藏夹', status: 'available' },
    ],
  })
  await page.goto('/')
  await page.locator('#file-search').fill('report')
  await page.locator('#file-search').press('Enter')
  await expect(page.locator('[data-main-panel="search"]')).toBeVisible()
  await expect(page.locator('[data-main-panel="files"]')).toBeHidden()
  await expect.poll(async () => page.evaluate(() => window.__testState.calls
    .filter((call: { cmd: string }) => call.cmd === 'global_search')
    .map((call: { args: Record<string, unknown> }) => call.args)
    .some((args: Record<string, unknown>) => args.query === 'report' && args.scope === 'all'))).toBe(true)

  const rows = page.locator('[data-search-results] .file-result-item')
  await expect(rows).toHaveCount(3)
  await expect(page.locator('[data-search-summary]')).toContainText('找到 3 个结果')
  await expect(page.locator('[data-search-scope]')).toHaveValue('all')
  await expect(page.locator('[data-search-scope-counts]')).toContainText('本地 1')

  await page.locator('[data-search-scope]').selectOption('remote')
  await expect(rows).toHaveCount(1)
  await expect(rows.first()).toHaveAttribute('data-result-source', 'remote')
  await expect(rows.first()).toContainText('v3')
  await expect(page.locator('[data-search-scope-counts]')).toContainText('本地 1')

  await page.locator('[data-search-scope]').selectOption('imported')
  await expect(rows).toHaveCount(1)
  await expect(rows.first()).toContainText('收藏夹')
  await expect(rows.first().locator('[data-result-action="imports"]')).toBeVisible()
})

test('global search locates local directories and remote space folders', async ({ page }) => {
  await mockTauri(page, {
    remote: true,
    localItems: [
      { name: 'deep', path: '/Docs/deep', kind: 'folder' },
      { name: 'report-spec.pdf', path: '/Docs/deep/report-spec.pdf', kind: 'file', size: 4096 },
    ],
    searchItems: [
      { source: 'local', name: 'report-spec.pdf', path: '/Docs/deep/report-spec.pdf', size: 4096 },
      { source: 'remote', name: 'video.mp4', path: '/Docs/video.mp4', version: 1 },
    ],
  })
  await page.goto('/')
  await page.locator('#file-search').fill('report')
  await page.locator('#file-search').press('Enter')
  await expect(page.locator('[data-search-results] [data-result-source="local"]')).toHaveCount(1)
  await page.locator('[data-search-results] [data-result-action="locate"]').click()

  await expect(page.locator('[data-main-panel="files"]')).toBeVisible()
  await expect(page.locator('[data-main-panel="search"]')).toBeHidden()
  await expect(page.locator('#file-search')).toHaveValue('')
  await expect(page.locator('[data-page-title]')).toHaveText('deep')
  const localRow = page.locator('tbody tr[data-path="/Docs/deep/report-spec.pdf"]')
  await expect(localRow).toBeVisible()
  await expect(localRow).toHaveClass(/is-located/)

  await page.locator('#file-search').fill('video')
  await page.locator('#file-search').press('Enter')
  await expect(page.locator('[data-search-results] [data-result-source="remote"]')).toHaveCount(1)
  await page.locator('[data-search-results] [data-result-action="locate"]').click()
  await expect(page.locator('tbody tr[data-path="/Docs/video.mp4"]')).toBeVisible()
  await expect(page.locator('[data-breadcrumb]')).toContainText('远端空间')
})

test('opening preview from global search records a recent file entry', async ({ page }) => {
  await mockTauri(page, {
    remote: true,
    searchItems: [{ source: 'remote', name: 'video.mp4', path: '/Docs/video.mp4', version: 1 }],
  })
  await page.goto('/')
  await page.locator('#file-search').fill('video')
  await page.locator('#file-search').press('Enter')
  await expect(page.locator('[data-search-results] [data-result-source="remote"]')).toHaveCount(1)
  await page.locator('[data-search-results] [data-result-action="actions"]').click()
  await expect(page.locator('#actions-dialog')).toBeVisible()
  await page.locator('#actions-dialog [data-file-action="preview"]').click()
  await expect(page.locator('#preview-dialog')).toBeVisible()
  await expect.poll(async () => page.evaluate(() => window.__testState.calls
    .filter((call: { cmd: string }) => call.cmd === 'record_recent_file')
    .map((call: { args: Record<string, unknown> }) => call.args))).toEqual([
    expect.objectContaining({ path: '/Docs/video.mp4', source: 'remote', action: 'preview' }),
  ])
})

test('version timeline opens from file actions, downloads specific versions and restores trash copies', async ({ page }) => {
  await mockTauri(page, {
    searchItems: [{ source: 'remote', name: 'report.pdf', path: '/Docs/report.pdf', version: 3 }],
    timelineRemote: [
      { path: '/Docs/report.pdf', version: 3, message_id: 33 },
      { path: '/Docs/report.pdf', version: 2, message_id: 22 },
      { path: '/Docs/report.pdf', version: 1, message_id: 11 },
    ],
    timelineTrash: [{ id: 55, original_path: '/Docs/report.pdf', name: 'report.pdf', kind: 'file', size: 1024, sha256: 'a'.repeat(64), deleted_at: 1700005000 }],
    timelineStaged: { id: 9, path: '/Docs/report.pdf', size: 2048, state: 'dirty', updated_at: 1700005100 },
    dialogQueue: ['C:\\out\\report-v2.pdf'],
  })
  await page.goto('/')
  await page.locator('#file-search').fill('report')
  await page.locator('#file-search').press('Enter')
  await page.locator('[data-search-results] [data-result-action="actions"]').click()
  await expect(page.locator('#actions-dialog')).toBeVisible()
  await page.locator('#actions-dialog [data-file-action="versions"]').click()

  await expect(page.locator('[data-main-panel="recovery"]')).toBeVisible()
  await expect(page.locator('[data-main-panel="search"]')).toBeHidden()
  await expect(page.locator('a[data-main-nav="recovery"]')).toHaveAttribute('aria-current', 'page')
  await expect(page.locator('[data-timeline-path]')).toHaveValue('/Docs/report.pdf')
  const versionRows = page.locator('[data-timeline-remote] [data-remote-version]')
  await expect(versionRows).toHaveCount(3)
  await expect(page.locator('[data-timeline-remote] .version-timeline-row').first()).toHaveAttribute('data-remote-version', '3')
  await expect(page.locator('[data-timeline-draft]')).toBeVisible()
  await expect(page.locator('[data-timeline-trash] .version-timeline-row')).toHaveCount(1)

  await page.locator('[data-version-download="2"]').click()
  const risk = page.locator('#risk-dialog')
  await expect(risk).toBeVisible()
  await risk.locator('[data-risk-confirm]').click()
  await expect.poll(async () => page.evaluate(() => window.__testState.calls
    .filter((call: { cmd: string }) => call.cmd === 'remote_download_start')
    .map((call: { args: Record<string, unknown> }) => call.args))).toEqual([
    expect.objectContaining({ path: '/Docs/report.pdf', version: 2, destination: 'C:\\out\\report-v2.pdf' }),
  ])

  await page.locator('[data-timeline-trash] [data-trash-timeline-restore="original"]').click()
  await expect.poll(async () => page.evaluate(() => window.__testState.calls.some((call: { cmd: string; args?: { id?: number } }) => call.cmd === 'trash_restore' && call.args?.id === 55))).toBe(true)
  await expect(page.locator('[data-timeline-trash] .version-timeline-row')).toHaveCount(0)
})

test('recovery center verifies and restores content backups with inline reports', async ({ page }) => {
  await mockTauri(page, {
    dialogQueue: ['D:\\backup-dir', 'D:\\backup-dir'],
    verifyReport: {
      valid: false,
      files: 10,
      bytes: 1024,
      mismatches: ['/Docs/bad.bin'],
      missing: ['/Docs/lost.bin'],
      remote_only_references: 1,
    },
  })
  await page.goto('/')
  await page.locator('a[data-main-nav="recovery"]').click()
  await expect(page.locator('[data-main-panel="recovery"]')).toBeVisible()
  await expect(page.locator('[data-recovery-audit-list]')).toContainText('暂无审计记录')

  await page.locator('[data-recovery-action="verify-backup"]').click()
  const report = page.locator('[data-backup-report]')
  await expect(report).toBeVisible()
  await expect(report).toHaveClass(/is-error/)
  await expect(report).toContainText('校验未通过')
  await expect(report).toContainText('/Docs/bad.bin')
  await expect(report).toContainText('/Docs/lost.bin')

  await page.locator('[data-recovery-action="restore-backup"]').click()
  const risk = page.locator('#risk-dialog')
  await expect(risk).toBeVisible()
  await expect(risk.locator('[data-risk-ack-wrap]')).toBeVisible()
  await risk.locator('[data-risk-ack]').check()
  await risk.locator('[data-risk-confirm]').click()
  await expect(report).not.toHaveClass(/is-error/)
  await expect(report).toContainText('新恢复 5 个')
  await expect.poll(async () => page.evaluate(() => window.__testState.calls
    .filter((call: { cmd: string }) => call.cmd === 'content_backup_restore')
    .map((call: { args: Record<string, unknown> }) => call.args))).toEqual([
    expect.objectContaining({ directory: 'D:\\backup-dir' }),
  ])
})

test('recovery center inspects and queues recovery package restores', async ({ page }) => {
  await mockTauri(page, {
    dialogQueue: ['C:\\pkg.json', 'C:\\pkg.json', 'C:\\restore-out'],
  })
  await page.goto('/')
  await page.locator('a[data-main-nav="recovery"]').click()
  await page.locator('[data-recovery-action="inspect-package"]').click()
  const report = page.locator('[data-recovery-package-report]')
  await expect(report).toContainText('3 个文件引用')
  await expect(report).toContainText('2 个目录')

  await page.locator('[data-recovery-action="restore-package"]').click()
  const risk = page.locator('#risk-dialog')
  await expect(risk).toBeVisible()
  await risk.locator('[data-risk-confirm]').click()
  await expect.poll(async () => page.evaluate(() => window.__testState.calls
    .filter((call: { cmd: string }) => call.cmd === 'remote_restore_start')
    .map((call: { args: Record<string, unknown> }) => call.args))).toEqual([
    expect.objectContaining({ package: 'C:\\pkg.json', destination: 'C:\\restore-out' }),
  ])
  await expect(report).toContainText('已加入队列')
})

test('third-party license notices open from settings and filter cached full text', async ({ page }) => {
  await mockTauri(page, {
    licensesText: 'Tele-Drive Third-Party Notices\n\nPackage alpha-alpha: MIT License copyright Alpha\n\nLibrary zeta-zeta: OpenSSL Apache License copyright Zeta',
  })
  await page.goto('/')
  await page.locator('a[href="#settings"]').click()
  await page.locator('#settings-dialog [data-settings-action="licenses-open"]').click()
  const dialog = page.locator('#licenses-dialog')
  await expect(dialog).toBeVisible()
  const pre = dialog.locator('[data-license-content]')
  await expect(pre).toContainText('alpha-alpha')
  await expect(pre).toContainText('zeta-zeta')
  await dialog.locator('[data-license-filter]').fill('OpenSSL')
  await expect(pre).toContainText('zeta-zeta')
  await expect(pre).not.toContainText('alpha-alpha')
  const noticeCalls = await page.evaluate(() => window.__testState.calls.filter((call: { cmd: string }) => call.cmd === 'third_party_notices').length)
  expect(noticeCalls).toBe(1)
})

test('account migration plans with camelCase IPC keys and runs unencrypted bundle with red confirmation', async ({ page }) => {
  await mockTauri(page, {})
  await page.goto('/')
  await page.locator('a[data-main-nav="recovery"]').click()
  const card = page.locator('[data-migration-card]')
  await expect(card).toBeVisible()
  await card.locator('[data-migration-source]').fill('111')
  await card.locator('[data-migration-target]').fill('222')
  await card.locator('[data-migration-bundle]').fill('D:\\bundle-dir')
  await card.locator('[data-migration-btn="plan-run"]').click()

  await expect.poll(async () => page.evaluate(() => window.__testState.calls
    .filter((call: { cmd: string }) => call.cmd === 'migration_plan')
    .map((call: { args: Record<string, unknown> }) => call.args))).toEqual([
    expect.objectContaining({ sourceAccount: '111', targetAccount: '222', bundle: 'D:\\bundle-dir', serverCopyAvailable: false }),
  ])
  const risk = page.locator('#risk-dialog')
  await expect(risk).toBeVisible()
  await expect(risk).toHaveClass(/risk-red/)
  await risk.locator('[data-risk-ack]').check()
  await risk.locator('[data-risk-confirm]').click()
  await expect.poll(async () => page.evaluate(() => window.__testState.calls
    .filter((call: { cmd: string }) => call.cmd === 'migration_run_start')
    .map((call: { args: Record<string, unknown> }) => call.args))).toEqual([
    expect.objectContaining({ bundlePath: 'D:\\bundle-dir', partSize: 8388608 }),
  ])
  await expect(page.locator('[data-migration-report]')).toContainText('已入队')
})

test('account migration export produces bundle and history shows item details', async ({ page }) => {
  await mockTauri(page, {
    dialogQueue: ['D:\\new-export-bundle'],
    migrationJobs: [{
      job: { id: 4, source_account_id: '111', target_account_id: '222', path: 'download_reupload', status: 'partial', bundle_path: 'D:\\old-bundle' },
      summary: { job_id: 4, total_items: 3, pending_items: 1, failed_items: 1, verified_items: 1, uploaded_items: 0, skipped_items: 0 },
    }],
  })
  await page.goto('/')
  await page.locator('a[data-main-nav="recovery"]').click()
  await expect(page.locator('.migration-job-row[data-migration-job-id="4"]')).toBeVisible()
  await page.locator('.migration-job-row[data-migration-job-id="4"] [data-migration-detail]').click()
  await expect(page.locator('[data-migration-detail-list]')).toContainText('/Docs/a.txt')
  await expect(page.locator('[data-migration-detail-list]')).toContainText('已验证')

  const card = page.locator('[data-migration-card]')
  await card.locator('[data-migration-source]').fill('111')
  await card.locator('[data-migration-target]').fill('222')
  await card.locator('[data-migration-btn="export-bundle"]').click()
  const risk = page.locator('#risk-dialog')
  await expect(risk).toBeVisible()
  await risk.locator('[data-risk-confirm]').click()
  await expect.poll(async () => page.evaluate(() => window.__testState.calls
    .filter((call: { cmd: string }) => call.cmd === 'migration_bundle_export')
    .map((call: { args: Record<string, unknown> }) => call.args))).toEqual([
    expect.objectContaining({ destination: 'D:\\new-export-bundle', sourceAccount: '111', targetAccount: '222', encrypted: false }),
  ])
  await expect(card.locator('[data-migration-bundle]')).toHaveValue('D:\\new-export-bundle')
})

test('account migration encrypted export passes encrypted flag and reports encrypted bundle', async ({ page }) => {
  await mockTauri(page, { dialogQueue: ['D:\\encrypted-bundle'] })
  await page.goto('/')
  await page.locator('a[data-main-nav="recovery"]').click()
  const card = page.locator('[data-migration-card]')
  await card.locator('[data-migration-source]').fill('111')
  await card.locator('[data-migration-target]').fill('222')
  await card.locator('[data-migration-encrypted]').check()
  await card.locator('[data-migration-btn="export-bundle"]').click()
  const risk = page.locator('#risk-dialog')
  await expect(risk).toBeVisible()
  await risk.locator('[data-risk-confirm]').click()
  await expect.poll(async () => page.evaluate(() => window.__testState.calls
    .filter((call: { cmd: string }) => call.cmd === 'migration_bundle_export')
    .map((call: { args: Record<string, unknown> }) => call.args))).toEqual([
    expect.objectContaining({ destination: 'D:\\encrypted-bundle', sourceAccount: '111', targetAccount: '222', encrypted: true }),
  ])
  await expect(card.locator('[data-migration-report]')).toContainText('加密迁移包')
})

test('account migration same-group takeover validates source receipt and calls space_takeover', async ({ page }) => {
  await mockTauri(page, {})
  await page.goto('/')
  await page.locator('a[data-main-nav="recovery"]').click()
  const card = page.locator('[data-migration-card]')
  await card.locator('[data-migration-btn="takeover"]').click()
  await expect(card.locator('[data-migration-report]')).toContainText('请先选择源空间回执')
  await card.locator('[data-takeover-source]').fill('D:\\old\\telegram\\space.json')
  await card.locator('[data-migration-btn="takeover"]').click()
  const risk = page.locator('#risk-dialog')
  await expect(risk).toBeVisible()
  await expect(risk).toHaveClass(/risk-yellow/)
  await risk.locator('[data-risk-confirm]').click()
  await expect.poll(async () => page.evaluate(() => window.__testState.calls
    .filter((call: { cmd: string }) => call.cmd === 'space_takeover')
    .map((call: { args: Record<string, unknown> }) => call.args))).toEqual([
    expect.objectContaining({ sourceSpace: 'D:\\old\\telegram\\space.json' }),
  ])
  await expect(card.locator('[data-migration-report]')).toContainText('原群接管已完成')
})

test('imported reference relink sends camelCase IPC argument keys', async ({ page }) => {
  await mockTauri(page, {
    importedItems: [{
      id: 12,
      source_kind: 'group',
      source_title: 'Group',
      chat_id: -100111,
      message_id: 10,
      file_id: 500,
      original_name: 'old.pdf',
      mapped_path: '/Imported/old.pdf',
      size: 100,
      source_date: 1700000000,
      status: 'missing',
      last_error: null,
      imported_at: 1700000000,
      checked_at: 1700000000,
      content_sha256: null,
      downloaded_at: null,
    }],
  })
  await page.goto('/')
  await page.locator('a[href="#settings"]').click()
  await page.locator('#settings-dialog [data-settings-action="imported-open"]').click()
  await expect(page.locator('#imported-dialog')).toBeVisible()
  await page.locator('[data-import-relink="12"]').click()
  await expect(page.locator('#import-relink-dialog')).toBeVisible()
  await page.locator('#relink-chat').fill('-100999')
  await page.locator('#relink-message').fill('321')
  await page.locator('#relink-file').fill('777')
  await page.locator('[data-relink-save]').click()
  await expect.poll(async () => page.evaluate(() => window.__testState.calls
    .filter((call: { cmd: string }) => call.cmd === 'imported_relink')
    .map((call: { args: Record<string, unknown> }) => call.args))).toEqual([
    expect.objectContaining({ id: 12, chatId: -100999, messageId: 321, fileId: 777 }),
  ])
})
