<p align="center">
  <img src="src-tauri/icons/icon.png" width="92" alt="Tele-Drive drive and paper-plane icon" />
</p>

<h1 align="center">Tele-Drive</h1>

<p align="center"><strong>Telegram files, organized on your Windows desktop.</strong></p>
<p align="center">把 Telegram 文件整理成桌面文件空间</p>

<p align="center">
  <img alt="Version 0.1.17" src="https://img.shields.io/badge/version-0.1.17-214e81?style=flat-square" />
  <img alt="Windows 10/11 x64" src="https://img.shields.io/badge/Windows-10%20%2F%2011%20x64-0078d7?style=flat-square" />
  <a href="https://github.com/one-ea/Tele-Drive/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/one-ea/Tele-Drive/actions/workflows/ci.yml/badge.svg?branch=main" /></a>
  <a href="LICENSE"><img alt="GPL-3.0-only" src="https://img.shields.io/badge/license-GPL--3.0--only-436953?style=flat-square" /></a>
</p>

<p align="center">
  <a href="#简体中文">简体中文</a> · <a href="#english">English</a> ·
  <a href="https://github.com/one-ea/Tele-Drive/wiki">Wiki</a> ·
  <a href="https://github.com/one-ea/Tele-Drive/releases">Releases</a> ·
  <a href="SECURITY.md">Security</a> ·
  <a href="CONTRIBUTING.md">Contributing</a>
</p>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/brand/dark.png" />
    <img src="docs/brand/light.png" alt="Tele-Drive file browser and transfer queue; screenshots use sample data" />
  </picture>
</p>

<a id="简体中文"></a>

## 简体中文

**Tele-Drive 把私有 Telegram 超级群里的文件整理成 Windows 桌面文件空间。** 用论坛话题映射文件夹，在桌面端浏览、上传、下载和预览；需要时可通过 WinFsp 挂载盘符，在资源管理器里编辑本地暂存文件。

项目由 Rust 核心、Tauri 2 和 TypeScript 界面组成。命令行工具与桌面端共享存储、传输、同步和恢复服务，采用 GPL-3.0-only 许可。

### 项目状态

当前公开源码版本为 **0.1.17**。GitHub Releases 只提供源码快照，**目前没有公开安装包或可执行文件**。本地构建所需环境、依赖和步骤见 [Wiki：开发与构建](https://github.com/one-ea/Tele-Drive/wiki/Development)。

公开二进制仍待完成依赖许可核对和受信任的 Windows 代码签名。项目提供的本地自签 Authenticode 只适合已信任证书的机器测试，其他电脑不会自动信任该证书。

### 主要能力

- Telegram 文件浏览、上传、下载、校验和按需预览
- 可恢复的分片传输、任务队列、重试和范围读取
- 本地目录索引、暂存、回收站、版本恢复和文件引用导入
- 单向备份、镜像、双向同步、冲突记录、快照和审计
- 可选客户端加密、保险库和暂存加密
- 可选 WinFsp 盘符挂载，写入先落入本地暂存
- Windows Classic 风格浅色/深色桌面界面，支持简体中文与英文

> **写入盘符只会暂存到本机。** 挂载期间，同一仓库的上传、同步和维护会暂停。卸载盘符后，再从应用上传暂存内容。重要文件请保留独立备份。

### 需要知道的事

- **现在没有公开安装包。** 本仓库提供源码；自编译请从 Wiki 的[构建指南](https://github.com/one-ea/Tele-Drive/wiki/Build-from-Source)开始。
- 桌面版依赖 WebView2 和 Microsoft Visual C++ 2015–2022 Redistributable (x64)。需要挂载盘符时，再从 [WinFsp 官网](https://winfsp.dev/) 单独安装 WinFsp。这些系统依赖不随 Tele-Drive 分发。
- 使用应用需要 Telegram `api_id` / `api_hash`，并由用户登录和创建或绑定私有论坛存储空间。
- 加密、同步删除和挂载都会影响数据或恢复方式。启用前请查看 Wiki 的[风险说明](https://github.com/one-ea/Tele-Drive/wiki/Risk-Warnings)，并保管独立恢复材料和重要文件备份。

### 文档与社区

| 你要做什么 | 从这里开始 |
| --- | --- |
| 看当前有没有可下载版本 | [发布状态与环境要求](#项目状态) |
| 自行构建或运行测试 | Wiki [Build from source](https://github.com/one-ea/Tele-Drive/wiki/Build-from-Source) |
| 排查缺少运行库或常见问题 | Wiki [FAQ](https://github.com/one-ea/Tele-Drive/wiki/FAQ) |
| 理解加密、同步删除或挂载风险 | Wiki [风险提示](https://github.com/one-ea/Tele-Drive/wiki/Risk-Warnings) |
| 了解项目设计 | Wiki [产品范围](https://github.com/one-ea/Tele-Drive/wiki/Product) · [架构](https://github.com/one-ea/Tele-Drive/wiki/Architecture) |
| 提交缺陷或改进 | [Issue 模板](https://github.com/one-ea/Tele-Drive/issues/new/choose) · [贡献指南](CONTRIBUTING.md) |
| 私下报告安全问题 | [安全政策](SECURITY.md) |

## English

**Tele-Drive turns files in a private Telegram supergroup into a Windows desktop file space.** Map forum topics to folders, browse and transfer files in the desktop app, or optionally mount a drive letter through WinFsp to edit locally staged files in Explorer.

The project combines a Rust core, a Tauri 2 desktop shell and a TypeScript interface. The CLI and desktop app share storage, transfer, sync and recovery services. Tele-Drive is licensed under GPL-3.0-only.

### Project status

The latest public source snapshot is **0.1.17**. GitHub Releases contain source archives only; **no installer or executable is currently published**. See the [Wiki development guide](https://github.com/one-ea/Tele-Drive/wiki/Development) for prerequisites and local build steps.

Public binary distribution is pending dependency-license review and trusted Windows code signing. The local self-signed Authenticode workflow is for testing on machines where its certificate is explicitly trusted; other computers will not trust it automatically.

### Features

- Browse, upload, download, verify and preview files stored through Telegram
- Resumable chunked transfers, task queues, retries and bounded range reads
- Local index, staging, recycle bin, version recovery and imported file references
- One-way backup, mirroring, two-way sync, conflict history, snapshots and audits
- Optional client-side encryption, vault and staging encryption
- Optional WinFsp drive mounting with local staging for writes
- Windows Classic-inspired light and dark UI in Simplified Chinese and English

> **Writing to a mounted drive stages files locally.** Uploads, sync and maintenance for that repository pause while the drive is mounted. Unmount before uploading staged files. Keep independent backups of important data.

### Getting started

There is no public binary download yet. To build from source, start with the [Wiki home](https://github.com/one-ea/Tele-Drive/wiki) and [development guide](https://github.com/one-ea/Tele-Drive/wiki/Development). The desktop app requires WebView2 and Microsoft Visual C++ 2015–2022 Redistributable (x64). Drive mounting additionally requires WinFsp, installed separately from the [official site](https://winfsp.dev/). This project does not redistribute these system runtimes.

For first use, configure Telegram `api_id` / `api_hash`, sign in and create or bind a private forum storage space. Before enabling encryption, read the Wiki [risk guide](https://github.com/one-ea/Tele-Drive/wiki/Risk-Warnings) and store recovery material safely.

### Documentation and community

| Goal | Start here |
| --- | --- |
| Understand features and limitations | [Product](https://github.com/one-ea/Tele-Drive/wiki/Product) · [Risk warnings](https://github.com/one-ea/Tele-Drive/wiki/Risk-Warnings) |
| Build, test or self-sign locally | [Development](https://github.com/one-ea/Tele-Drive/wiki/Development) · [Validation](https://github.com/one-ea/Tele-Drive/wiki/Validation) |
| Understand architecture and desktop design | [Architecture](https://github.com/one-ea/Tele-Drive/wiki/Architecture) · [Design](https://github.com/one-ea/Tele-Drive/wiki/Design) |
| Review dependencies and distribution | [Native distribution](https://github.com/one-ea/Tele-Drive/wiki/Native-Distribution) · [Third-party notices](docs/THIRD-PARTY-NOTICES.md) |
| Report a bug or propose an improvement | [Issue templates](https://github.com/one-ea/Tele-Drive/issues/new/choose) · [Contributing](CONTRIBUTING.md) · [Code of conduct](CODE_OF_CONDUCT.md) |
| Report a security issue privately | [Security policy](SECURITY.md) |

Tele-Drive is independent of Telegram and the similarly named Tele2Drive project. It uses the [GPL-3.0-only](LICENSE) license. Third-party notices are maintained in [`docs/THIRD-PARTY-NOTICES.md`](docs/THIRD-PARTY-NOTICES.md).
