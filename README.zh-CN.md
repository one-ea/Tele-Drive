<p align="center">
  <img src="src-tauri/icons/icon.png" width="92" alt="Tele-Drive 硬盘与纸飞机图标" />
</p>

<h1 align="center">Tele-Drive</h1>
<p align="center"><strong>把 Telegram 文件整理成 Windows 桌面文件空间。</strong></p>

<p align="center">
  <img alt="版本 0.1.19" src="https://img.shields.io/badge/version-0.1.19-214e81?style=flat-square" />
  <img alt="Windows 10/11 x64" src="https://img.shields.io/badge/Windows-10%20%2F%2011%20x64-0078d7?style=flat-square" />
  <a href="https://github.com/one-ea/Tele-Drive/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/one-ea/Tele-Drive/actions/workflows/ci.yml/badge.svg?branch=main" /></a>
  <a href="LICENSE"><img alt="GPL-3.0-only" src="https://img.shields.io/badge/license-GPL--3.0--only-436953?style=flat-square" /></a>
</p>

<p align="center">
  <a href="README.md">English</a> · <strong>简体中文</strong> ·
  <a href="CONTRIBUTING.md">贡献指南</a>
</p>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/brand/dark.png" />
    <img src="docs/brand/light.png" alt="Tele-Drive 文件浏览器与传输队列，截图使用模拟数据" />
  </picture>
</p>
<p align="center">界面截图使用模拟数据。</p>

## 项目简介

**Tele-Drive 把私有 Telegram 超级群里的文件整理成 Windows 桌面文件空间。** 论坛话题映射为文件夹；你可以在桌面端浏览、上传、下载和预览，也可以选择挂载 WinFsp 盘符，在资源管理器中编辑本地暂存文件。

项目由 Rust 核心、Tauri 2 桌面壳和 TypeScript 界面组成。CLI 与桌面端共享存储、传输、同步和恢复服务，采用 GPL-3.0-only 许可。

## 主要功能

- 浏览 Telegram 文件、上传下载、校验与按需预览
- 可恢复的分片传输、任务队列、重试和范围读取
- 本地索引、暂存、回收站、版本恢复和文件引用导入
- 单向备份、镜像、双向同步、冲突历史、快照与审计
- 可选客户端加密、保险库和暂存加密
- 可选 WinFsp 盘符挂载；写入先保存到本地，确认后再上传
- Windows Classic 风格浅色与深色界面，支持简体中文和英文

> **挂载盘符写入的是本地暂存。** 挂载期间，同一仓库的上传、同步和维护会暂停。上传暂存文件前先卸载盘符。重要数据请保留独立备份。

## 发布状态

当前开发版本为 **0.1.19 Beta**。请以 [GitHub Releases](https://github.com/one-ea/Tele-Drive/releases) 中实际列出的附件为准。桌面端不再自动检查更新。测试版本请使用独立数据并备份重要文件。自签版本可能显示未知发布者，请勿将测试证书导入受信任根证书库。Windows 发布二进制通过 [SignPath Foundation](https://signpath.org/) 开源代码签名计划进行代码签名（申请中，详见[代码签名策略](docs/CODE-SIGNING-POLICY.md)）。

## 运行要求

- 桌面端需要 Windows 10/11 x64、WebView2 和 Microsoft Visual C++ 2015–2022 Redistributable (x64)
- 需要自行准备 Telegram `api_id` / `api_hash` 和可登录的 Telegram 账号
- 只有使用盘符挂载时才需要从 <https://winfsp.dev/> 单独安装 WinFsp

本项目不随包分发 VC++ 运行库或 WinFsp。WinFsp - Windows File System Proxy，Copyright (C) Bill Zissimopoulos（<https://github.com/winfsp/winfsp>），采用 GPLv3 及 WinFsp FLOSS 例外许可。缺少依赖时的处理方式见 [Wiki 常见问题](https://github.com/one-ea/Tele-Drive/wiki/FAQ)。启用加密、同步删除或挂载前，请阅读 [风险提示](https://github.com/one-ea/Tele-Drive/wiki/Risk-Warnings)。

## 快速开始

1. 配置 Telegram `api_id` / `api_hash` 并登录。
2. 创建或绑定私有论坛存储空间，上传一个文件并检查校验结果。
3. 上传敏感内容前先启用加密存储，并单独保管恢复材料。
4. 需要盘符时再安装 WinFsp；上传本地暂存文件前卸载盘符。

要构建桌面版，请从 Wiki 的[源码构建指南](https://github.com/one-ea/Tele-Drive/wiki/Build-from-Source)开始；命令、依赖和打包说明见[开发参考](https://github.com/one-ea/Tele-Drive/wiki/Development)。

## 项目文档

- [Wiki 首页](https://github.com/one-ea/Tele-Drive/wiki/首页)：中英文文档入口
- [源码构建](https://github.com/one-ea/Tele-Drive/wiki/Build-from-Source) · [常见问题](https://github.com/one-ea/Tele-Drive/wiki/FAQ)
- [产品范围](https://github.com/one-ea/Tele-Drive/wiki/Product) · [架构](https://github.com/one-ea/Tele-Drive/wiki/Architecture) · [风险提示](https://github.com/one-ea/Tele-Drive/wiki/Risk-Warnings)
- [原生依赖与分发](https://github.com/one-ea/Tele-Drive/wiki/Native-Distribution) · [验证范围](https://github.com/one-ea/Tele-Drive/wiki/Validation) · [路线图](https://github.com/one-ea/Tele-Drive/wiki/Roadmap)
- [第三方声明](docs/THIRD-PARTY-NOTICES.md) · [更新记录](CHANGELOG.md)

## 参与项目

- 通过 [Issue 模板](https://github.com/one-ea/Tele-Drive/issues/new/choose) 报告缺陷或提出建议。
- 提交改动前请阅读[贡献指南](CONTRIBUTING.md)。
- 安全问题请使用 [GitHub 私密安全报告](https://github.com/one-ea/Tele-Drive/security/advisories/new)。

Tele-Drive 与 Telegram 及同名相近的 Tele2Drive 项目相互独立。第三方组件沿用各自许可。发布包随附 `LICENSE` 与完整的[第三方声明](docs/THIRD-PARTY-NOTICES.md)，覆盖随包原生 DLL、Rust crate、前端包及 winfsp-rs（LGPL-3.0-only）静态链接组件；独立 CLI 下载同时附带 `licenses/` 目录与 `-cli-with-licenses.zip` 配套压缩包。
