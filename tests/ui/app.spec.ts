import { test, expect, type Page } from '@playwright/test'

type MockLocalItem = {
  name: string
  path: string
  kind: 'folder' | 'file'
  size?: number
  staging_state?: string
}

type MockLocalTask = { id: number; path: string; size: number; state: string; completed_chunks: number; last_error?: string | null }

async function mockTauri(
  page: Page,
  options: {
    remote?: boolean
    winfspInstalled?: boolean
    vcRuntimeInstalled?: boolean
    localItems?: MockLocalItem[]
    localTasks?: MockLocalTask[]
  } = {},
) {
  await page.addInitScript((runtime) => {
    const remote = runtime.remote
    const localItems: MockLocalItem[] = runtime.localItems ?? []
    const localTasks: MockLocalTask[] = runtime.localTasks ?? []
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
        if (cmd.startsWith('plugin:dialog|')) return null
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
            return { jobs: [], active: null }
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
