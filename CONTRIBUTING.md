# 参与 Tele-Drive 开发 · Contributing

[简体中文](#contributing-zh) · [English](#english) · [README](README.md) · [Wiki](https://github.com/one-ea/Tele-Drive/wiki) · [行为准则](CODE_OF_CONDUCT.md)

安全问题请先阅读 [SECURITY.md](SECURITY.md)，避免公开披露敏感细节。 / For security issues, follow the [private reporting instructions](SECURITY.md). All participants are expected to follow the [Code of Conduct](CODE_OF_CONDUCT.md).

<a id="contributing-zh"></a>

## 简体中文

### 报告问题与提议

- 使用 [Issue 模板](https://github.com/one-ea/Tele-Drive/issues/new/choose) 报告缺陷或提出功能建议；安全漏洞不要走私开 Issue，请按 [SECURITY.md](SECURITY.md) 私下报告。
- **报告缺陷**时，请写明 Windows 与应用版本、安装版或便携版、是否挂载盘符、受影响功能、最短复现步骤、预期与实际结果。传输问题请注明本地或远端任务、失败阶段和错误码。
- 请用虚构文件复现，遮住账号、路径、二维码和群组信息。不要提交凭据、验证码、会话数据库、保险库材料、签名私钥或完整日志。

### 准备环境

在 Windows x64 上准备 Node.js 与 npm、Rust MSVC 工具链、Visual Studio C++ 构建工具和 WebView2。只改界面时，在仓库根目录运行 `npm ci` 和 `npm run dev` 即可预览；浏览器预览不连接真实 Telegram 账号。桌面开发、原生依赖与本地自签构建请先阅读[开发说明](https://github.com/one-ea/Tele-Drive/wiki/Development)。

### 提交改动

- 一次改动聚焦一个问题，说明影响范围，列出已运行与未运行的检查；修复缺陷请附回归测试。
- 界面变更请同步更新 `src/i18n.ts` 中的中英文文案，按[设计规范](https://github.com/one-ea/Tele-Drive/wiki/Design)检查浅色、深色与键盘操作。
- 只提交对开源和自编译有用的文件：源码、配置、构建/安装/签名脚本、测试、公开文档和必要资源。不要提交 `.local/`、`release/`、`target/`、`node_modules/`、个人配置、验收材料、临时文件、生成二进制、签名私钥或任何凭据。
- 提交贡献即表示你同意按项目的 [GPL-3.0-only](LICENSE) 许可提供该贡献，并确认没有引入与该项目许可不兼容的代码、二进制或素材。参与前请先查看 [SECURITY.md](SECURITY.md) 与 [行为准则](CODE_OF_CONDUCT.md)。

<a id="english"></a>

## English

### Reporting and proposing

- Use the [issue templates](https://github.com/one-ea/Tele-Drive/issues/new/choose) for bugs and feature requests. Report security vulnerabilities privately as described in [SECURITY.md](SECURITY.md); do not open a public issue for them.
- **Reporting a bug:** Include Windows and Tele-Drive versions, package type, mount state, affected feature, minimal steps, expected and actual results. For transfers, specify local or remote, the failed stage and the error code.
- Use synthetic files and redact identifiers, paths, QR codes and chat details. Keep credentials, verification codes, session databases, vault material, signing keys and raw logs private.

### Setup

Use Windows x64, Node.js with npm, Rust MSVC, Visual Studio C++ Build Tools and WebView2. For a browser preview, run `npm ci` followed by `npm run dev` at the repository root. Preview skips desktop IPC and Telegram sign-in. See the [development guide](https://github.com/one-ea/Tele-Drive/wiki/Development) for desktop development, native dependencies and local self-signed builds.

### Sending changes

- Keep each change focused. Explain the impact and list checks run or skipped. Include a regression test for fixes.
- For UI changes, update both languages in `src/i18n.ts` and check light and dark themes plus keyboard navigation against the [design guide](https://github.com/one-ea/Tele-Drive/wiki/Design).
- Commit only material useful for open source and self-building: source, configuration, build/install/signing scripts, tests, public documentation and necessary assets. Do not commit `.local/`, `release/`, `target/`, `node_modules/`, personal configuration, acceptance materials, temporary files, generated binaries, signing private keys or credentials.
- When editing GitHub Actions workflows, pin every action to an immutable commit SHA (the repository enforces `sha_pinning_required`; both CI and PR-Agent workflows are maintained this way).
- By contributing, you agree to license your contribution under the project's [GPL-3.0-only](LICENSE) and confirm it does not introduce code, binaries or assets with incompatible licensing. Review [SECURITY.md](SECURITY.md) and the [Code of Conduct](CODE_OF_CONDUCT.md) before participating.

## 本地检查 · Local checks

在仓库根目录使用 PowerShell。原生依赖脚本会下载构建材料；真实挂载测试另需安装 WinFsp。 / Run in PowerShell at the repository root. The setup script downloads native dependencies. Live drive tests also require an installed WinFsp driver.

```powershell
npm ci
.\scripts\setup-native.ps1
$env:LIBCLANG_PATH = "$PWD\.local\libclang\libclang-18.1.1.data\platlib\clang\native"
cargo fmt --all -- --check
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
python scripts/generate-third-party-notices.py --check
python scripts/check-ipc-args.py
npm run build
npx playwright install chromium
npm run test:ui
git diff --check
```

使用 `npm run tauri dev` 启动桌面端。它会访问真实本地仓库；请在独立测试环境中验证写入、同步与删除。 / Start the desktop app with `npm run tauri dev`. It accesses the real local repository. Use an isolated environment to test writes, sync and deletions.

桌面命令参数键名遵循 Tauri 2 默认 camelCase（例如 Rust `profile_id` 在 `invoke` 中对应 `profileId`）；CI 通过 `scripts/check-ipc-args.py` 校验字面量调用键名，防止 mock UI 测试漏检。 / Tauri 2 commands expect camelCase parameter keys by default (Rust `profile_id` maps to `profileId` in `invoke`). CI runs `scripts/check-ipc-args.py` to catch mismatches that mock-based UI tests cannot detect.
