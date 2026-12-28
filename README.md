<p align="center">
  <img src="src-tauri/icons/icon.png" width="92" alt="Tele-Drive drive and paper-plane icon" />
</p>

<h1 align="center">Tele-Drive</h1>
<p align="center"><strong>Telegram files, organized on your Windows desktop.</strong></p>

<p align="center">
  <img alt="Version 0.1.19" src="https://img.shields.io/badge/version-0.1.19-214e81?style=flat-square" />
  <img alt="Windows 10/11 x64" src="https://img.shields.io/badge/Windows-10%20%2F%2011%20x64-0078d7?style=flat-square" />
  <a href="https://github.com/one-ea/Tele-Drive/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/one-ea/Tele-Drive/actions/workflows/ci.yml/badge.svg?branch=main" /></a>
  <a href="LICENSE"><img alt="GPL-3.0-only" src="https://img.shields.io/badge/license-GPL--3.0--only-436953?style=flat-square" /></a>
</p>

<p align="center">
  <strong>English</strong> · <a href="README.zh-CN.md">简体中文</a> ·
  <a href="CONTRIBUTING.md">Contributing</a>
</p>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/brand/dark.png" />
    <img src="docs/brand/light.png" alt="Tele-Drive file browser and transfer queue; screenshots use sample data" />
  </picture>
</p>
<p align="center">Screenshots use sample data.</p>

## What it is

**Tele-Drive turns files in a private Telegram supergroup into a Windows desktop file space.** Forum topics map to folders. Browse, upload, download and preview files in the desktop app, or optionally mount a drive letter through WinFsp and edit locally staged files in Explorer.

The project combines a Rust core, a Tauri 2 desktop shell and a TypeScript interface. The CLI and desktop app share storage, transfer, sync and recovery services. Tele-Drive is licensed under GPL-3.0-only.

## Features

- Telegram file browsing, upload, download, verification and on-demand preview
- Resumable chunk transfers, task queue, retries and bounded range reads
- Local index, staging, recycle bin, version recovery and imported file references
- One-way backup, mirroring, two-way sync, conflict history, snapshots and audits
- Optional client-side encryption, vault and staging encryption
- Optional WinFsp drive mounting; writes stay local until explicitly uploaded
- Windows Classic-inspired light and dark desktop UI in Simplified Chinese and English

> **Mounted-drive writes are local staging.** Uploads, sync and maintenance for that repository pause while the drive is mounted. Unmount before uploading staged files. Keep independent backups of important data.

## Release status

The current development version is **0.1.19 Beta**. Check [GitHub Releases](https://github.com/one-ea/Tele-Drive/releases) for available downloads and updates. The desktop app no longer checks for updates. Use isolated test data and keep independent backups. Self-signed builds may show an unknown publisher warning. Do not install a test certificate as a trusted root. Windows release binaries are code signed through the [SignPath Foundation](https://signpath.org/) open source code signing program (application in progress; see the [code signing policy](docs/CODE-SIGNING-POLICY.md)).

## Requirements

- Windows 10/11 x64, WebView2 and Microsoft Visual C++ 2015–2022 Redistributable (x64) for the desktop app
- Telegram `api_id` / `api_hash` and a Telegram account you control
- WinFsp installed separately from <https://winfsp.dev/> only when using drive-letter mounting

Tele-Drive does not bundle the Visual C++ runtime or WinFsp. WinFsp is Copyright (C) Bill Zissimopoulos (<https://github.com/winfsp/winfsp>), licensed under GPLv3 with the WinFsp FLOSS exception. See [FAQ](https://github.com/one-ea/Tele-Drive/wiki/FAQ) for missing-runtime and storage questions. Read [Risk warnings](https://github.com/one-ea/Tele-Drive/wiki/Risk-Warnings) before enabling encryption, sync deletion or mounting.

## Quick start

1. Configure Telegram `api_id` / `api_hash` and sign in.
2. Create or bind a private forum storage space, then upload and verify a file.
3. Enable encrypted storage before uploading sensitive content, and store recovery material separately.
4. Install WinFsp only if you need a drive letter. Unmount before uploading locally staged writes.

For a local desktop build, follow [Build from source](https://github.com/one-ea/Tele-Drive/wiki/Build-from-Source). For development commands and packaging, use the [Development reference](https://github.com/one-ea/Tele-Drive/wiki/Development).

## Documentation

- [Wiki home](https://github.com/one-ea/Tele-Drive/wiki): documentation index in English and Simplified Chinese
- [Build from source](https://github.com/one-ea/Tele-Drive/wiki/Build-from-Source) · [FAQ](https://github.com/one-ea/Tele-Drive/wiki/FAQ)
- [Product](https://github.com/one-ea/Tele-Drive/wiki/Product) · [Architecture](https://github.com/one-ea/Tele-Drive/wiki/Architecture) · [Risk warnings](https://github.com/one-ea/Tele-Drive/wiki/Risk-Warnings)
- [Native distribution](https://github.com/one-ea/Tele-Drive/wiki/Native-Distribution) · [Validation](https://github.com/one-ea/Tele-Drive/wiki/Validation) · [Roadmap](https://github.com/one-ea/Tele-Drive/wiki/Roadmap)
- [Third-party notices](docs/THIRD-PARTY-NOTICES.md) · [Changelog](CHANGELOG.md)

## Community

- Report a bug or suggest a feature through the [issue forms](https://github.com/one-ea/Tele-Drive/issues/new/choose).
- Read [Contributing](CONTRIBUTING.md) before sending changes.
- Report security issues privately using [GitHub Security Advisories](https://github.com/one-ea/Tele-Drive/security/advisories/new).

Tele-Drive is independent of Telegram and the similarly named Tele2Drive project. Third-party components remain under their own licenses. Release packages bundle `LICENSE` and the full [third-party notices](docs/THIRD-PARTY-NOTICES.md), covering bundled native DLLs, Rust crates, frontend packages and the winfsp-rs LGPL-3.0-only static-linked bindings; standalone CLI downloads include a `licenses/` folder and a `-cli-with-licenses.zip` companion archive.
