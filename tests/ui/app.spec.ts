import { test, expect, type Page } from '@playwright/test'

async function mockTauri(page: Page, options: { remote?: boolean; winfspInstalled?: boolean; vcRuntimeInstalled?: boolean } = {}) {
  await page.addInitScript((runtime) => {
    const remote = runtime.remote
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
      updateFetchReport: null,
      winfspInstalled: runtime.winfspInstalled,
      vcRuntimeInstalled: runtime.vcRuntimeInstalled,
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
              update_manifest: '',
              update_public_key: '',
              auto_start: false,
              auto_mount: false,
            }
          case 'save_ui_settings':
            return null
          case 'local_catalogue':
            return { directories: [], files: [], tasks: [], staging: [] }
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
          case 'update_fetch': {
            if (!args || !args.manifest || !args.publicKey) throw new Error('release_source_missing')
            return state.updateFetchReport ?? {
              status: 'downloaded',
              version: '0.2.0',
              resumed_from: 1024,
              downloaded_bytes: 2048,
              size: 3072,
            }
          }
          case 'vc_runtime_status':
            return {
              installed: state.vcRuntimeInstalled,
              missing: state.vcRuntimeInstalled ? [] : ['msvcp140.dll', 'vcruntime140.dll', 'vcruntime140_1.dll'],
            }
          case 'winfsp_status':
            return {
              installed: state.winfspInstalled,
              bundled_installer: true,
              bundled_version: '2.2.26323',
            }
          case 'winfsp_install':
            state.winfspInstalled = true
            return { status: 'installed', version: '2.2.26323' }
          case 'open_winfsp_repository':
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
  }, { remote: Boolean(options.remote), winfspInstalled: options.winfspInstalled ?? true, vcRuntimeInstalled: options.vcRuntimeInstalled ?? true })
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

test('bundled WinFsp installer is offered and mount continues after installation', async ({ page }) => {
  await mockTauri(page, { winfspInstalled: false })
  await page.goto('/')
  await page.locator('a[href="#settings"]').click()
  await expect(page.locator('#settings-dialog')).toContainText('WinFsp - Windows File System Proxy, Copyright (C) Bill Zissimopoulos')
  const component = page.locator('[data-setting-winfsp]')
  await expect(component).toContainText('2.2.26323')
  await expect(page.locator('[data-settings-action="winfsp-install"]')).toBeVisible()
  await page.locator('[data-open-winfsp-link]').click()

  await page.locator('[data-settings-action="mount-start"]').click()
  const risk = page.locator('#risk-dialog')
  await expect(risk).toBeVisible()
  await expect(risk).not.toContainText('WinFsp')
  await risk.locator('[data-risk-confirm]').click()
  await expect(risk).toContainText('WinFsp - Windows File System Proxy, Copyright (C) Bill Zissimopoulos')
  await expect(risk).toContainText('https://github.com/winfsp/winfsp')
  await risk.locator('[data-risk-confirm]').click()

  await expect.poll(async () => {
    const calls = await page.evaluate(() => window.__testState.calls)
    return calls.map((call: { cmd: string }) => call.cmd)
  }).toEqual(expect.arrayContaining(['open_winfsp_repository', 'winfsp_status', 'winfsp_install', 'mount_start']))
  const calls = await page.evaluate(() => window.__testState.calls)
  const commands = calls.map((call: { cmd: string }) => call.cmd)
  expect(commands.indexOf('winfsp_install')).toBeGreaterThan(commands.indexOf('winfsp_status'))
  expect(commands.indexOf('mount_start')).toBeGreaterThan(commands.indexOf('winfsp_install'))
  await expect(page.locator('#notice')).toContainText('T:')
})

test('missing VC++ runtime shows reminder before Telegram sign-in', async ({ page }) => {
  await mockTauri(page, { vcRuntimeInstalled: false })
  await page.goto('/')
  await expect(page.locator('#notice')).toContainText('Visual C++')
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
  const updateNav = page.locator('[data-settings-jump="settings-update"]')
  await updateNav.click()
  await expect(updateNav).toHaveClass(/is-active/)
  await expect(page.locator('#settings-update')).toBeVisible()
  await expect(page.locator('#settings-update')).toContainText('更新')
})

test('update settings exposes resumable download and reports resumed bytes', async ({ page }) => {
  await mockTauri(page)
  await page.goto('/')
  await page.locator('a[href="#settings"]').click()
  const manifest = page.locator('#setting-update-manifest')
  const publicKey = page.locator('#setting-update-public-key')
  await manifest.fill('https://updates.example.test/tele-drive-update.json')
  await publicKey.fill('C:\\mockdata\\release-public-key.json')
  const fetchButton = page.locator('[data-settings-action="update-fetch"]')
  await expect(fetchButton).toBeVisible()
  await expect(fetchButton).toContainText('支持续传')
  await fetchButton.click()
  const result = page.locator('[data-update-result]')
  await expect(result).toContainText('续传完成并校验')
  await expect(result).toContainText('0.2.0')
  const calls = await page.evaluate(() => window.__testState.calls)
  const fetchCall = calls.find((call: { cmd: string }) => call.cmd === 'update_fetch')
  expect(fetchCall?.args).toMatchObject({
    manifest: 'https://updates.example.test/tele-drive-update.json',
    publicKey: 'C:\\mockdata\\release-public-key.json',
  })

  await page.evaluate(() => {
    window.__testState.updateFetchReport = {
      status: 'already_present',
      version: '0.2.0',
      resumed_from: 0,
      downloaded_bytes: 0,
      size: 3072,
    }
  })
  await fetchButton.click()
  await expect(result).toContainText('无需重复下载')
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
