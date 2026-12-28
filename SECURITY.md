# 安全政策 · Security policy

## 支持范围 · Supported versions

Tele-Drive 仍处于早期阶段，安全修复以最新公开源码为准，不承诺旧版本回补或固定响应时限。

Tele-Drive is early-stage software. Security fixes target the latest public source unless stated otherwise; backports to older snapshots and fixed response deadlines are not guaranteed.

| 范围 / Scope | 支持状态 / Support |
| --- | --- |
| `main` 最新源码 / latest `main` source | 尽力修复安全问题 / Best-effort security fixes |
| 最新源码快照 / latest source snapshot (0.1.x) | 尽力提供修复说明 / Best-effort fix guidance |
| 旧标签、历史快照、分支与修改版 / older tags, snapshots, forks and modified builds | 不保证回补；由修改者维护 / No guaranteed backports; maintained by the modifier |

## 私下报告漏洞 · Report a vulnerability privately

请优先在最新源码上确认问题，并使用 GitHub 私密漏洞报告入口：

Please check the latest source and use GitHub private vulnerability reporting:

1. 打开仓库 **Security → Advisories → Report a vulnerability**，或直接访问 <https://github.com/one-ea/Tele-Drive/security/advisories/new>。
2. 如果该入口不可用，可在公开 Issue 中只请求私密联系方式。等维护者确认渠道后再发送细节；不要在公开 Issue、Discussion 或 PR 中披露漏洞细节、利用代码或敏感材料。

1. Open **Security → Advisories → Report a vulnerability** in the repository, or go directly to <https://github.com/one-ea/Tele-Drive/security/advisories/new>.
2. If private reporting is unavailable, open a public issue asking only for a private contact channel. Wait for the maintainer to confirm a channel before sharing details. Never disclose vulnerability details, exploit code or sensitive material in a public issue, discussion or pull request.

### 报告中请包含 · What to include

- 版本、标签或提交号
- Windows 版本与架构、安装版/便携版/CLI/源码构建方式
- 受影响功能与安全边界（例如登录、加密存储、恢复/导入、同步删除、更新校验、WinFsp 挂载、安装器或发布脚本）
- 预期行为、实际行为与影响范围
- 使用虚构数据的最小复现步骤或概念验证
- 如适用，说明是否启用保险库、挂载、同步删除、代理或自签构建

- Version, tag or commit
- Windows version and architecture; installer, portable package, CLI or source build
- Affected feature and security boundary (for example sign-in, encrypted storage, recovery/import, sync deletion, update verification, WinFsp mounting, installer or release scripts)
- Expected behavior, observed behavior and impact
- Minimal reproduction steps or proof of concept using synthetic data
- When relevant, whether the vault, drive mount, sync deletion, proxy or self-signed build was enabled

### 请勿发送 · Do not send

请移除 API 凭据、验证码、登录链接、二维码、口令、密钥、保险库材料、会话文件、账号与聊天标识、个人路径和真实文件内容。不要上传仓库数据库、恢复包、内存转储或原始日志。若敏感材料已经公开，请先撤销受影响的会话或轮换可更换的凭据，再处理公开副本。

Remove API credentials, verification codes, sign-in links, QR codes, passphrases, keys, vault material, session files, account or chat identifiers, personal paths and real file contents. Do not upload repository databases, recovery packages, memory dumps or raw logs. If sensitive material has already been published, revoke affected sessions or rotate replaceable credentials before cleaning up public copies.

## 安全范围 · Scope

**属于本项目范围：** 桌面端、核心库与 CLI；本地仓库与路径规范化；暂存、回收站与版本恢复；客户端加密、保险库与暂存加密；恢复包、内容备份、导入引用与同步删除保护；Ed25519 更新清单验签、下载续传与摘要校验；WinFsp 挂载的路径与权限边界；NSIS 安装、覆盖升级、卸载清理；发布、签名和打包脚本。

**In scope:** desktop app, core library and CLI; local repository and path normalization; staging, recycle bin and version recovery; client-side encryption, vault and staging encryption; recovery packages, content backups, imported references and sync-deletion safeguards; Ed25519 update-manifest verification, resumable downloads and digest checks; WinFsp mount path and privilege boundaries; NSIS install, in-place upgrade and uninstall cleanup; release, signing and packaging scripts.

**不属于本项目处理范围：** Telegram 服务端或账号本身的问题；系统已被攻破、恶意本地管理员或第三方软件注入；上游依赖（TDLib、OpenSSL、zlib、Tauri、WinFsp、WebView2 等）自身的漏洞——请先报告对应上游，若 Tele-Drive 的集成方式扩大了影响也欢迎私下告知；已在文档中说明的限制、自签本地构建产生的正常未信任提示，以及不含敏感信息的普通缺陷或使用问题（请走公开 Issue）。

**Out of scope:** Telegram server or account issues; compromised hosts, malicious local administrators or third-party injection; vulnerabilities in upstream dependencies (TDLib, OpenSSL, zlib, Tauri, WinFsp, WebView2, etc.) — report upstream first, and tell us privately if Tele-Drive integration increases the impact; documented limitations, expected untrusted-publisher warnings from local self-signed builds, and ordinary non-sensitive bugs or support questions (use public issues).

## 协调披露 · Coordinated disclosure

项目目前没有漏洞赏金或固定 SLA，但会尽力确认、评估并修复有效报告。请给维护者合理时间完成调查和发布，在修复可用或双方约定前不要公开披露。若你愿意，可以在修复说明中致谢。

There is currently no bug bounty or fixed SLA, but valid reports are reviewed and fixed on a best-effort basis. Please allow reasonable time for investigation and release, and do not publish details until a fix is available or both sides agree. We are happy to credit reporters in the fix notes if desired.

## 更新与数据 · Updates and data

独立核对更新公钥。恢复包只记录远端引用；重要内容应有独立备份。Windows 二进制签名范围、审批流程与验证方法见[代码签名策略](docs/CODE-SIGNING-POLICY.md)。 / Verify the update signing key through a separate trusted channel. Recovery metadata depends on remote access; maintain an independent content backup. See the [code signing policy](docs/CODE-SIGNING-POLICY.md) for Windows signing scope, approval and verification.
