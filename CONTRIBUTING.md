# 参与 Tele-Drive 开发 · Contributing

[简体中文](#contributing-zh) · [English](#english) · [README](README.md)

安全问题请先阅读 [SECURITY.md](SECURITY.md)，避免公开披露敏感细节。 / For security issues, follow the [private reporting instructions](SECURITY.md).

<a id="contributing-zh"></a>

## 简体中文

**报告问题**时，请写明 Windows 与应用版本、安装版或便携版、是否挂载盘符、最短复现步骤、预期与实际结果。传输问题请注明本地或远端任务、失败阶段和错误码。请用示例文件复现，遮住账号、路径、二维码和群组信息。不要提交凭据、验证码、会话数据库、保险库材料、签名私钥或完整日志。

**准备环境**：在 Windows x64 上准备 Node.js 与 npm、Rust MSVC 工具链、Visual Studio C++ 构建工具和 WebView2。只改界面时，在仓库根目录运行 `npm ci` 和 `npm run dev` 即可预览；浏览器预览不连接真实 Telegram 账号。桌面开发请先阅读[开发说明](docs/DEVELOPMENT.md)。

**提交前**：一次改动聚焦一个问题，说明影响范围，列出已运行与未运行的检查。修复缺陷请附回归测试。界面变更请同步更新 `src/i18n.ts` 中的中英文文案，按[设计规范](docs/DESIGN.md)检查浅色、深色与键盘操作。请勿提交 `.local/`、`release/` 或个人配置。

<a id="english"></a>

## English

**Reporting a bug:** Include Windows and Tele-Drive versions, package type, mount state, minimal steps, expected and actual results. For transfers, specify local or remote, the failed stage and the error code. Use sample files. Redact identifiers, paths, QR codes and chat details. Keep credentials, verification codes, session databases, vault material, signing keys and raw logs private.

**Setup:** Use Windows x64, Node.js with npm, Rust MSVC, Visual Studio C++ Build Tools and WebView2. For a browser preview, run `npm ci` followed by `npm run dev` at the repository root. Preview skips desktop IPC and Telegram sign-in. The [development guide](docs/DEVELOPMENT.md) covers native dependencies.

**Sending changes:** Keep each change focused. Explain the impact and list checks run or skipped. Include a regression test for fixes. For UI changes, update both languages in `src/i18n.ts` and check light and dark themes plus keyboard navigation against the [design guide](docs/DESIGN.md). Exclude `.local/`, `release/` and personal configuration.

## 本地检查 · Local checks

在仓库根目录使用 PowerShell。原生依赖脚本会下载构建材料；真实挂载测试另需安装 WinFsp。 / Run in PowerShell at the repository root. The setup script downloads native dependencies. Live drive tests also require an installed WinFsp driver.

```powershell
npm ci
.\scripts\setup-native.ps1
$env:LIBCLANG_PATH = "$PWD\.local\libclang\libclang-18.1.1.data\platlib\clang\native"
cargo fmt --all -- --check
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
npm run build
npx playwright install chromium
npm run test:ui
git diff --check
```

使用 `npm run tauri dev` 启动桌面端。它会访问真实本地仓库；请在独立测试环境中验证写入、同步与删除。 / Start the desktop app with `npm run tauri dev`. It accesses the real local repository. Use an isolated environment to test writes, sync and deletions.
