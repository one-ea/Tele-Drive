<p align="center"><img src="src-tauri/icons/icon.png" width="96" alt="银灰硬盘与蓝色纸飞机 · Tele-Drive" /></p>
<h1 align="center">Tele-Drive</h1>
<p align="center">在 Windows 上管理 Telegram 里的文件 · Manage your Telegram files on Windows</p>
<p align="center">
  <img alt="Version 0.1.17" src="https://img.shields.io/badge/version-0.1.17-214e81?style=flat-square" />
  <img alt="Windows 10/11 x64" src="https://img.shields.io/badge/Windows-10%20%2F%2011%20x64-0078d7?style=flat-square" />
  <a href="https://github.com/one-ea/Tele-Drive/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/one-ea/Tele-Drive/actions/workflows/ci.yml/badge.svg?branch=main" /></a>
  <a href="LICENSE"><img alt="GPL-3.0-only" src="https://img.shields.io/badge/license-GPL--3.0--only-436953?style=flat-square" /></a>
</p>

**[简体中文](#简体中文) · [English](#english)**　|　[安装](#安装与升级) · [第一次上传](#第一次上传) · [常见问题](#常见问题) · [更新记录](CHANGELOG.md) · [安全报告](SECURITY.md) · [贡献指南](CONTRIBUTING.md) · [行为准则](CODE_OF_CONDUCT.md)

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/brand/dark.png" />
  <img src="docs/brand/light.png" alt="Tele-Drive 文件列表与传输队列 · File browser and transfer queue" />
</picture>

[浅色 / Light](docs/brand/light.png) · [深色 / Dark](docs/brand/dark.png) · 界面截图使用模拟数据 / Screenshots use sample data.

<a id="简体中文"></a>

## 简体中文

Tele-Drive 是一个面向 Windows 10/11 x64 的开源桌面工具，把 Telegram 私密超级群中的文件按目录整理起来。你可以在桌面端上传、下载和预览文件，也可以在资源管理器里挂载一个可写盘符，用熟悉的编辑器修改本地文件。

项目由 Rust 核心、Tauri 2 桌面壳和 TypeScript 界面组成，采用 GPL-3.0-only 许可；支持分离记录本地暂存、远端传输与下载校验，可选客户端加密，并可通过 WinFsp 挂载盘符。

这个项目想解决一个很具体的问题：**复制进度走完了，文件到底存在哪儿？** 因此，Tele-Drive 分开记录本地暂存、远端传输和下载校验。网络中断后，你能看到哪一步失败了，也能从保留的记录继续处理。

> **写入 `T:` 只会保存到本机。** 挂载期间，应用会暂停同一仓库的上传、同步和清理。卸载盘符后，再选择文件执行“上传到空间”。重要文件请另存一份独立备份。

<a id="安装与升级"></a>

### 安装与升级

当前源码版本 **0.1.17**，适用于 Windows 10/11 x64。公开[源码发布](https://github.com/one-ea/Tele-Drive/releases/tag/v0.1.17)可从 GitHub 获取。完成[本地构建](docs/DEVELOPMENT.md#release)后，文件位于 `release/v0.1.17/`。源码包不含安装程序。公开分发二进制前需完成[依赖许可核对](docs/NATIVE-DISTRIBUTION.md)与代码签名。

| 用途 | 文件 | 使用方法 |
| --- | --- | --- |
| 日常使用 | `Tele-Drive_0.1.17_x64-setup.exe` | 双击安装。升级时默认沿用原目录并保留数据。 |
| 免安装试用 | `Tele-Drive_0.1.17_x64-portable.zip` | 完整解压后运行 `Tele-Drive.exe`，保留同目录的 DLL 和子目录。 |
| 脚本与诊断 | `tele-drive-0.1.17-x64-cli.exe` | 在终端运行 `--help`。独立 CLI 不含桌面运行库。 |

桌面版需要 WebView2 和 Microsoft Visual C++ 2015–2022 Redistributable (x64)。安装版可在缺少 WebView2 时下载引导程序；Visual C++ 运行库不再随包分发，应用登录与安装器会在缺少时提醒你从 Microsoft 官网安装。安装版与便携版都附带 TDLib；只有挂载盘符时才需要 WinFsp，本应用不随包分发或自动安装 WinFsp，缺少时设置页与挂载流程会提示你从 <https://winfsp.dev/> 下载安装官方版本。

在发布目录中用 PowerShell 计算安装包摘要，与可信来源的 `SHA256SUMS.txt` 对照：

```powershell
Get-FileHash .\Tele-Drive_0.1.17_x64-setup.exe -Algorithm SHA256
```

应用内更新需要配置清单地址和可信公钥。请通过独立渠道核对公钥。更新清单使用 Ed25519 签名；本地构建可用自签 Authenticode 签名做本机测试（见[开发说明](docs/DEVELOPMENT.md#release)），公开分发仍需受信任证书。

<a id="第一次上传"></a>

### 第一次上传

先用一份不敏感的小文件，例如 `hello.txt`，走通上传和下载。全程可以不挂载盘符。

1. **准备账号。** 用已有 Telegram 账号登录 [my.telegram.org](https://my.telegram.org)，打开 **API development tools**，按[官方说明](https://core.telegram.org/api/obtaining_api_id)创建应用，取得同一应用的 `api_id` 和 `api_hash`。只在自己的设备上填写凭据。
2. **登录。** 打开 **设置 → 连接与空间 → 登录 Telegram**，填写应用凭据。桌面发布版通常可留空 TDLib 路径。首次使用时自设本机会话数据库口令，重启后用相同口令恢复会话。选择手机 Telegram 扫码或手机号验证，按提示完成两步验证。
3. **建立目录。** 选择 **新建存储空间**，确认创建私密超级群。再选 **新建目录话题**，例如 `Documents`。已有空间时先刷新索引，避免重复创建。
4. **上传。** 关闭设置，从左上角的空间菜单切换到远端空间，打开 `Documents`。看到 **上传到当前目录** 后选择文件，等右侧的**远端任务**显示完成。如果按钮写着“加入上传任务”，你还在本地视图。
5. **验证。** 打开远端文件右侧的 **… → 下载到…**，选择另一个目录。应用会校验下载内容。保留原件，打开下载副本确认能正常使用。

### 文件怎样保存

| 操作 | 文件去向 | 何时可以继续 |
| --- | --- | --- |
| 在资源管理器中保存 | 写入本地暂存，关闭文件后可进入待上传状态 | 在 **设置 → 外观与挂载** 卸载盘符，回到本地文件列表，选 **… → 上传到空间**。所在目录需要绑定话题。 |
| 向远端目录上传 | 启用保险库时先在本机加密；大文件分片发送到对应话题，记录各片回执并发布清单 | 在传输队列核对远端结果。失败时保留源文件与暂存，查看原因后重试。 |
| 预览或下载 | 视频跳转按需读取相关分片，复用已校验的缓存；完整下载会核对文件摘要 | 预览只能证明已读取的部分可用。定期下载重要文件，验证能否完整恢复。 |

还可以配置单向备份、镜像或双向同步，查看冲突和同步历史，导入收藏夹、群组和频道的文件引用，或通过快照和恢复包迁移索引。启用同步删除前，请先阅读[风险提示](docs/RISK-WARNINGS.md)。

<a id="常见问题"></a>

### 常见问题

**为什么便携版也占用系统盘？** 两个桌面版本默认都把仓库放在 `%APPDATA%\com.teledrive.desktop\repository`。下载缓存、待上传文件和回收站都会占空间。先用设置中的维护功能清理，避免手动删除 `staging/`。普通卸载保留仓库；勾选删除应用数据前请备份未上传内容。你自行安装的系统级 WinFsp 会保留。

**系统提示缺少 Visual C++ 运行库怎么办？** Tele-Drive 不再随包分发 `msvcp140.dll` 等微软运行库，TDLib 登录需要本机已安装 Microsoft Visual C++ 2015–2022 Redistributable (x64)。请从 Microsoft 官方下载安装后重新尝试登录；应用登录窗口会显示该提醒。

**系统提示缺少 WinFsp 怎么办？** 挂载盘符需要 WinFsp，但本应用不再随包分发或自动安装它。请从官方下载页 <https://winfsp.dev/> 安装 WinFsp（源码：<https://github.com/winfsp/winfsp>），安装完成后回到 Tele-Drive 再点击“挂载存储盘”。不上传、下载、预览等其他功能不需要 WinFsp。

**重启为什么还要输口令？** 应用不会把本机会话口令写入设置。它、Telegram 两步验证密码和文件保险库口令分别保护会话、账号和文件。需要文件加密时，请在首次上传前启用 **设置 → 缓存与加密 → 加密存储**，并单独保管恢复材料。

**上传变慢或中断怎么办？** 先看队列中的失败原因，再检查网络和代理。遇到 Telegram 限流请按提示等待。传输速度取决于网络、服务端限制和本机读写速度。

**有恢复包就能找回全部文件吗？** 恢复包记录文件位置和摘要，恢复依赖账号仍能读取原消息。消息删除、账号受限或权限丢失都可能影响取回。请另做内容备份并检查覆盖范围，特别留意仅在远端存在的文件。

### 参与开发

项目使用 Rust 核心与 CLI、Tauri 2 和 TypeScript。参见[贡献指南](CONTRIBUTING.md)和下方[项目文档](#project-docs)。欢迎报告复现步骤、改进翻译，或补充安装和恢复测试。

### 致谢与许可

感谢 **Tele2Drive** 和探索 Telegram 文件存储的开发者，分享了分片、挂载与恢复的实际经验。Tele-Drive 独立开发，与 Tele2Drive 和 Telegram 均无官方隶属关系。也感谢每一位愿意中断传输、重启应用，再把文件下载回来逐字节核对的测试者。

项目采用 [GPL-3.0-only](LICENSE)。第三方组件各自的版权和许可见[第三方声明](docs/THIRD-PARTY-NOTICES.md)。

---

<a id="english"></a>

## English

Tele-Drive is an open-source Windows 10/11 x64 desktop app that organizes files in a private Telegram supergroup, using forum topics as folders. Browse, preview and transfer files in the Windows app, or mount a writable drive to edit local files in Explorer.

It is built with a Rust core, a Tauri 2 desktop shell and a TypeScript interface under GPL-3.0-only. It tracks local staging, remote transfers and download verification separately, supports optional client-side encryption, and can mount a drive letter through WinFsp.

The question behind the project is simple: **when the copy dialog closes, where is the file?** Tele-Drive tracks local writes, remote transfers and download verification separately so you can tell what survived an interruption.

> **Saving to `T:` stages a local copy.** While mounted, the drive holds the repository lock. Unmount it before uploading, syncing or running maintenance. Keep an independent backup of important files.

### Install and upgrade

Version **0.1.17** targets Windows 10/11 x64. Download the public source snapshot from the [v0.1.17 release](https://github.com/one-ea/Tele-Drive/releases/tag/v0.1.17). The [packaging process](docs/DEVELOPMENT.md#release) creates the following files in `release/v0.1.17/` locally. Source archives exclude binaries. Binary distribution remains pending [dependency license review](docs/NATIVE-DISTRIBUTION.md) and code signing. See the [changelog](CHANGELOG.md) and [security policy](SECURITY.md).

| Choose | File | How to run it |
| --- | --- | --- |
| Installer | `Tele-Drive_0.1.17_x64-setup.exe` | Run setup. Upgrades default to the existing folder and preserve your data. |
| Portable | `Tele-Drive_0.1.17_x64-portable.zip` | Extract the entire archive and launch `Tele-Drive.exe`. Keep the DLLs and subfolders together. |
| Command line | `tele-drive-0.1.17-x64-cli.exe` | Run with `--help`. The standalone CLI excludes the desktop runtime bundle. |

Both desktop packages include TDLib and require WebView2 and Microsoft Visual C++ 2015–2022 Redistributable (x64). Setup can download the WebView2 bootstrapper if needed. The Visual C++ runtime is no longer bundled; the app, installer and portable README remind you to install it from Microsoft when missing. Only drive mounting requires WinFsp. Tele-Drive no longer bundles or installs WinFsp automatically; Settings and the mount flow point you to the official download page at <https://winfsp.dev/> when it is missing.

Run `Get-FileHash .\Tele-Drive_0.1.17_x64-setup.exe -Algorithm SHA256` in PowerShell and compare the result with a trusted `SHA256SUMS.txt`. In-app updates require a manifest location and a public key you verified independently. The manifest carries an Ed25519 signature. Local builds can use a self-signed Authenticode signature for testing on one machine (see the [development guide](docs/DEVELOPMENT.md#release)); public distribution still requires a trusted certificate.

### Upload and verify your first file

Use a small, non-sensitive file such as `hello.txt`. You can complete this walkthrough without mounting a drive.

1. Sign in to [my.telegram.org](https://my.telegram.org) with an existing account. Open **API development tools** and follow [Telegram’s instructions](https://core.telegram.org/api/obtaining_api_id) to obtain `api_id` and `api_hash` for the same application. Keep these credentials private.
2. Open **Settings → Connection & spaces → Sign in to Telegram**. Enter your API credentials. The packaged app normally detects TDLib. Choose a local session passphrase and keep it for future launches. Scan the QR code with Telegram on your phone or use phone verification. Complete two-step verification if prompted.
3. Select **New storage space** to create a private supergroup, then **New folder topic** to add `Documents`. If you already have a space, refresh the index first.
4. Close Settings. Use the space menu at the top left to enter the remote space, open `Documents`, click **Upload here** and select the file. **Queue upload** indicates the local view. Wait for the remote job to finish.
5. Open **… → Download to…** on the remote file and choose a different folder. The app checks the download digest. Open the downloaded copy before removing any original.

### Where your files go

| Action | What happens | What to check |
| --- | --- | --- |
| Save through Explorer | Windows writes to local staging. | Close the file, unmount under **Settings → Appearance & mount**, then choose **… → Upload to space** in the local list. The folder needs a topic mapping. |
| Upload to a remote folder | With encryption enabled, the client encrypts content locally. Large files travel in parts, followed by a manifest once each part has a receipt. | Check the remote job. Keep the source and staging files if you need to retry. |
| Preview or download | Video seeking fetches the required parts and reuses verified cache entries. Full downloads check the file digest. | Previewing a clip only checks the parts you read. Test a full restore periodically. |

Tele-Drive also supports scheduled backup, mirroring, two-way sync, conflict history, file references from Saved Messages, groups and channels, and index migration through snapshots and recovery packages. Review the [risk guide](docs/RISK-WARNINGS.md) before enabling synchronized deletions.

### FAQ

**Why does the portable app use system disk space?** Both desktop packages default to `%APPDATA%\com.teledrive.desktop\repository`. Cache, pending uploads and the recycle bin take space. Use maintenance in Settings and leave `staging/` intact. Uninstall keeps the repository by default. Back up pending work before opting to delete app data. A system-wide WinFsp installation that you installed yourself stays installed.

**What if the app says the Visual C++ runtime is missing?** Tele-Drive no longer bundles Microsoft runtime DLLs such as `msvcp140.dll`. TDLib sign-in needs Microsoft Visual C++ 2015–2022 Redistributable (x64) installed on the machine. Install it from Microsoft, then retry sign-in; the login window shows the reminder.

**What if the app says WinFsp is missing?** Drive-letter mounting requires WinFsp, which Tele-Drive no longer bundles or installs automatically. Install WinFsp from the official download page at <https://winfsp.dev/> (source: <https://github.com/winfsp/winfsp>), then return to Tele-Drive and click “Mount drive” again. Uploads, downloads, previews and other desktop features do not need WinFsp.

**Why enter a passphrase again?** The app keeps the local session passphrase out of settings. It protects the session database. Telegram two-step verification protects your account, and the vault protects file contents. Enable **Encrypted storage** before uploading sensitive files and store recovery material separately.

**What if transfers slow down or stop?** Read the queue message, check your network and proxy, and respect any Telegram retry delay. Throughput varies with the connection, service limits and local disk speed.

**Can a recovery package restore everything?** It records remote references and digests. Deleted messages, account restrictions or lost permissions may prevent retrieval. Keep a separate content backup and check its coverage for remote-only files.

### Contributing and credits

The Rust core and CLI share services with a Tauri 2 desktop app and TypeScript interface. See [Contributing](CONTRIBUTING.md#english) for setup, tests and safe bug reports.

Thanks to **Tele2Drive** and fellow developers for sharing their experience with Telegram storage, and to everyone who interrupts a transfer, restarts the app and checks the recovered bytes. Tele-Drive is independent of Telegram and Tele2Drive. The project uses [GPL-3.0-only](LICENSE). See [third-party notices](docs/THIRD-PARTY-NOTICES.md) for component licenses.

---

<a id="project-docs"></a>
## 项目文档 · Project documentation

| 主题 / Topic | 文档 / Guides (中文) |
| --- | --- |
| 设计与实现 / Design | [产品范围](docs/PRODUCT.md) · [架构](docs/ARCHITECTURE.md) · [界面规范](docs/DESIGN.md) · [品牌资源](docs/brand/) |
| 开发 / Development | [构建与命令](docs/DEVELOPMENT.md) · [路线图](docs/ROADMAP.md) · [多语言](docs/I18N.md) · [原生依赖与分发限制](docs/NATIVE-DISTRIBUTION.md) |
| 验收 / Verification | [测试范围与复核步骤](docs/VALIDATION.md) · [风险提示](docs/RISK-WARNINGS.md) · [参考资料](docs/REFERENCES.md) |
| 社区 / Community | [贡献指南](CONTRIBUTING.md) · [行为准则](CODE_OF_CONDUCT.md) · [安全政策](SECURITY.md) · [问题模板](.github/ISSUE_TEMPLATE/) |

**验证范围 / Test scope:** 0.1.17 本地测试：Rust 238 通过、6 忽略，UI 6 通过。干净系统首次安装、长期调度、限流和账号恢复仍需验证。 / Local results: 238 Rust tests passed, 6 ignored; 6 UI tests passed. Clean-machine setup, long-running schedules, rate limits and account recovery still need testing.

感谢 / Thanks to Telegram, TDLib, Tauri, Rust, SQLite, OpenSSL, zlib, Playwright and the open-source community.

[WinFsp - Windows File System Proxy, Copyright (C) Bill Zissimopoulos](https://github.com/winfsp/winfsp)
