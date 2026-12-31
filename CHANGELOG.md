# 更新记录 · Changelog

以下为本地版本里程碑，公开下载以实际发布的附件为准。 / These milestones describe local builds. Only published release assets are public downloads.

## 未发布 / Unreleased

- **桌面端原群接管执行**：账号迁移面板新增“原群接管”动作，选择旧仓库的 `space.json` 回执后以当前登录账号只读校验旧群管理员/话题权限，并把当前仓库空间回执绑定到旧群同一操作 ID 并同步目录绑定（不修改源回执、不复制或删除任何消息）；新增 Tauri 命令 `space_takeover` 与源回执格式/路径边界校验。 / Added a desktop same-group takeover action in the account-migration panel: pick the old repository `space.json` receipt to verify administrator/topic rights read-only with the current account, bind this repository's space receipt to the same group operation ID and sync directory bindings (source receipt unchanged; no messages copied or deleted); added the `space_takeover` Tauri command with source-receipt format and path-boundary validation.
- **文件页网格视图**：替换原先“网格视图尚未实现”的占位提示，文件页工具栏的列表/网格切换现在会真正把文件区切换为卡片网格（同一套表格行渲染，保留选择、全选、操作菜单、DOM 搜索过滤、定位高亮与本地分页）；偏好保存到 `UiSettings.file_view`（旧设置文件缺省回退列表视图）。 / Replaced the placeholder "grid view not implemented" notice with a real card grid toggle on the Files page using the same table-row markup (selection, select-all, action menus, DOM search filtering, locate highlighting and local pagination all keep working); the preference persists in `UiSettings.file_view` with a legacy default of list view.
- **桌面端支持加密迁移包导出与执行**：恢复与版本页的账号迁移面板新增“导出加密迁移包”选项，使用当前仓库保险库主密钥加密文件载荷并写出 `migration.json`；目标端在解锁同一保险库密钥材料后可直接把加密 `download_reupload` 迁移包加入桌面队列执行（与未加密包共用断点续传与目标账号一致性校验，未解锁保险库会拒绝入队并提示先解锁）。同时修复了桌面迁移在目标仓库启用加密时上传加密密钥解析路径，CLI 加密迁移命令行为保持兼容。 / Added encrypted migration bundle export and desktop execution: the account-migration panel can export file payloads encrypted with the current vault master key, and the target desktop app can queue an encrypted download/re-upload bundle after unlocking the same vault key material (sharing resumable journaling and target-account guards; queueing is rejected while the vault is locked). Also fixed target upload-encryption key resolution for desktop migration on encrypted repositories; CLI encrypted migration commands remain compatible.

## 0.1.20 Beta — 2026-12-30

- 重构侧边导航为真实主页面路由（文件、传输任务、回收站、同步与导入、设置），替换不可用的占位入口；顶栏保留侧边快速队列抽屉。 / Rebuilt the sidebar around real main-area pages (Files, Tasks, Trash, Sync & imports, Settings), replacing placeholder links, while keeping the quick transfer drawer in the topbar.
- 新增全屏“传输任务”页：统一展示远端 Telegram 任务与本地任务，支持按状态/来源筛选、本地任务分页、启动/暂停/继续/重试/重新入队/取消和重试全部失败任务；后台按批次执行并释放仓库锁，不阻塞界面查询；中断后未继续的任务明确显示为“已中断，可继续”。 / Added a full-screen Tasks page unifying remote Telegram and local tasks with status/source filters, local pagination, start/pause/resume/retry/requeue/cancel and retry-failed actions; background workers run in bounded batches so UI queries stay responsive, and interrupted uploads are labeled resumable.
- 新增全屏“回收站”页：支持恢复原路径、恢复到指定路径、单项永久删除和清空（带风险确认），与设置中的回收站弹窗同步。 / Added a full-screen Trash page with restore, restore-to-path, permanent single-item delete and empty-all (with risk confirmation), synchronized with the Settings trash dialog.
- 新增全屏“同步中心”（M3）：执行同步前必须先生成并查看计划（上传/下载/删远端/删本地/冲突/跳过计数与明细），镜像/双向与含删除计划执行前风险确认，触发大批量删除阈值时需二次确认并显式传递强制标志；已收敛配置显示空计划；新预览自动取消旧未执行计划，避免遗留孤儿计划记录。 / Added the full-screen Sync Center (M3): execution requires viewing a generated plan first (upload/download/remote-delete/local-delete/conflict/skip counts and details), mirror/two-way and deletion plans require risk confirmation, bulk-deletion thresholds require a second acknowledgement before forcing execution, converged profiles show an empty plan, and a new preview supersedes older unexecuted plans instead of leaving orphan planned runs.
- 新增冲突中心：列出当前计划中的待处理冲突，展示本地/远端版本的时间、大小（远端未记录大小时显示 —）、SHA-256、来源与触发策略；支持保留本地、保留远端（本地副本先移入 sync-trash）、保留两份三种处理并持久化选择，执行时复用已验证的上传/下载/保留双方路径；保留两份与按选择解决都会写入冲突历史（含冲突副本路径），再次同步已收敛后计划为空。 / Added the Conflict Center: pending conflicts from the current plan show local/remote time, size (— when remote size is not recorded), SHA-256, source and policy, with persisted keep-local, keep-remote (local copy moved to sync-trash first) and keep-both choices executed through the verified upload/download/keep-both paths; keep-both and chosen resolutions are recorded in conflict history including the conflict copy path, and a converged re-sync plans zero actions.
- 同步配置入口迁移至同步中心页并保留“导入与快照设置”入口；设置中的“立即同步”也先跳转到计划预览，不再绕过计划直接执行。 / Moved sync profiles into the Sync Center page while keeping an Imports & snapshot settings entry; the Settings “Run now” action also opens the plan preview instead of bypassing it.
- 新增全屏“最近文件”与全局搜索结果页（M4）：侧边栏新增“最近文件”主页面，持久化记录打开/预览/下载行为（新表 `recent_files`，schema v18，上限 500 条，自动隐藏已不存在的文件），支持分页与黄色确认清空；顶栏输入保留原文件页即时搜索，按 Enter（或文件页“在全局搜索页打开”按钮）进入全局搜索结果页，支持范围下拉（全部/本地文件/远端索引/导入引用）、各来源计数、分页、“定位目录”（本地切到所在目录并高亮、远端切到对应空间目录）和“操作”（复用原文件操作菜单）；远端结果按最新版本去重，通配符按字面量转义。 / Added full-screen Recent Files and Global Search pages (M4): persistent recent-activity tracking for open/preview/download (`recent_files`, schema v18, capped at 500 rows, hides missing files) with pagination and confirmed clear; topbar Enter opens the global search page with a scope dropdown (all/local/remote/imported), per-source counts, pagination, locate-to-folder (local directory highlight and remote space folder) and file actions. Remote matches deduplicate to the latest version and LIKE wildcards are escaped.
- 新增全屏“恢复与版本”页（M5）：文件操作菜单新增“版本时间线”，也可输入任意虚拟路径查询，展示远端历史版本（版本号、消息引用、多片/加密标记、SHA-256，支持下载指定历史版本与定位目录）、回收站中的本地旧版本（删除时间、大小、SHA-256，支持恢复原路径或新路径）以及当前暂存草稿状态；新增核心 `remote_versions_for_path` 并让 `remote_download_start` 支持可选 `version` 参数（复用原下载队列和摘要校验）。同一页面的恢复中心整合恢复包导出/检查/恢复入队，以及独立内容备份的覆盖检查、导出、校验和恢复到本仓库（前端首次接入 `content_backup_verify` 与 `content_backup_restore`，内联展示不一致/缺失清单与恢复统计；明确说明相同跳过、冲突拒绝不覆盖），并内联展示最近备份审计记录。 / Added a full-screen Recovery & Versions page (M5): file Actions now link to a version timeline showing retained remote versions (download a specific version via the existing verified download queue, or locate its folder), local recycle-bin versions (restore original or copy) and staged draft state. The Recovery Center section unifies recovery-package export/inspect/queue-restore with content-backup coverage/export/verify/restore (`content_backup_verify` and `content_backup_restore` now wired into the UI with inline mismatch/missing lists and restore counts) and recent backup audit runs.
- **修复真实 IPC 参数键名错误**：Tauri 2 默认命令参数宏要求 camelCase 键名，修正了此前前端对 `sync_plan`、`sync_run_start`、`sync_runs`、`sync_run_entries`、新增的 `sync_conflict_resolve` 以及原有 `imported_relink` 误传 snake_case 导致的真实桌面端运行失败（此前 mock UI 测试未能发现）；新增纯标准库脚本 `scripts/check-ipc-args.py` 静态比对全部 `invoke` 调用与 Rust 命令签名并纳入 CI 与贡献指南。 / Fixed real desktop IPC argument key bugs where snake_case keys were sent to Tauri 2's default camelCase commands (`sync_plan`, `sync_run_start`, `sync_runs`, `sync_run_entries`, `sync_conflict_resolve` and existing `imported_relink`) — previously hidden by mocked IPC tests. Added `scripts/check-ipc-args.py` to verify literal `invoke` keys against Rust signatures and wired it into CI and `CONTRIBUTING.md`.
- **实验性账号迁移桌面闭环**：在“恢复与版本”页新增账号迁移面板，支持生成迁移策略计划（优先接管/服务端复制/下载重传并登记任务）、源端导出未加密迁移包目录（`migration_bundle_export`）、目标端选择未加密 `download_reupload` 迁移包并经目标空间账号一致性校验后入队执行（新 `migration_run_start` 与队列 `"migration"` 任务类型、`desktop::run_migration`），断点重传复用已验证记录、不删除源数据；提供任务进度和逐项明细查看；同群接管与服务端复制执行器和加密迁移包仍走 CLI。 / Added an experimental account-migration panel on the Recovery & Versions page: plan generation, source-side unencrypted bundle export, and target-side unencrypted `download_reupload` execution via a new `migration_run_start` command and queue `"migration"` kind guarded by target-space account identity, plus job progress and per-item detail views. Takeover/server-copy executors and encrypted bundles remain CLI-only.
- **应用内第三方许可声明查看器**：设置 → 诊断新增“第三方许可声明”入口，通过内嵌 `third_party_notices` 命令展示完整 `THIRD-PARTY-NOTICES.md` 全文并支持按组件名/许可证关键词过滤（带缓存）。 / Added an in-app Third-Party Licenses viewer under Settings → Diagnostics backed by an embedded `third_party_notices` command with keyword filtering.
- **修复本地 NSIS 模板编译**：自定义 `src-tauri/nsis/installer.nsi` 补充 `!include "Win\RestartManager.nsh"`，兼容当前 Tauri bundler `process.nsh` 中使用的 `RestartManager_*` 宏；本地未签名 `package-release.ps1` 打包已重新完整构建通过并完成安装/升级/卸载实测。 / Fixed the custom NSIS template by including `Win\RestartManager.nsh` required by the current Tauri bundler `process.nsh` macros; full unsigned `package-release.ps1` build and isolated install/upgrade/uninstall lifecycle re-verified.

## 0.1.19 Beta — 2026-12-22

- 默认窗口缩小至 1024 × 620 并居中，小窗口可展开传输队列。 / The app opens centered at 1024 × 620 with an expandable transfer queue in compact windows.
- 增加界面动效，移除桌面内置更新入口。 / Added interface animations and removed the desktop updater. Check GitHub Releases for new versions.
- 修复本地目录首屏性能瓶颈：`Engine::tasks()` 改为单条 SQL 查询消除 N+1，新增 SQLite 分页目录与后端文件名搜索命令，桌面本地浏览改为按页加载，不再全量拉取目录与任务。 / Fixed local directory first-screen bottleneck: eliminated `Engine::tasks()` N+1 queries, added SQLite directory paging and backend filename search, and switched local browsing to paged loading.
- 修复 NSIS 静默安装 `/D=` 指向尚不存在的目录时回退到默认安装目录的问题，保留系统目录与盘根拦截。 / Fixed NSIS silent install falling back to the default directory when `/D=` points to a directory that does not exist yet, while keeping system/root directory guards.
- 补全第三方许可声明：更正 `legacy.dll` 为 OpenSSL 3 legacy provider、补充 OpenSSL/zlib 及全部 Rust 与前端运行时的许可文本，披露 `winfsp` Rust crate 的 LGPL-3.0 许可与源码/重编译说明；安装器显示许可页，便携包与 CLI 附带许可文件。 / Completed third-party license notices: fixed `legacy.dll` attribution to OpenSSL, included OpenSSL/zlib and all Rust/frontend license texts, disclosed the LGPL-3.0 `winfsp` crate, enabled the installer license page, and bundled license files with portable and CLI artifacts.
- 补充 Windows 未签名发布提示与 SHA256 校验说明；当前 Beta 安装包不要求 Authenticode 证书，Windows 可能显示未知发布者或 SmartScreen 提示。 / Documented unsigned Windows package warnings and SHA256 verification; the current Beta installer does not require an Authenticode certificate and Windows may show an unknown publisher or SmartScreen warning.

## 0.1.18 — 2026-12-22

- 安装器不再弹出 VC++ 运行库提醒。启动后，窗口顶部会列出缺少的组件和对应功能；在“设置 → 运行组件”中可重新检查或打开官方下载页。 / Setup no longer prompts for the VC++ runtime. A startup banner explains which features need missing components. Use Settings → Dependencies to check again or open official download pages.

## 0.1.17 — 2026-12-22

- 新增本地自签 Authenticode 流程：`scripts/self-signed-cert.ps1` 创建/信任当前用户证书，`scripts/code-sign.ps1` 与 `package-release.ps1 -SelfSign` 为桌面程序、NSIS 安装器/卸载器、便携版和 CLI 签名；自签仅用于本机起步测试，公开分发仍需受信任证书。 / Added a local self-signed Authenticode workflow: `scripts/self-signed-cert.ps1` creates/trusts a current-user certificate and `scripts/code-sign.ps1` with `package-release.ps1 -SelfSign` signs the desktop app, NSIS installer/uninstaller, portable app and CLI; self-signing is for local testing only and public distribution still requires a trusted certificate.

## 0.1.16 — 2026-12-22

- 安装包与便携版不再附带 WinFsp 安装包，也不在应用内请求管理员安装；设置页与挂载流程改为提示用户从 winfsp.dev 下载安装，并保留版权与仓库链接。 / Installers and portable packages no longer include WinFsp or trigger an in-app administrator install; Settings and the mount flow point users to winfsp.dev and keep the copyright and repository links.

## 0.1.15 — 2026-12-22

- 安装包与便携版不再捆绑 Microsoft Visual C++ 运行库 DLL；安装器、便携包说明、登录窗口与启动提示会在缺少时提醒用户自行安装 x64 运行库。 / Bundled installers and portable packages no longer ship Microsoft Visual C++ runtime DLLs; installer, portable README, login window and startup notice remind users to install the x64 runtime when missing.

## 0.1.14 — 2026-12-21

- 调整硬盘和纸飞机的透视、折线与小尺寸轮廓。 / Refined the drive and paper plane artwork across Windows icon sizes.

## 0.1.13 — 2026-12-21

- 安装器默认原地升级，规范化路径；卸载按清单清理程序文件，保留无关文件。 / Setup defaults to in-place upgrades, normalizes paths and removes listed files on uninstall while preserving unrelated files.
- 采用经典硬盘图标。 / Introduced the classic drive icon.

## 0.1.11 — 2026-12-21

- Windows 桌面包附带 WinFsp 安装程序，手动挂载时按需授权。 / Desktop packages include optional WinFsp setup with administrator approval on manual mount.

## 0.1.8–0.1.10 — 2026-12-21

- 采用 GPL-3.0-only，完善双语说明、经典浅深主题与设计规范。 / Adopted GPL-3.0-only and added bilingual documentation, classic themes and a design guide.

## 0.1.4–0.1.7 — 2026-12-21

- 修复升级后重启、保险库首配、解锁后的加密上传与冷缓存视频跳转；增加更新续传入口。 / Fixed relaunch after upgrades, vault setup, encrypted uploads after unlocking and cold-cache seeking. Added resumable update downloads in Settings.
