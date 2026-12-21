# 开发与运行

## 当前可运行范围

仓库已包含 Rust 核心与 CLI，可运行本地分片存储、持久化任务、重启恢复、校验导出、范围读取和元数据改名。Windows x64 可启用 WinFsp 可写暂存盘符。

桌面端和 CLI 共用存储、Telegram 传输、同步和恢复服务。功能概览见 [README](../README.md)，复核步骤见[验证范围](VALIDATION.md)。

## 环境

- Rust 1.89 或更新版本，Windows 使用 MSVC 工具链和 Visual Studio C++ 构建工具。
- 可选挂载功能需要 Windows x64、WinFsp 运行库，以及编译时可加载的 libclang。发布包不附带 WinFsp 安装包；缺少时应用会提示用户从官方下载页 <https://winfsp.dev/> 安装。开发或测试挂载前也请先从该页面安装 WinFsp（或手动运行官方 MSI）。
- 桌面开发还需要 Node.js、npm 和 WebView2。完整检查步骤见[贡献指南](../CONTRIBUTING.md)。

## 构建与检查

不启用挂载时直接运行以下命令。

```powershell
cargo build --workspace
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo doc --workspace --no-deps
```

可选原生依赖下载到仓库内的 `.local`，不修改用户或系统环境变量。脚本校验固定的归档 SHA-256。TDLib 二进制来自 tdlib-rs 维护者的发布产物。

```powershell
.\scripts\setup-native.ps1
.\scripts\dev.ps1 -Task test -WithMount
.\scripts\dev.ps1 -Task clippy -WithMount
.\scripts\dev.ps1 -Task release -WithMount
```

挂载测试使用空闲盘符，测试数据会写入临时仓库。请先安装 WinFsp，并使用隔离的 Windows 测试环境。

## 本地存储闭环

以下命令在项目根目录执行，使用 `.tele-drive` 保存开发数据。任务编号由 `enqueue` 返回，应使用实际编号。

```powershell
cargo run -p tele-drive-cli -- init
cargo run -p tele-drive-cli -- enqueue .\README.md /Documents/README.md --chunk-size 1024
cargo run -p tele-drive-cli -- run 1 --max-chunks 1
cargo run -p tele-drive-cli -- tasks
cargo run -p tele-drive-cli -- run 1
cargo run -p tele-drive-cli -- list
cargo run -p tele-drive-cli -- get /Documents/README.md .\restored-README.md
cargo run -p tele-drive-cli -- rename /Documents/README.md /Archive/README.md
cargo run -p tele-drive-cli -- read /Archive/README.md --offset 20 --length 100 --output .\range.bin
```

导出与范围读取输出文件均拒绝覆盖已有目标。任务完成前需要保留源文件，其内容变化会令任务失败，恢复原内容后可以重试。队列记录源路径与摘要，尚未将源文件完整复制进独立暂存。

指定数据目录时使用全局参数。

```powershell
.\target\debug\tele-drive.exe --data-dir .\.tele-drive list
```

## 桌面应用

```powershell
npm install
npm run dev        # 浏览器预览，不调用 IPC、不读取仓库
npm run tauri dev  # Tauri 窗口，读取真实仓库并启用托盘
```

桌面端通过 `crates/cli` 提供的 `tele_drive_cli` 共享服务库复用 CLI 的 TDLib 会话、多片传输、恢复包与 WinFsp 挂载实现；`crates/cli` 同时构建 `tele-drive` 二进制。Windows x64 上桌面启用 CLI 的 `mount` 特性，需要 `LIBCLANG_PATH`（`scripts/dev.ps1` 会自动指向 `.local/libclang`）和 WinFsp 头文件；WinFsp 运行库通过延迟加载链接，未安装驱动时应用仍可启动，仅挂载会失败。发布包不附带 WinFsp 安装包；桌面端通过 `winfsp_status` 检测运行库，缺少时显示官方下载提醒并可通过 `open_winfsp_site` 打开 <https://winfsp.dev/>，不会请求管理员授权或自动安装。

Tauri 命令集中登记在 `src-tauri/src/lib.rs`：

| 命令 | 作用 |
| --- | --- |
| `app_info` | 返回阶段和构建标识 |
| `local_catalogue` | 读取本地目录、文件、任务和暂存上传状态 |
| `trash_list` / `trash_restore` / `trash_empty` | 列出回收站条目、恢复原路径或新路径、永久删除单个条目或清空回收站 |
| `imported_list` / `import_scan` | 列出导入引用；后台线程只读扫描收藏夹/群组/频道并刷新源消息状态 |
| `imported_download` / `imported_relink` / `reveal_local_path` | 按导入引用下载校验、改绑源消息/文件 ID，并在资源管理器中定位已下载文件 |
| `maintenance_run` | 按 `cache-policy.json` 执行下载缓存、暂存、回收站保留与孤立内容清理 |
| `sync_profiles` / `sync_profile_save` / `sync_profile_delete` | 列出、创建/更新、删除定时同步配置 |
| `sync_plan` / `sync_runs` / `sync_run_entries` | 生成并持久化同步计划/差异记录，查询最近运行和差异条目 |
| `sync_run_start` | 将同步配置加入串行后台任务队列（后台调度线程自动入队到期的同步配置、快照监视拉取和联合审计任务） |
| `vault_status` / `vault_unlock` / `vault_lock` / `vault_create_enable` | 查看仓库加密与保险库锁定状态，在内存中解锁/锁定保险库，或创建仓库保险库并启用上传加密 |
| `sync_snapshot_watch_list` / `sync_snapshot_watch_save` / `sync_snapshot_watch_delete` / `sync_snapshot_watch_run` | 管理后台快照监视配置并立即执行一次拉取 |
| `backup_audit_schedule_list` / `backup_audit_schedule_save` / `backup_audit_schedule_delete` / `backup_audit_schedule_run` / `backup_audit_history` | 管理周期性联合审计配置、立即审计并读取审计历史与告警 |
| `diagnostics_export` | 导出脱敏诊断报告 |
| `remote_catalogue` | 聚合空间、目录话题绑定和每路径最新远端版本 |
| `create_directory` | 新建本地目录，规则与 CLI `mkdir` 一致 |
| `enqueue_file` / `run_task` / `cancel_task` | 本地任务入队、执行和取消 |
| `desktop_status` | 缓存策略/用量、账号状态、代理摘要、内存会话、空间摘要和挂载状态 |
| `save_network_config` / `check_network` | 原子写入 `network.json`，并测试本机到代理端点的 TCP 连接 |
| `clear_download_cache` | 复用核心缓存清理，释放可重新下载的分片 |
| `load_ui_settings` / `save_ui_settings` | 语言、主题、关闭到托盘、默认盘符与 TDLib 路径（写入 `ui-settings.json`） |
| `login_start` / `login_submit` / `login_cancel` | 事件驱动的 TDLib 登录：二维码链接/SVG、手机号、验证码、两步密码与取消 |
| `space_create` / `space_topic_create` | 新建私密论坛存储空间或顶层目录话题（红色确认后调用） |
| `remote_refresh` | 同步 `telegram/space.json` 绑定，并按发布回执取回或发现远端索引快照后导入 SQLite |
| `remote_upload_start` / `pending_upload_start` | 远端任务入队：从普通文件上传，或从盘符写入产生的本地暂存上传并更新上传状态 |
| `remote_download_start` / `remote_open_start` | 远端任务入队：下载到指定位置、下载并定位到资源管理器 |
| `remote_restore_start` | 按恢复包下载并校验到目标目录 |
| `remote_jobs` / `remote_cancel` / `remote_retry` | 任务列表、进度、取消与重试（持久化到 `telegram/desktop-jobs.json`） |
| `remote_range_read` | 只读取覆盖区间的远端分片或 TDLib 有界区间，不下载整个逻辑文件 |
| `open_local_in_explorer` | 将本地文件导出到 `downloads/` 并定位 |
| `recovery_export` / `recovery_inspect` | 从 SQLite 导出恢复包、只读检查恢复包 |
| `admin_check` | 只读核对指定用户在当前存储空间的角色与话题管理权限 |
| `winfsp_status` / `open_winfsp_repository` / `open_winfsp_site` | 查询 WinFsp 是否已安装，并在默认浏览器打开 WinFsp 仓库链接或官方下载页 |
| `mount_start` / `mount_stop` / `mount_status` | 启动/停止可写 WinFsp 盘符（写入进入本地暂存）与状态查询 |

仓库根目录由 `appDataDir()/repository` 解析，也可显式传入 `dataDir`。桌面约定路径位于仓库内：`telegram/space.json`、`telegram/catalogue.json`、`telegram/uploads/<job>.json`、`telegram/desktop-jobs.json`、`downloads/`。代理凭据只保存在本机环境变量中，`desktop_status` 仅报告是否引用了凭据变量，不读取也不返回变量名或值。`check_network` 只证明本机可以建立 TCP 连接，不代表 Telegram 会话可用，界面文案必须保留该区别。

登录凭据（`api_id`、`api_hash`、会话口令）只保存在进程内存，不写入设置文件；`api_id`/`api_hash` 可在登录对话框中输入，或从 `TELE_DRIVE_API_ID`、`TELE_DRIVE_API_HASH` 读取，TDLib 路径可来自设置、对话框或 `TELE_DRIVE_TDLIB`。TDLib 会话数据库位于 `telegram/database`，使用口令加密；重启后需要再次输入相同口令以恢复会话。每次会话操作后核心会更新 `telegram/account-state.json`，供受限账号横幅读取。

远端任务由后台工作线程串行执行，进度来自 TDLib `updateFile` 事件；取消通过共享标志中断会话等待并保留回执、暂存和已校验缓存分片，重试复用同一任务回执。应用退出时未完成任务在下次读取时标记为 `interrupted` 并可重试。挂载期间仓库被独占锁定，写入类命令返回明确提示，界面同时禁用相关入口；卸载后恢复。

托盘菜单提供显示主窗口、挂载/卸载存储盘与退出；设置中的“关闭窗口时最小化到托盘”决定关闭按钮行为。浏览器预览通过 `isTauri()` 判断运行环境，不在 Tauri 外调用 IPC，因此 `npm run dev` 只展示空状态与本地化说明，不读写真实仓库。

### 真实服务验证入口

`crates/cli/tests/desktop_service.rs` 包含默认跳过的集成测试。真实账号测试可能修改远端数据，应使用独立测试账号和目录。以下命令只运行本机挂载测试：

```powershell
# WinFsp 挂载到空闲盘符、可写操作、复制/取消/重名/替换、删除入回收站与恢复、外部停止卸载。
$env:LIBCLANG_PATH = "$PWD\.local\libclang\libclang-18.1.1.data\platlib\clang\native"
cargo test -p tele-drive-cli --features mount --test desktop_service desktop_mount_serves_until_stop -- --ignored --nocapture
```

测试身份信息应由本机安全存储提供，不能写入脚本、日志或版本库。

## 语言设置

CLI 已支持简体中文和英文，默认跟随系统语言。命令行 `--lang` 优先于 `TELE_DRIVE_LANG` 环境变量。

```powershell
.\target\debug\tele-drive.exe --lang=zh-CN --help
.\target\debug\tele-drive.exe --lang=en doctor
```

命令名和 JSON 状态值保持稳定，任务额外返回本地化 `state_label`，错误返回稳定 `code` 与本地化 `error`。完整选择规则、翻译边界和资源维护见[多语言说明](I18N.md)。

## 可写盘符与暂存

先构建启用挂载的程序，然后使用一个空闲盘符。

```powershell
.\scripts\dev.ps1 -Task build -WithMount
.\target\debug\tele-drive.exe --data-dir .tele-drive mount T:
```

挂载期间可通过资源管理器或其他程序读取已完成文件并创建、写入、截断、重命名和删除文件。写入进入 `staging/<id>.bin` 与 `staging_files` 表（仓库 schema v16），不修改已完成文件的不可变内容块；首次写入已完成路径会生成暂存副本。按 Enter 停止并卸载。

挂载使用仓库独占锁，挂载期间其他 CLI/桌面写入命令无法操作同一仓库；桌面端会显示盘符标记并禁用写入入口。`workspace` 命令可查看暂存条目及其 `dirty/pending/uploading/uploaded/failed` 状态。桌面端在本地列表展示暂存状态，并通过“上传到空间”把暂存文件交给远端上传队列，成功后标记为 `uploaded`，失败保留回执可重试。既有本地路径仍按 Unicode 小写键比较；导入和映射名称使用 NFC 归一化后的小写键。暂存层尚未实现跨设备墓碑。

桌面端挂载组件流程：打开“设置 → 外观与挂载”时会调用 `winfsp_status` 显示“已安装 / 未安装 · 请从 winfsp.dev 下载安装”，并始终展示 “WinFsp - Windows File System Proxy, Copyright (C) Bill Zissimopoulos” 与可点击的 `github.com/winfsp/winfsp` 链接；未安装时提供“打开下载页”按钮（`open_winfsp_site`，默认浏览器打开 <https://winfsp.dev/>）。若未安装，点击“挂载存储盘”会在原有黄色挂载确认后弹出 WinFsp 缺失提醒，说明需从官方下载页安装，确认后打开下载页；应用不会随包附带 MSI，也不会调用管理员安装。自动挂载/托盘挂载在缺少 WinFsp 时以 `winfsp_missing` 给出提示。卸载 Tele-Drive 不会卸载用户自行安装的系统级 WinFsp；CLI 独立可执行文件缺少 WinFsp 时返回 `error.winfsp_missing` 并提示从 winfsp.dev 安装。

资源管理器式文件语义由真实 WinFsp 挂载测试覆盖：`fs::copy` 完整复制；目标已存在时以 `create_new` 创建会被拒绝且原内容保持不变；选择“保留两者”时通过 `name (2)` 创建新文件；取消复制后删除部分目标并保留源文件，部分目标进入回收站；选择“替换”时覆盖目标内容（已完成文件仍保留不可变原始版本供回收站/版本恢复）。`set_basic_info` 的创建、访问、写入与更改时间（Windows FILETIME）持久化到 `mount_timestamps` 表，重命名移动路径子树、删除清理时间戳、写入/截断更新写入与更改时间，卸载重启后仍保留；ACL、备用数据流、符号链接与稀疏属性按设计不保留。

## 回收站与本地版本恢复

通过盘符删除的文件或空目录，以及编辑器临时文件重命名覆盖的旧目标，会进入 SQLite `trash` 表（schema v5）。删除只移除活动目录/文件行，本地暂存文件和已完成文件内容块保持不动，因此可以恢复；清空回收站后孤立的任务、分片与内容块由维护清理回收。

```powershell
.\target\debug\tele-drive.exe --data-dir .tele-drive trash
.\target\debug\tele-drive.exe --data-dir .tele-drive restore-trash 1
.\target\debug\tele-drive.exe --data-dir .tele-drive restore-trash 1 --destination /归档/旧版本.txt
.\target\debug\tele-drive.exe --data-dir .tele-drive empty-trash
.\target\debug\tele-drive.exe --data-dir .tele-drive empty-trash --id 1
```

恢复会拒绝与现有文件、目录、暂存、远端版本、目录绑定、导入引用或活动任务冲突的目标；暂存条目恢复后按摘要回到 `pending`，摘要已确认上传则保持 `uploaded`。清空回收站会永久移除条目并删除对应的本地暂存文件；孤立任务、分片与未被引用的内容块在下一次维护清理中回收。回收站只影响本地数据，不删除 Telegram 远端消息，也尚未实现跨设备同步或删除墓碑。

桌面端在“设置 → 回收站”打开回收站对话框：支持恢复到原路径、通过黄色确认输入新路径恢复副本，以及通过红色确认勾选后永久删除条目或清空回收站。挂载期间仓库被独占锁定，打开回收站会提示先卸载。

## 统一清理维护

`cache-policy` 支持以下字段；未指定字段表示停用相应策略：

- `download_budget_bytes`：应用多片下载缓存限额；
- `tdlib_budget_bytes`：TDLib 文档缓存限额（会话成功后调用 `optimizeStorage`）；
- `upload_staging_max_age_seconds`：同时用于已完成的多片上传暂存与 `staging_files` 中状态为 `uploaded` 的条目；
- `upload_staging_budget_bytes`：已上传暂存条目的逻辑字节预算；
- `trash_max_age_seconds` / `trash_max_bytes`：回收站条目保留时长与逻辑容量上限；
- `history_keep_versions`：维护时每个路径仅保留最新 N 个远端版本（1–100000），只裁剪本地远端版本索引；
- `refresh_recovery_package`：维护时按保留后的本地远端版本与目录原子刷新 `telegram/recovery-package.json`。

```powershell
.\target\debug\tele-drive.exe cache-policy --download-budget-bytes 1073741824 `
  --upload-staging-max-age-seconds 2592000 --upload-staging-budget-bytes 1073741824 `
  --trash-max-age-seconds 2592000 --trash-max-bytes 1073741824
.\target\debug\tele-drive.exe maintain
```

`maintain` 在仓库独占锁内执行全部策略并返回 `repository`、`history`、`recovery_package`、`downloads`、`multipart_staging` 等报告。`Engine::maintain` 会：

- 按年龄和逻辑容量最旧优先移除回收站条目并删除对应暂存文件；
- 按年龄和预算移除 `uploaded` 且摘要匹配的暂存条目；`dirty`/`pending`/`uploading`/`failed` 暂存永不自动删除，覆盖已完成文件的已上传暂存和回收站引用的暂存会跳过；
- 删除已取消任务、以及既不在 `files` 也不在回收站中的已完成孤立任务及其分片；
- 删除没有被任何分片引用的 64 位十六进制内容块，以及没有暂存行或回收站引用的 `staging/<id>.bin` 孤立文件；删除没有被任何同步基线引用的 `sync-bases/<sha256>` 孤立基线内容；未知文件和未知目录保持不动。

成功会话操作结束时也会应用已配置的暂存/回收站策略（若仓库被其他进程锁定则跳过并保留缓存清理）。桌面端“设置 → 缓存 → 运行清理维护”使用同一实现并经过黄色确认。回收站容量按条目逻辑字节数计算，不按已完成内容块的实际磁盘占用计算。

## 名称映射与文件引用导入

跨平台名称映射位于核心 `naming` 模块：导入名称先做 Unicode NFC 归一化，替换 Windows 禁止字符与控制字符为 `_`，裁剪尾随空格和句点，空名称回退到调用方默认值，保留设备名（CON/PRN/AUX/NUL/COM1-9/LPT1-9）前加 `_`，组件限制在 255 个 UTF-16 代码单元内并尽量保留不超过 64 单元的扩展名，大小写不敏感冲突使用 ` (2)`、` (3)` 等后缀。原始名称与映射路径同时保存，映射路径与本地文件、暂存、远端版本、目录和导入引用共享冲突检查，不静默覆盖。权限位、备用数据流、符号链接/目录联接和稀疏属性不导入；挂载盘写入空洞为显式零填充。既有仓库路径仍使用旧的小写键，导入路径使用 NFC 后的小写键。

`telegram-import` 只读扫描收藏夹、群组和频道中的文件消息（文档、视频、音频、动画、语音），把引用写入 `imported_files` 表（schema v6，schema v7 增加下载摘要列）。它不发送、编辑或下载任何内容；导入条目保存来源类型、会话标题与 ID、消息 ID、TDLib 文件 ID、原始名称、映射路径、大小、消息时间、状态、已验证下载摘要 `content_sha256` 与下载时间 `downloaded_at`。默认扫描全部类别，也可以用 `--chat` 指定会话，或用 `--saved`、`--groups`、`--channels` 选择类别，并用 `--max-chats`、`--max-messages` 限制范围。

```powershell
.\target\debug\tele-drive.exe telegram-import --tdlib "$PWD\.local\tdlib\extracted\tdlib\bin\tdjson.dll" --saved
.\target\debug\tele-drive.exe telegram-import --tdlib "$PWD\.local\tdlib\extracted\tdlib\bin\tdjson.dll" --groups --channels --max-chats 10 --max-messages 200
.\target\debug\tele-drive.exe imported-list
```

再次扫描时，对已导入引用逐条调用 `getMessage` 刷新状态：消息仍在且包含支持的文件为 `available`，消息不存在或不再包含支持的文件为 `missing`（`source_message_deleted` / `source_message_without_file`），会话或消息访问丢失为 `inaccessible`（`source_access_lost`）；显式 `--chat` 无法打开时也会把该会话已有引用标记为不可访问。新扫描到的消息按会话 ID + 消息 ID 幂等更新，不重复建行，映射路径保持不变。

`imported-download --tdlib TDJSON.dll <id> <destination>` 按引用 ID 下载内容：先 `getMessage` 校验源消息并提取当前文件 ID；`downloadFile` 返回文件引用失效（400/403/404）时刷新源消息并重试一次；随后校验下载大小、已有 `content_sha256`（若存在）并计算实际 SHA-256，通过临时文件 `persist_noclobber` 原子写入目标，目标已存在时拒绝覆盖。失败时按 404→`missing`、400/403→`inaccessible` 更新引用状态并返回 `error.import_missing` / `error.import_inaccessible`；成功后记录 `content_sha256` 与 `downloaded_at` 并返回摘要、大小与目标路径。

桌面端“设置 → 文件导入”提供扫描收藏夹、扫描群组与频道（黄色确认）和“查看已导入文件”对话框，展示原始名称、映射路径、来源、大小、检查时间、状态、错误与已验证下载时间；可用条目提供“下载”与“下载并打开”按钮（黄色确认后选择保存位置，打开时调用资源管理器定位）；失效条目提供“重新定位”对话框。`imported-relink --chat ID --message ID --file-id ID <id>` 或桌面重新定位可改绑源消息/文件 ID，保留映射路径；来源变化时清除旧的 `content_sha256`/`downloaded_at`，同一源消息不能被两个引用占用。挂载期间阻止打开、扫描、下载或重新定位。

## 定时同步

核心 `sync` 模块（schema v8，schema v12 增加 `schedule_time` 列）把本地目录映射到现有虚拟目录树的某个目标根路径，**不会创建新的 Telegram 群组或话题**；目标顶层目录必须已在 `telegram/space.json` 中映射为就绪话题。同步配置包含名称、本地源目录、虚拟目标根目录、模式、删除许可、批量删除预授权、自动间隔（1–604800 秒）、可选每日本地墙钟时间 `HH:MM` 与启用状态：

- `backup` 单向备份：只上传本地新增或内容变化的文件，不删除远端。
- `mirror` 镜像：使远端匹配本地；远端多出的版本仅在 `allow_delete` 为真时生成 `delete_remote`，否则记录 `skip`。
- `two_way` 双向同步：按 `sync_state` 基线比较本地与远端；仅本地变化→上传，仅远端变化→下载，双方相对基线都变化或无基线且内容不同→记录 `conflict` 并保留两侧；本地删除且远端未变时按 `allow_delete` 决定删除远端或跳过；远端删除且本地未变时按 `allow_delete` 决定把本地移入 `sync-trash` 或跳过；本地修改且远端已删除时重新上传本地以保留数据。

规划阶段会拒绝缺失/不可读的源根目录、符号链接/目录联接、仓库内部源目录以及本地/远端大小写冲突，且不会因源根缺失生成任何删除动作。差异记录先写入 `sync_runs`/`sync_diffs` 再执行；批量删除门控为删除数 ≥10 或 ≥50%（或空源目录覆盖已有基线）时必须设置 `allow_mass_delete` 或显式 `--force-mass-delete`，否则计划状态为 `needs_confirmation` 并拒绝启动。执行时上传复用 `recovery::store`（登记多片清单与远端版本），下载前校验远端版本仍与计划一致并校验 SHA-256，本地被替换文件移动到仓库 `sync-trash/<profile>/<run>/`，远端删除调用 `deleteMessages(revoke=true)` 且多片版本会读取清单并同时删除清单与全部分片消息。成功后写入基线；失败/冲突/跳过保留在差异记录中。

```powershell
.\target\debug\tele-drive.exe sync-profile-set --name docs --local-root "$HOME\Documents\TeleDriveTest" `
  --destination /Backup/Docs --mode backup --interval-seconds 3600
.\target\debug\tele-drive.exe sync-profile-set --name daily-docs --local-root "$HOME\Documents\TeleDriveTest" `
  --destination /Backup/Docs --mode backup --schedule-time 03:30
.\target\debug\tele-drive.exe sync-profile-set --name weekday-docs --local-root "$HOME\Documents\TeleDriveTest" `
  --destination /Backup/Docs --mode backup --schedule-cron "0 3 * * 1-5" `
  --include "*.txt" --include "docs/**" --exclude "*.tmp"
.\target\debug\tele-drive.exe sync-profiles
.\target\debug\tele-drive.exe sync-plan 1
.\target\debug\tele-drive.exe sync-run --tdlib "$PWD\.local\tdlib\extracted\tdlib\bin\tdjson.dll" 1
.\target\debug\tele-drive.exe sync-run-due --tdlib "$PWD\.local\tdlib\extracted\tdlib\bin\tdjson.dll"
.\target\debug\tele-drive.exe sync-runs --profile 1
```

桌面端“设置 → 定时同步”支持新建/编辑/删除配置（含每日定时 `HH:MM`、五段本地 cron 表达式、包含/排除通配符）、立即同步（启用删除的配置使用红色勾选确认）、查看同步历史与差异条目；后台线程每 5 秒检查启用且间隔、墙钟或 cron 到期的配置并串行加入后台任务队列，同一配置已有排队/运行任务时不重复入队。挂载期间仓库独占锁定，同步入口会提示先卸载。cron 支持 `*`、列表、范围、步长、日/周 OR 语义与星期日 0/7；无历史时仅回补当日，有历史时回补上次运行后错过的最近计划时刻（最多回看 366 天）。过滤规则支持 `*`（不跨目录）、`?`、`**`（跨目录）与 `**/`（零或多级目录），无斜杠模式匹配任意层级文件名，排除优先于包含；过滤同时作用于本地扫描与远端相对路径，被过滤路径不产生上传/下载/删除且保留已有基线。

双向同步双方相对基线均变化时进入 `conflict` 动作：基线内容按 SHA-256 保存到仓库 `sync-bases/`（未变化路径在规划时、上传/下载/冲突成功后由执行器写入，维护清理无引用基线）。执行器依次尝试 JSON 对象递归键级合并、YAML 映射递归键级合并、XML 树合并（属性逐键、嵌套元素递归、按 `id`/`key`/`xml:id` 匹配子元素；相同修改去重、单侧修改/删除生效，标量/数组/文本冲突或删除对修改时拒绝；XML 混合内容/注释/处理指令等保守拒绝），否则尝试 UTF-8 文本行级三方合并：不重叠编辑（含相邻行编辑与双方相同修改去重）自动合并，上传合并版本到远端、替换本地并记录带 `strategy`（`three_way_json_merge` / `three_way_yaml_merge` / `three_way_xml_merge` / `three_way_line_merge`）的 `content_auto_merged` 事件与双方基线；重叠编辑、二进制、非法 UTF-8、超大文件（>2 MiB 或 >4000 行）或缺少基线时回退为把本地版本复制为 `name (conflict <run>).ext` 并上传到远端冲突路径，再下载远端版本替换本地原路径并更新双方基线，使两端各自保留两份内容并收敛。删除墓碑记录 local/remote 侧删除及内容摘要，后续规划遇到相同摘要的旧内容会记录 `remote_tombstone`/`local_tombstone` 跳过项而非复活；成功同步会清理该路径旧墓碑。全部动作成功完成后写入同步游标。

## M4 加密、备份与迁移（CLI）

以下命令为独立示例，请在隔离目录运行。通过安全的进程环境注入保险库口令，用完后清除。请勿将明文口令写入命令历史。

```powershell
.\target\debug\tele-drive.exe crypto-init .\vault.json
.\target\debug\tele-drive.exe encryption-enable --vault .\vault.json --chunk-size 1048576
.\target\debug\tele-drive.exe encryption-status
.\target\debug\tele-drive.exe encryption-disable
.\target\debug\tele-drive.exe crypto-encrypt .\vault.json --chunk-size 1048576 .\source.bin .\source.enc
.\target\debug\tele-drive.exe crypto-range .\vault.json .\source.enc 1000 100 --output .\range.bin
.\target\debug\tele-drive.exe crypto-decrypt .\vault.json .\source.enc .\restored.bin
.\target\debug\tele-drive.exe crypto-export .\vault.json .\recovery.json
.\target\debug\tele-drive.exe crypto-change-passphrase .\vault.json
.\target\debug\tele-drive.exe crypto-reencrypt --old-key .\vault.json --new-key .\new-vault.json .\source.enc .\source-rotated.enc
.\target\debug\tele-drive.exe crypto-reencrypt-directory --old-key .\vault.json --new-key .\new-vault.json .\encrypted .\rotated
```

文件格式为 43 字节认证头（`TDENC1`、版本、分块大小、随机 nonce 前缀、原大小、分块数）+ 独立 XChaCha20-Poly1305 分块；每块 nonce 为前缀+块索引，AAD 绑定头部与块索引，因此修改密文、交换块顺序、截断/扩展或修改头部均会校验失败。`crypto-range` 只读取覆盖区间的分块。保险库用 Argon2id 派生 KEK 包装随机主密钥，恢复材料 JSON 可在另一设备解锁；更换口令重包装同一主密钥，已有密文仍可读；`crypto-reencrypt` 使用新主密钥重新加密文件；`crypto-reencrypt-directory` 递归处理 `.enc` 文件并用 `.tele-drive-rekey.json` 持久化逐文件源/目标密文与明文摘要，中断后跳过已校验文件。口令仅从环境变量读取，不写入密钥材料。

独立内容备份与迁移包：

```powershell
.\target\debug\tele-drive.exe content-backup-export .\content-backup
.\target\debug\tele-drive.exe content-backup-coverage
.\target\debug\tele-drive.exe backup-audit
.\target\debug\tele-drive.exe content-backup-verify .\content-backup
.\target\debug\tele-drive.exe content-backup-restore .\content-backup
.\target\debug\tele-drive.exe content-backup-export-encrypted .\vault.json .\encrypted-backup
.\target\debug\tele-drive.exe content-backup-verify-encrypted .\vault.json .\encrypted-backup
.\target\debug\tele-drive.exe content-backup-restore-encrypted .\vault.json .\encrypted-backup
.\target\debug\tele-drive.exe migration-plan --source-account 1001 --target-account 2002 --source-space .\source-space.json --target-space .\target-space.json
.\target\debug\tele-drive.exe migration-jobs
.\target\debug\tele-drive.exe migration-status --job-id 1
.\target\debug\tele-drive.exe migration-export .\migration --source-account 1001 --target-account 2002 --path download-reupload
.\target\debug\tele-drive.exe migration-import .\migration
.\target\debug\tele-drive.exe migration-apply --tdlib "$PWD\.local\tdlib\extracted\tdlib\bin\tdjson.dll" .\migration --space .\target-space.json --catalogue .\target-catalogue.json --receipts .\receipts
.\target\debug\tele-drive.exe migration-export-encrypted .\vault.json .\encrypted-migration --source-account 1001 --target-account 2002
.\target\debug\tele-drive.exe migration-import-encrypted .\vault.json .\encrypted-migration
.\target\debug\tele-drive.exe migration-apply-encrypted .\vault.json --tdlib "$PWD\.local\tdlib\extracted\tdlib\bin\tdjson.dll" .\encrypted-migration --space .\target-space.json --catalogue .\target-catalogue.json --receipts .\receipts
.\target\debug\tele-drive.exe history-prune --keep 10
.\target\debug\tele-drive.exe sync-events-prune --keep 1000
.\target\debug\tele-drive.exe sync-snapshot-export .\sync-snapshot.json
# 仅使用授权测试空间及管理员标识。
$chat = Read-Host "测试会话 ID"
$adminId = Read-Host "测试管理员 ID"
.\target\debug\tele-drive.exe sync-snapshot-import .\sync-snapshot.json --local-root "$HOME\Documents\TeleDriveTest"
.\target\debug\tele-drive.exe sync-snapshot-publish --tdlib "$PWD\.local\tdlib\extracted\tdlib\bin\tdjson.dll" --chat $chat --receipt .\snapshot-upload.json .\sync-snapshot.json
.\target\debug\tele-drive.exe sync-snapshot-fetch --tdlib "$PWD\.local\tdlib\extracted\tdlib\bin\tdjson.dll" --receipt .\snapshot-upload.json .\fetched-snapshot.json
.\target\debug\tele-drive.exe sync-snapshot-discover --tdlib "$PWD\.local\tdlib\extracted\tdlib\bin\tdjson.dll" --chat $chat .\discovered-snapshot.json
.\target\debug\tele-drive.exe sync-snapshot-pull --tdlib "$PWD\.local\tdlib\extracted\tdlib\bin\tdjson.dll" --chat $chat --local-root "$HOME\Documents\TeleDriveTest"
.\target\debug\tele-drive.exe sync-snapshot-watch-set --name remote-snapshots --chat $chat --local-root "$HOME\Documents\TeleDriveTest" --interval-seconds 300
.\target\debug\tele-drive.exe sync-snapshot-watch-list
.\target\debug\tele-drive.exe sync-snapshot-watch-run --tdlib "$PWD\.local\tdlib\extracted\tdlib\bin\tdjson.dll" 1
.\target\debug\tele-drive.exe sync-snapshot-watch-run-due --tdlib "$PWD\.local\tdlib\extracted\tdlib\bin\tdjson.dll"
.\target\debug\tele-drive.exe sync-snapshot-watch-remove 1
.\target\debug\tele-drive.exe backup-audit --record
.\target\debug\tele-drive.exe backup-audit-schedule-set --name nightly --chat $chat --user-id $adminId --interval-seconds 86400
.\target\debug\tele-drive.exe backup-audit-schedule-list
.\target\debug\tele-drive.exe backup-audit-run --tdlib "$PWD\.local\tdlib\extracted\tdlib\bin\tdjson.dll" 1
.\target\debug\tele-drive.exe backup-audit-run-due --tdlib "$PWD\.local\tdlib\extracted\tdlib\bin\tdjson.dll"
.\target\debug\tele-drive.exe backup-audit-history --limit 20
.\target\debug\tele-drive.exe telegram-copy-multipart --tdlib "$PWD\.local\tdlib\extracted\tdlib\bin\tdjson.dll" --source-chat -100123 --source-message 55 --target-chat -100456 --target-topic 7 --receipt .\multipart-copy.json
.\target\debug\tele-drive.exe cache-policy --history-keep-versions 10 --refresh-recovery-package
.\target\debug\tele-drive.exe cache-policy --upload-mode staged
.\target\debug\tele-drive.exe cache-policy --upload-mode direct
.\target\debug\tele-drive.exe maintain
```

上传模式保存在 `cache-policy.json` 的 `upload_mode`（`staged` 默认，`direct` 可选），桌面“设置 → 缓存 → 上传模式”也可切换。`staged` 先复制完整源文件到不可变暂存再发送；`direct` 只对未加密且不超过单个远端分片大小的单文件上传生效，直接以源文件发送并在上传前后校验大小与 SHA-256，源文件上传期间变化会把回执标为 `unresolved` 且不登记索引；多片上传与加密上传仍使用分片暂存。`telegram-reconcile --resume-prepared` 可直接校验并复用直接模式的源路径，不会删除源文件。

内容备份保存本地有效内容（暂存覆盖优先）与目录，清单记录路径/大小/SHA-256/来源；`content_backup_coverage` / `content-backup-coverage` 只读报告本地文件/字节、目录、远端引用、已覆盖/仅引用缺口与覆盖基点；`backup-audit` 可合并覆盖范围与可选只读第二管理员核对（未提供会话参数时只返回覆盖范围）；没有本地内容的远端引用列入 `remote_only`，不会被虚假声明为已备份。加密备份使用保险库主密钥逐文件分块加密，清单只保存明文摘要/大小与密文大小；校验与恢复会先认证解密全部文件，再发布内容。迁移包在内容备份上增加源/目标账号、路径与可选空间 ID 的 `migration.json`；`migration-apply` 先验证目标空间账号与包摘要，再逐文件上传/登记并把源目标映射写入 `migration_jobs`/`migration_items`，失败项可重试且不删除源仓库。`migration-export-encrypted` 生成带 `encrypted: true` 清单的分块认证加密迁移包；`migration-import-encrypted` / `migration-apply-encrypted` 需要保险库密钥，明文恢复拒绝加密包、加密恢复拒绝明文包，错误密钥或篡改密文在恢复/上传前失败。`history-prune --keep N` 每个路径只保留最新 N 个远端版本。

仓库级客户端加密通过 `encryption.json` 保存启用状态、保险库路径和分块大小，`encryption-enable --vault` / `encryption-disable` / `encryption-status` 管理配置；CLI 从 `TELE_DRIVE_VAULT_PASSPHRASE` 解锁保险库，桌面端“设置 → 加密存储”可创建保险库并启用加密、解锁或锁定，主密钥仅保存在应用内存。启用后 `telegram-store`、同步上传、桌面上传队列（含盘符暂存上传）、迁移执行器会先分块认证加密再上传，回执记录 `encrypted`、`plaintext_sha256` 与 `plaintext_size`；目录和远端版本（schema v13 `encrypted` 列）保留明文内容摘要与加密标记。下载、同步下载、恢复包恢复与冲突处理先校验密文清单/分块，再解密并校验明文摘要；错误密钥、篡改密文或明文摘要不符都会失败且不发布目标。加密文件的远端按需区间读取通过 `decrypt_range_with` 按明文区间映射到覆盖的认证加密块与远端分片，仅下载头部所在分片与覆盖密文块并校验，完整区间读取时校验明文摘要；CLI 可用 `telegram-range --tdlib ... --chat ... --message ... --sha256 <清单或密文摘要> --content-sha256 <明文摘要> [--multipart] [--encrypted] --offset N --length N --output FILE [--key vault.json]` 执行同样的区间读取，`--encrypted` 未提供 `--key` 时使用仓库加密配置与 `TELE_DRIVE_VAULT_PASSPHRASE`。多片服务端复制会等待 TDLib 临时转发消息的 `updateMessageSendSucceeded` 事件，使用最终服务端消息 ID 写入清单与回执。本地静态加密同步接入：启用仓库加密后，新内容块以 `TDENC1` 分块认证格式写入 `blobs/`，可写暂存以 32 字节认证头与 64 KiB 独立认证页写入 `staging/<id>.bin`，支持随机写、跨页写、截断/扩展、流式摘要、备份与临时明文导出；`Engine::open` 通过 `TELE_DRIVE_VAULT_PASSPHRASE` 从 `encryption.json`/`vault.json` 解析本地密钥，桌面端使用解锁密钥注册表并在锁定时移除；无密钥时拒绝读写加密内容，旧明文块/暂存保持可读。启用前已有的明文内容可执行 `encryption-encrypt-local`（需要 `TELE_DRIVE_VAULT_PASSPHRASE`）原地批量迁移：校验内容块摘要后重写为加密格式、转换活动暂存与回收站暂存文件、跳过已加密项并返回迁移计数，可重复执行；未迁移前旧明文仍可读。桌面暂存上传会在 `telegram/uploads/tmp/` 下导出临时明文副本，任务结束、失败或取消时删除，队列加载时清理未被排队/运行任务引用的残留目录；重试时若临时副本缺失则从加密暂存重新导出。

`sync-snapshot-export` 导出同步 profile、基线、删除墓碑、游标、远端版本、目录绑定、运行操作摘要和版本化事件。`sync-snapshot-import` 按 profile 名称与远端根/模式幂等合并，并记录基线/游标合并冲突事件；`--local-root` 可为单配置快照指定本机源目录。`sync-snapshot-publish` 校验快照后以 `kind tele-drive-sync-snapshot-v1` 标记作为 Telegram 文档发布，`sync-snapshot-fetch` 按已确认回执下载并校验后写出，`sync-snapshot-discover` 先用 `searchChatMessages` 刷新远端最新消息，再回退 `getChatHistory` 分页扫描明确会话历史并下载最新的有效标记快照（避免陈旧 TDLib 本地缓存漏掉新消息，校验失败不回退到旧快照）；`sync-snapshot-pull` 将发现、校验和导入合并为一步，并支持单配置快照的 `--local-root` 本机源目录覆盖；桌面端“设置 → 定时同步”提供带黄色确认的拉取远端快照入口。`sync-snapshot-watch-set/list/remove/run/run-due` 持久化监视配置并记录最近拉取状态、消息 ID 与快照摘要；桌面后台调度线程每 5 秒检查到期监视并串行入队 `snapshot_pull` 任务。同步事件使用稳定 `event_key` 幂等合并，重复 key 内容不一致会被拒绝。当前已支持后台自动拉取、JSON 对象/YAML 映射/XML 树递归三方合并与 UTF-8 文本行级三方合并（冲突/重叠/二进制/超大/缺基线回退保留双方）；schema v14 增加本地副本标识与每 profile 因果版本向量（`sync-vector-show [--profile ID]` 查看），导入快照时按副本取分量最大值合并并记录 `fast_forward`/`concurrent` 关系的 `version_vector_merge` 事件，重复导入保持幂等；schema v15 的 cron 与过滤配置随同步快照导入导出。

`backup-audit` 合并覆盖范围与可选只读第二管理员核对，返回结构化 `alerts`（如远端仅引用缺口、第二管理员缺少话题管理权）；`--record` 写入本地审计历史，`backup-audit-history` 查看历史。`backup-audit-schedule-set/list/remove/run/run-due` 持久化周期性联合审计配置，桌面后台调度线程到期入队 `backup_audit` 任务并保存覆盖范围、核对结果与告警；桌面端“设置 → 快照监视/联合审计”提供配置、立即执行、历史与告警查看界面。`cache-policy --history-keep-versions N --refresh-recovery-package` 让 `maintain` 按保留数量裁剪本地远端版本索引并原子刷新 `telegram/recovery-package.json`（保留最新版本与目录）；裁剪不删除 Telegram 远端消息。`diagnostics-export --output FILE [--tdlib PATH]` 导出脱敏诊断 JSON（平台/版本/schema、缓存策略、网络模式摘要、账号状态枚举、原生依赖探测），不包含凭据、环境变量名、本地路径或会话数据，且拒绝覆盖已有文件；桌面端“设置 → 诊断”提供同一导出入口。

账号迁移按 `same_group_takeover` → `server_side_copy` → `download_reupload` 顺序选择：`telegram-space-takeover` 以当前账号只读校验源群管理员话题权限与全部就绪话题后写目标回执；`telegram-copy-message` 先检查 `can_be_copied`，再以 `forwardMessages(send_copy=true)` 复制单文档消息并校验大小；`telegram-copy-multipart` 下载并校验源多片清单，逐片检查权限与复制，校验目标大小和远端文件身份，按片保存回执支持续做，重写清单中的目标会话/消息 ID 后发布并下载回读校验摘要，不修改源消息。

<a id="release"></a>

## M5 发布包与更新验证

发布前先核对[原生依赖许可](NATIVE-DISTRIBUTION.md)。示例地址仅供说明，请替换为受控的 HTTPS 服务。

发布打包脚本校验 `Cargo.toml`、`package.json` 与 `src-tauri/tauri.conf.json` 版本一致，把固定 TDLib 运行时（`tdjson.dll`、`legacy.dll`、OpenSSL 与 zlib DLL）暂存到 `src-tauri/resources/tdlib/`，不复制或捆绑 Microsoft Visual C++ 运行库与 WinFsp 安装包，再构建 NSIS 安装包、便携 ZIP 与独立 CLI。脚本在 `finally` 中清理暂存二进制与临时签名配置；输出目录默认为 `release/v<version>/`，包含 `SHA256SUMS.txt`、Ed25519 签名更新清单 `tele-drive-update.json` 和 `release-public-key.json`，末尾自动运行 `update-check --artifact-dir` 验证签名与全部产物摘要。

传入 `-SelfSign` 时，脚本会调用 `scripts/self-signed-cert.ps1` 创建或复用当前用户证书存储中的 `CN=Tele-Drive Self-Signed` 自签代码签名证书，并通过临时 Tauri `--config` 注入 `bundle.windows.signCommand`：Tauri 在打包时签名桌面主程序、NSIS 安装器和嵌入卸载器；脚本随后为输出目录中的便携版 `Tele-Drive.exe` 与 CLI 副本补签，并把公钥证书导出到 `release/v<version>/tele-drive-self-signed.cer`。所有 Authenticode 签名在计算 `SHA256SUMS.txt` 和更新清单之前完成；签名命令会跳过第三方 TDLib/OpenSSL DLL 与 NSIS 插件，只签本项目自身构建的主程序、安装器、卸载器和 CLI。也可用 `-CertificateThumbprint` 指定 `Cert:\CurrentUser\My` 中其他代码签名证书。

```powershell
# 首次生成签名材料时使用独立安全目录；后续构建沿用原密钥。
cargo run -p tele-drive-cli -- release-keygen --private-key .local\release-private-key.json --public-key .local\release-public-key.json
pwsh -File scripts\package-release.ps1 -SigningKey .local\release-private-key.json -BaseUrl https://releases.example.com/tele-drive -SelfSign
.\release\v0.1.17\tele-drive-0.1.17-x64-cli.exe update-check --manifest .\release\v0.1.17\tele-drive-update.json --public-key .\release\v0.1.17\release-public-key.json --current-version 0.1.17 --artifact-dir .\release\v0.1.17
```

### 本地自签 Authenticode 签名（起步阶段）

本地测试可只使用自签证书，不需要购买 CA 证书：

```powershell
pwsh -File scripts\self-signed-cert.ps1            # 创建/复用证书并导出 .local\code-signing\tele-drive-self-signed.cer
pwsh -File scripts\self-signed-cert.ps1 -Trust     # 让当前用户信任证书（按 Windows 安全警告对话框确认）
pwsh -File scripts\self-signed-cert.ps1 -Untrust   # 取消当前用户信任
pwsh -File scripts\self-signed-cert.ps1 -Force -Trust  # 重新生成证书并信任
pwsh -File scripts\code-sign.ps1 -Path .\Tele-Drive.exe  # 手动签名单个文件
```

- 自签证书私钥不可导出，保存在当前用户证书存储；公钥证书导出到 `.local/code-signing/tele-drive-self-signed.cer`。`-Trust` 将证书装入当前用户的 `Root` 与 `TrustedPublisher`，Windows 会弹出一次安全警告对话框，需手动确认；该操作只影响当前用户，可用 `-Untrust` 移除信任。
- `scripts\code-sign.ps1` 使用 Windows SDK 的 `signtool.exe`（可用 `TELE_DRIVE_SIGNTOOL` 指定路径），以 SHA-256 摘要和 RFC 3161 时间戳（默认 DigiCert `http://timestamp.digicert.com`）签名；离线时可用 `-NoTimestamp`。
- 自签签名只在显式信任该公钥证书的机器上验证为 `Valid`。其他机器或公开用户仍会看到未知发布者或未受信任证书，因此自签只适合本机测试和起步阶段。公开分发前应改为 CA 证书、SignPath Foundation 或云签名服务，并保持私钥与令牌不进入仓库。



更新清单只接受 HTTPS 更新源（回环 HTTP 仅用于本地测试），重定向终址也会复查；清单包含版本、渠道、发布时间、说明与产物列表，每个产物固定 `kind`、`name`、`platform`、`sha256`、`size` 与可选 `url`。`update-fetch` 把未完成内容写入 `<name>.part`，中断后用 `Range` 续传并校验 `Content-Range`，完成后验证精确大小与 SHA-256 再原子改名；已存在且摘要一致的文件直接复用，不一致则拒绝覆盖。`update-install`（桌面 `update_install`）在验证签名、版本与摘要后仅启动 `installer` 类型产物：Windows 以分离进程启动，`--silent` / 桌面按钮传入 NSIS `/S /UPDATE /R`（`/UPDATE` 表示覆盖现有安装并保留数据/快捷方式，`/R` 使安装成功后重启新版本），桌面端启动后退出应用；已是最新版本、摘要不符或非安装器产物时拒绝启动，`--no-launch` 可只下载校验。桌面端“设置 → 更新”可保存清单地址/路径与受信任公钥文件，手动检查或在启动时静默检查；检查本身只提示签名验证通过的新版本。“下载更新（支持续传）”调用桌面 `update_fetch`，只下载并校验到仓库 `updates/`，中断后保留 `.part` 并在再次点击时通过 `Range` 续传；“下载并安装更新”按钮需黄色风险确认后才会下载并启动安装器。

NSIS 安装包按当前用户安装到独立程序目录，TDLib 运行时位于安装目录的 `tdlib/` 子目录，Microsoft Visual C++ 2015–2022 Redistributable (x64) 与可选的 WinFsp 需由用户另行安装（应用登录/挂载流程、安装器和便携包说明会提醒，设置中保留 WinFsp 版权与仓库链接）；便携 ZIP 把 `tdjson.dll` 及依赖 DLL 放在 `Tele-Drive.exe` 同目录，不再附带 `winfsp/` 目录。桌面端登录时按“显式路径 → 界面设置 → `TELE_DRIVE_TDLIB` → 可执行文件同目录 `tdjson.dll` → 同目录 `tdlib/tdjson.dll` → 资源目录候选”的顺序解析 TDLib，安装包和便携包无需手工填写路径即可使用随包运行时。诊断导出同样探测随包 TDLib。卸载不删除 `%APPDATA%\com.teledrive.desktop` 下的仓库、暂存、同步状态、保险库与设置（交互式卸载勾选“删除应用程序数据”时由安装器一并清理；静默卸载保持用户数据），也不卸载用户自行安装的系统级 WinFsp；完整发布边界与验证记录见 [验证范围](VALIDATION.md)。

### NSIS 安装路径、覆盖升级与卸载清理

- `src-tauri/tauri.conf.json` 的 `bundle.windows.nsis.template` 指向 `src-tauri/nsis/installer.nsi`（基于 Tauri CLI 2.11.5 模板的本地修订），并配置 `installerHooks: nsis/hooks.nsh` 与中英文自定义语言文件 `nsis/languages/*.nsh`。
- 安装路径规范化：`.onInit`、目录选择完成后的 `NSIS_HOOK_PREINSTALL` 及旧版卸载路径调用共用 `NormalizeTeleDriveInstallDir`；把 `/` 归一为 `\`、去除首尾空格/换行/引号与末尾分隔符、校验 `X:\...` 本地绝对路径并检查固定磁盘类型；根目录及 `$WINDIR`、`$SYSDIR`、`$PROGRAMFILES*`、`$LOCALAPPDATA`、`$APPDATA`、`$PROFILE` 等共享/系统目录一律回退到默认 `%LOCALAPPDATA%\Tele-Drive`。规范化后的路径写入 `HKCU\Software\Tele-Drive\Tele-Drive`、卸载登记与卸载器，升级时复用该路径。
- 覆盖升级：图形界面检测到旧版本时默认选中“覆盖安装（保留用户数据，不先卸载）”，也可手动选择“先卸载旧版本再安装”；静默/自动更新使用 `/S /UPDATE /R`。`NSIS_HOOK_PREINSTALL` 在已停止运行中的旧实例后按安装清单覆盖文件，保留目录内清单以外的文件。
- 卸载清理：安装器按清单删除 `tdlib/` 中的随包资源，删除根文件并仅在目录为空时移除安装目录（不删除用户自定义目录中的无关文件）；非更新模式下删除 `HKCU\Software\Tele-Drive`（含安装路径与安装器语言）、`HKCU\...\Uninstall\Tele-Drive`、`HKCU\...\Run\TeleDriveDesktop` 与旧值 `Tele-Drive`，以及开始菜单/桌面快捷方式和 AppUserModelId。`%APPDATA%\com.teledrive.desktop` 默认保留，交互式卸载的“删除应用程序数据”复选框会同时移除 `%APPDATA%` 与 `%LOCALAPPDATA%` 下的 `com.teledrive.desktop`。

## 脱敏活动日志

CLI 每次命令执行和桌面后台任务结束时会向仓库 `logs/activity.jsonl` 追加一条结构化脱敏记录，仅包含时间、级别、操作名（如 `cli.sync-run`、`desktop.upload`）、结果（`ok`/`failed`/`cancelled`）和稳定错误码；不写入命令参数、路径、凭据、服务器错误文本或会话数据。日志达到 1 MiB 时轮换为 `activity.1.jsonl`，仓库目录不存在时不会为只读诊断创建仓库。

```powershell
.\target\debug\tele-drive.exe logs-tail --limit 50
.\target\debug\tele-drive.exe logs-export --limit 200 --output .\activity-log.json
```

桌面端“设置 → 诊断 → 查看活动日志”读取最近 100 条并展示；导出文件格式为 `tele-drive-activity-log`，拒绝覆盖已有文件。`logs-tail` / `logs-export` 自身不追加日志记录。

## TDLib 诊断

```powershell
.\target\debug\tele-drive.exe doctor
.\target\debug\tele-drive.exe doctor --tdlib "$PWD\.local\tdlib\extracted\tdlib\bin\tdjson.dll"
.\target\debug\tele-drive.exe tdlib-check --tdlib "$PWD\.local\tdlib\extracted\tdlib\bin\tdjson.dll"
.\target\debug\tele-drive.exe diagnostics-export --output .\tele-drive-diagnostics.json
```

诊断验证原生库版本和计划接入的 C ABI 入口。它不创建 Telegram 会话，不请求验证码，也不连接 Telegram。`status=loaded` 只说明 DLL 可以加载。

`tdlib-check` 进一步创建原生客户端，确认初始状态要求提供应用参数，然后请求关闭并等待关闭确认。它不传入应用凭据或数据库参数，尚未验证账号登录。

## 登录前网络配置与检测

CLI 使用数据目录中的 `network.json` 保存连接方式。不存在配置时使用直连。支持 `direct`、`socks5`、HTTP CONNECT 的 `http` 和 `mtproto`。配置只作用于 Telegram，不改系统代理。网络命令不创建本地文件仓库或账号会话。

下例端口仅为示例，应使用实际代理端口。PowerShell 中文输出编码见[多语言说明](I18N.md)。

```powershell
'{"mode":"socks5","server":"127.0.0.1","port":1080}' | .\target\debug\tele-drive.exe network set
.\target\debug\tele-drive.exe network show
.\target\debug\tele-drive.exe network check --timeout 10
.\target\debug\tele-drive.exe network check --tdlib "$PWD\.local\tdlib\extracted\tdlib\bin\tdjson.dll" --timeout 10
```

`set` 从标准输入读取最多 16 KiB JSON，校验通过后替换配置。无效内容不会覆盖既有设置。`show` 输出连接方式、端点和是否需要认证，不输出凭据或环境变量引用名。

需要用户名密码时，配置仅保存环境变量名称。实际秘密由程序运行时读取，不接受 JSON 中的明文 `password` 或 `secret` 字段。

```json
{
  "mode": "http",
  "server": "127.0.0.1",
  "port": 8080,
  "username_env": "TELE_DRIVE_PROXY_USERNAME",
  "password_env": "TELE_DRIVE_PROXY_PASSWORD"
}
```

MTProto 配置使用 `mode` 为 `mtproto`，同时提供 `server`、`port` 和 `secret_env`。引用的变量需要由启动环境提供。当前没有代理秘密的持久化凭据存储或交互式设置界面。TDLib 自身可能在会话数据库中持久化已添加的代理信息，会话目录按认证材料管理。

恢复直连时执行以下命令。登录会显式禁用 TDLib 已保存的代理，代理失败时不会自动转为直连。

```powershell
'{"mode":"direct"}' | .\target\debug\tele-drive.exe network set
```

检测结果分别报告以下范围。

- `proxy_endpoint` 检查 DNS 和 TCP 可连接性，成功时返回使用的 IP 地址。直连模式为 `not_applicable`。
- 指定 `--tdlib` 且代理端点可达时，`telegram` 使用隔离临时目录和占位应用参数初始化 TDLib，再执行 `testProxy`。不读取既有账号会话，不请求验证码，不进行账号认证。测试固定使用数据中心编号 2，不能代表所有媒体路径。
- `telegram.status=passed` 只表示该代理上的一次 Telegram 测试请求成功。`media_transfer_tested` 和 `update_download_tested` 仍为 `false`。
- 直连模式下目前不执行 Telegram 连接检测，`telegram` 返回 `not_tested`。未提供原生库或端点失败时同样明确跳过。

`--timeout` 范围为 1 至 60 秒，分别用于端点检测和原生请求，原生初始化额外允许 5 秒，客户端关闭最多等待 10 秒。结果 JSON 中的 `failed`、`timeout` 或 `not_tested` 需要由调用方检查。命令正常生成诊断结果时退出码为 0，配置或原生调用异常时非零。

固定 TDLib 版本的 `addProxy` 使用嵌套的 `proxy` 对象，返回 `addedProxy`。配置请求在初始化参数前排队，认证流程等待配置确认后才处理手机号、二维码及其他认证步骤。连接状态更新以本地化文字输出到标准错误。

可选原生回归测试只连接本地测试监听器，验证普通 TCP 端口不被误判为 Telegram 代理。默认测试会跳过该入口，准备原生库后可以单独运行。

```powershell
$env:TELE_DRIVE_TEST_TDLIB = "$PWD\.local\tdlib\extracted\tdlib\bin\tdjson.dll"
cargo test -p tele-drive-cli native_proxy_check -- --ignored
Remove-Item Env:TELE_DRIVE_TEST_TDLIB
```

## Telegram 交互登录

在交互式终端中执行以下命令。先构建最新版 CLI。

```powershell
cargo build -p tele-drive-cli
.\target\debug\tele-drive.exe login --tdlib "$PWD\.local\tdlib\extracted\tdlib\bin\tdjson.dll"
```

程序以隐藏输入依次读取 `api_id`、`api_hash` 和本机 Telegram 会话数据库口令。前两项也可以从 `TELE_DRIVE_API_ID`、`TELE_DRIVE_API_HASH` 环境变量读取，程序不会自动加载 `.env`。凭据不作为命令行参数传入，也不输出到诊断结果。

键入与粘贴都不显示字符或星号，粘贴一次后按 Enter。当前没有单独的粘贴成功提示。只有手机号、验证码和两步验证密码的可重输步骤才自动重试，初始化或二维码请求失败不会重复发送原请求冒充重新输入。

默认在终端显示二维码，在手机 Telegram 的设备设置中扫码确认。如果账号要求两步验证，会继续提示隐藏输入密码。使用手机号方式时增加 `--phone`。

```powershell
.\target\debug\tele-drive.exe login --tdlib "$PWD\.local\tdlib\extracted\tdlib\bin\tdjson.dll" --phone
```

会话数据库存放在数据目录的 `telegram/database`，下载目录预留在 `telegram/files`。数据库口令通过 TDLib 的数据库加密参数传入，不保存到磁盘，下次运行需要输入相同口令。数据库口令与 Telegram 两步验证密码分别提示。

登录成功后输出用户标识和完成状态，随后正常关闭客户端并保留会话。邮箱验证、账号注册和付费验证步骤暂未实现，遇到这些状态会明确失败。限流错误不会自动重试。普通认证输入错误最多提供三次重新输入机会。

认证替身测试覆盖状态处理、验证码重试、二维码刷新、两步验证和既有会话。

## Telegram 单文件传输验证入口

`telegram-upload`、`telegram-reconcile` 和 `telegram-download` 用于 M0 单文件验证，复用已有网络配置与交互认证。已通过真实账号收藏夹的单文件测试，尚未接入本地持久化任务引擎。上传会向明确指定的会话发送一条普通文件消息，需要使用测试文件与测试会话。目标为当前账号时先通过 `createPrivateChat` 加载收藏夹会话。

```powershell
$library = "$PWD\.local\tdlib\extracted\tdlib\bin\tdjson.dll"
$chat = Read-Host "测试会话 ID"
.\target\debug\tele-drive.exe telegram-upload --tdlib $library --chat $chat .\test.bin --receipt .\upload-receipt.json
$receipt = Get-Content -LiteralPath .\upload-receipt.json -Raw | ConvertFrom-Json
.\target\debug\tele-drive.exe telegram-download --tdlib $library --chat $receipt.chat_id --message $receipt.message_id --sha256 $receipt.sha256 .\restored-test.bin
```

`chat` 示例必须替换为账号实际可访问且可写入的测试会话标识。当前发送使用 `topic_id: null` 到默认会话，不创建群组、频道或话题。固定 TDLib 1.8.61 头文件已有论坛话题接口定义，当前 CLI 已接入只读检查，话题发送仍待实现。

### 论坛会话只读检查

```powershell
.\target\release\tele-drive.exe telegram-forum-inspect `
  --tdlib "$PWD\.local\tdlib\extracted\tdlib\bin\tdjson.dll" `
  --chat $chat --max-pages 10
```

命令复用交互登录、加密会话和显式代理配置。检查指定会话的类型，超级群会进一步查询论坛状态、关联会话、消息自动删除秒数、当前成员状态、管理员权限及默认与受限权限。权限字段保留原始作用域，未把默认权限推算成当前用户一定可发送。仅管理员可获得的新成员历史可见性字段对其他成员输出 `null`。结果省略邀请链接、成员列表和聊天消息正文。

话题列表使用服务端返回的三个游标字段继续请求，短页继续翻页，重叠条目按话题标识去重。只有读到空页才设置 `topics_exhausted=true`，达到页数上限或游标循环时保留 `false`，并用 `topics_stop_reason` 说明原因。会话、超级群和话题标识以十进制字符串输出。列表在分页期间可能变化，结果仅代表本次观察范围。

该入口调用 `getChat`、`getSupergroup`、`getSupergroupFullInfo` 和 `getForumTopics`，不创建或修改群组、话题及消息。真实收藏夹与创建者身份下的私密论坛检查均已通过。

### 初始化论坛存储空间

```powershell
.\target\release\tele-drive.exe telegram-space-init `
  --tdlib "$PWD\.local\tdlib\extracted\tdlib\bin\tdjson.dll" `
  --receipt .\space.json
```

首次执行创建一个独立私密超级群，再启用论坛。命令将当前账号、完整操作标识、群标识和状态保存到回执，后续使用同一路径复用空间。`prepared` 表示尚未提交创建，`creating` 表示已保存创建意图，`configuring` 表示群标识已保存，`ready` 表示完成论坛检查。每次打开核对所有权、私密设置、无关联频道、操作标识说明和自动删除关闭状态。

若创建确认丢失，命令先进行服务端搜索，再加载主会话列表的至多 100 个会话并合并本地搜索，唯一匹配后再核对完整身份。未找到、搜索触及结果上限或存在多个同名对象时保留回执并报告不确定，不自动提交第二次创建。更深会话列表与归档空间的自动查找仍有限制。保留回执是恢复该空间的必要条件，新回执路径表示新空间。

### 创建顶层目录话题

```powershell
.\target\release\tele-drive.exe telegram-space-topic `
  --tdlib "$PWD\.local\tdlib\extracted\tdlib\bin\tdjson.dll" `
  --receipt .\space.json '文档'
```

命令要求已有空间回执，复核空间身份后在该论坛创建顶层话题，并在同一回执的 `directories` 中持久化稳定目录标识和话题 ID。重复执行复用已有映射，名称不区分大小写，不接受嵌套路径，名称上限为 80 字符。当前远端标题附带 24 位操作标记，供确认丢失后重新定位，尚未提供隐藏标记的远端索引。

创建前先完整扫描话题，短页继续翻页，仅到空页才确认本次列表结束。已提交但结果不确定时只核对已有话题，未找到不会再次创建。已有话题被删除、关闭或改名时保留回执并报告异常，不替换话题，也不自动重新打开。嵌套目录索引与目录改名仍待实现。

### 上传到目录话题

```powershell
.\target\release\tele-drive.exe telegram-space-upload `
  --tdlib "$PWD\.local\tdlib\extracted\tdlib\bin\tdjson.dll" `
  --space .\space.json --directory '文档' `
  --receipt .\document-upload.json .\document.pdf
```

该命令只使用已有的 `ready` 目录映射。上传回执记录空间、目录和话题 ID，认证账号须匹配空间账号。发送前检查目标群自动删除关闭、话题 ID 与标题一致且话题可用。准备后失败会保留暂存，可以用 `telegram-reconcile --resume-prepared` 重新校验目标后继续。提交后确认丢失使用 `telegram-reconcile` 核对原消息，找不到编号时扫描已记录话题历史，匹配结果必须属于同一话题。下载使用现有 `telegram-download` 的群、消息编号及 SHA-256 参数。

当前入口上传一个文档，尚未将逻辑文件路径发布到远端目录索引。保留上传回执才能定位文件，空间回执中的目录映射本身不构成完整文件清单。

### 多片目录上传

```powershell
.\target\release\tele-drive.exe telegram-space-multipart-upload `
  --tdlib "$PWD\.local\tdlib\extracted\tdlib\bin\tdjson.dll" `
  --space .\space.json --directory '文档' --remote-part-size 8388608 `
  --receipt .\multipart-directory.json .\large-file.bin
```

所有内容分片和清单均发往同一映射话题。父回执保存目录目标，各子回执保存相同的空间、目录、话题和账号约束。再次执行相同命令继续原操作，传入不同目录或分片大小会拒绝恢复。下载沿用 `telegram-multipart-download`。该入口默认 8 MiB 是当前实验参数，生产大小仍未确定。

### 本地目录索引

桌面端“新建文件夹”会直接调用核心的 `create_directory` 写入同一张本地目录表，路径限制与 CLI `mkdir` 一致：拒绝 Windows 保留名称、非法字符、超长组件和以点或空格结尾的名称，重复创建返回既有标识。它只影响本地索引，不创建 Telegram 群组或话题。

`cache` 只读统计应用多片下载缓存，`cache --budget-bytes 1073741824` 按最旧工作区优先清理到指定限额。清理取得每个工作区锁后仅删除已知清单和完整内容分片，忙碌工作区跳过，结果报告 `budget_met`。它不处理 TDLib 自有文件缓存、上传暂存、本地内容块或未知文件，不提供后台自动配额。桌面端清理复用 `tele_drive_core::cache` 的同一实现，不再维护第二套文件名判断。

`cache-policy --download-budget-bytes 1073741824 --tdlib-budget-bytes 2147483648 --upload-staging-max-age-seconds 2592000` 设置成功会话操作结束时执行的策略；新增的 `--upload-staging-budget-bytes`、`--trash-max-age-seconds`、`--trash-max-bytes` 和 `maintain` 命令见“统一清理维护”。TDLib 部分通过 `optimizeStorage` 限制文档缓存，应用下载部分复用工作区限额清理。多片上传暂存只在确认清单已发布后写入清理标记，自动回收验证操作标识、清单摘要、工作区锁和所有文件名；未确认、未知、活动或损坏工作区不会删除。未指定的字段会停用相应策略。

清理后重新扫描当前缓存用量再计算 `budget_met`，`removed_bytes` 记录实际删除的逻辑字节数。扫描允许下载进程删除已完成缓存，统计属于观察时点的结果，活动下载继续增长时不保证后续始终低于限额。

```powershell
.\target\release\tele-drive.exe mkdir '/资料/空目录/子目录'
.\target\release\tele-drive.exe directories
.\target\release\tele-drive.exe move-directory '/资料' '/归档/资料'
```

目录与文件索引保存在 SQLite 中，空目录可跨进程保留。创建文件或移动文件会补齐父目录。目录移动在一个事务内更新目录、文件和已完成文件任务路径，保留标识与内容块，目标子树须未占用，源树有活动任务时拒绝移动。

仓库首次打开自动迁移 schema：版本 2 补齐目录，版本 3 增加远端索引与话题映射，版本 4 增加可写暂存表，版本 5 增加回收站表，版本 6 增加导入引用表，版本 7 为导入引用增加已验证下载摘要与下载时间列，版本 8 增加同步配置、基线、运行与差异记录表，版本 9 增加同步删除墓碑与同步游标表，版本 10 增加版本化同步事件表，版本 11 增加账号迁移任务与源/目标映射表，版本 12 增加同步配置每日墙钟时间列、后台快照监视配置表、周期性联合审计配置表与审计运行/告警历史表，版本 13 为远端版本表增加 `encrypted` 标记列。迁移和版本号更新在同一事务中提交，未来未知版本拒绝打开；旧版程序不支持较新的 schema。WinFsp 可写盘会展示目录与暂存覆盖层。该本地目录表尚未和 Telegram 话题映射或远端索引统一。

### 便携恢复引用包

```powershell
.\target\release\tele-drive.exe recovery-export --output .\recovery.json `
  .\document-upload.json .\multipart-directory.json
.\target\release\tele-drive.exe recovery-inspect .\recovery.json
.\target\release\tele-drive.exe recovery-restore `
  --tdlib "$PWD\.local\tdlib\extracted\tdlib\bin\tdjson.dll" `
  .\recovery.json .\restored
```

导出只接收 `uploaded` 回执，包含群、消息或清单编号及摘要，省略账号、凭据、会话和本机暂存路径。包本身不包含文件内容，不加密也不签名，需要自行保管。恢复依赖登录账号仍有远端访问权限，完整内容下载并校验后才发布。已有同名普通文件必须符合内容摘要才复用，损坏文件、链接或其他类型拒绝覆盖。包中名称使用 `recovered-000001.bin` 等生成名称，当前尚未保留原始目录树和文件名，也不作为独立内容备份。

恢复包限制为 8 MiB、最多 10,000 项，路径穿越、Windows 保留名称和重复输出名称会拒绝。每个文件独立提交，已经完成的文件可在重新运行时校验复用，多片缓存也会保留。

单文件远端读取失败时继续处理其他条目，返回 `partial` 和 `failed_files`。目标目录中的 `.tele-drive-recovery-report.json` 保存处理进度及最终成功、失败清单，诊断省略原生服务端私密文本。目录锁阻止同时恢复到同一目标。部分恢复会在输出完整报告后返回非零退出码，同时报告 `error.recovery_partial`，便于无人值守调用识别未完成结果。

会话初始化或关闭失败时，报告标记为 `interrupted`，保留最近的逐文件结果和待处理名称。重试先校验已完成文件，再处理剩余引用。

中断处理使用内存中最近成功保存的进度，不通过恢复包读取器重新加载报告。报告包含诊断信息，允许超过恢复包的 8 MiB 输入上限。进行中和中断报告中的逐文件失败与最终报告一致，使用顶层 `status: "failed"` 及 `diagnostic` 字段。

多片恢复包的整文件摘要必须与已校验的远端清单一致，不一致时在内容分片下载前拒绝该文件，失败列入报告。已有目标损坏、目标类型冲突或父目录不可用也按文件记录失败并继续其他条目，原有目标不会覆盖。下载完成后的最终复核失败同样记录在逐文件报告中。

显式目录创建失败按目录记录并继续其他路径，报告的 `directories` 包含各目录的 `ready` 或 `failed` 状态，`failed_directories` 统计失败目录数。文件或目录存在任何失败时整体返回 `partial` 和非零退出码。目录失败不会计入 `failed_files`，仅恢复空目录也遵循此规则。

`account-state` 显示最近 TDLib 会话收到的授权、冻结和访问拒绝状态。原生服务文本与申诉链接不写入状态文件，授权恢复也不会覆盖冻结状态。它反映最后一次观测，不保证实时；特定账号冻结流程仍待受限账号验证。

便携索引可用 `catalogue-import-local` 与 `catalogue-export-local` 和 schema 3 SQLite 目录、远端历史版本和话题映射合并。冲突在事务内整体回滚。空间回执可重放映射，SQLite 中稳定目录 ID 的当前路径优先，移动目录不会改写 Telegram 话题或消息引用。`catalogue-discover --tdlib TDJSON.dll --chat $chat --output catalogue.json` 在明确指定的聊天中按页扫描最新带类型标记的索引快照，校验发布账号、摘要与目录数据后原子写出。扫描预算耗尽、损坏或无匹配时不输出文件，不回退到未验证的较旧快照。

### 文件引用索引与版本

```powershell
.\target\release\tele-drive.exe catalogue-add --catalogue .\catalogue.json `
  --receipt .\document-upload.json '/文档/report.pdf'
.\target\release\tele-drive.exe catalogue-list .\catalogue.json
.\target\release\tele-drive.exe catalogue-export .\catalogue.json --output .\latest-recovery.json
```

索引按逻辑路径登记已确认的远端引用，重复登记相同引用保持原版本，同一路径登记不同引用递增版本并保留历史。索引文件通过写锁与原子替换更新，拒绝文件与父子路径冲突。当前索引是单机管理的便携 JSON 文件，通过显式命令发布 Telegram 快照，尚未自动同步，也尚未和 SQLite 目录表统一。

索引最新版本导出为第 2 版恢复包，保留登记的目录路径和文件名，第 1 版回执直接导出的生成文件名仍兼容。恢复时逐级检查父目录，拒绝经过链接或普通文件创建子目录，拒绝重复路径及文件作为另一文件父目录的包。运行 `catalogue-directories catalogue.json` 可将当前数据目录中 SQLite 目录表的路径合并到索引，包括空目录，随后导出与发布的快照会保留这些路径。目录路径恢复不会保留原 SQLite 数字 ID，话题映射仍需空间回执。

`catalogue-move --catalogue catalogue.json /文档/old.bin /归档/new.bin` 原子更新该文件全部版本的逻辑路径，保留远端消息引用，无需重新上传内容。它不修改 SQLite 目录和 Telegram 话题。移动后重放原 `telegram-store` 操作回执会按相同远端引用找到已有登记，返回当前路径，不恢复旧路径。新的逻辑上传操作使用新回执。

源路径为目录时，同一命令移动其全部文件版本和已登记空目录。目标子树必须未占用，不能移动到源目录内部。大小写调整保留版本及引用，路径长度或冲突检查失败时不替换原索引。这一入口只修改便携索引，SQLite 目录树仍通过 `move-directory` 单独管理。

`catalogue-export catalogue.json --output historical.json --path /归档/new.bin --file-version 1` 可只导出一个历史版本，然后使用 `recovery-restore` 恢复。`--path` 与 `--file-version` 必须成对提供，未提供时导出所有文件的最新版本及空目录。目录或文件移动后使用当前逻辑路径选择历史版本。

同一路径重放已登记的旧上传回执时，返回其原历史版本，不追加新版本，也不改变最新版本选择。恢复包写出前检查序列化后的 8 MiB 上限，超过限额不发布目标文件。

### 索引快照发布与取回

统一上传入口 `telegram-store --space space.json --catalogue catalogue.json --receipt upload.json --path /文档/子目录/file.bin source.bin` 会使用路径首段对应的已有目录话题，完成多片上传后自动登记逻辑路径及版本。旁路 `.store.json` 记录绑定的路径与索引位置，重复执行复用同一上传回执。若上传已完成但索引登记中断，再运行可补登记，不重新提交已确认分片。索引快照仍须显式发布。

```powershell
.\target\release\tele-drive.exe catalogue-publish `
  --tdlib "$PWD\.local\tdlib\extracted\tdlib\bin\tdjson.dll" `
  --chat $chat --receipt .\catalogue-publication.json .\catalogue.json
.\target\release\tele-drive.exe catalogue-fetch `
  --tdlib "$PWD\.local\tdlib\extracted\tdlib\bin\tdjson.dll" `
  --receipt .\catalogue-publication.json --output .\recovered-catalogue.json
```

发布复制一个已验证的索引快照，随后沿用单文件上传回执及中断核对机制。取回需要已确认的发布回执，下载先通过摘要校验，再验证索引格式，最后发布到新路径。该机制不自动选择最新快照，外部保存的发布回执仍是恢复入口。后续可从取回的索引导出恢复包再恢复文件，不依赖原 SQLite 文件索引。

上传先保留一份完整本地暂存，比较源文件复制前后元数据与摘要，然后以该暂存内容为发送依据，使用有界内存。暂存占用约一个源文件大小，远端显示的文件名当前来自内部暂存名。回执记录摘要、大小和十进制字符串形式的会话与消息标识，收到临时消息编号时也会记录。

上传确认成功后回执为 `uploaded`，并清理此次暂存。状态不确定或异常时保留回执和暂存，进程异常退出也保留已进入发送阶段的暂存。回执文件和导出目标均要求使用新路径。

### 核对中断上传

第 2 版回执保存唯一 `operation_id`，文件消息说明中携带该标识、大小和摘要。重新启动后可运行以下命令。

```powershell
.\target\debug\tele-drive.exe telegram-reconcile --tdlib $library --receipt .\upload-receipt.json --max-pages 10
# Retry an already-recorded failed message only when TDLib permits it now.
.\target\debug\tele-drive.exe telegram-reconcile --tdlib $library --receipt .\upload-receipt.json --retry-failed
# Resume a validated prepared checkpoint explicitly.
.\target\debug\tele-drive.exe telegram-reconcile --tdlib $library --receipt .\upload-receipt.json --resume-prepared
```

核对先检查账号身份和已有消息编号，编号失效时从最近历史记录向前查找，每页最多请求 100 条。短页和包含上页末条的重叠页会继续翻页，`--max-pages` 默认 10、允许 1 至 100。此上限约束扫描请求数，历史范围外仍可能存在结果，`history_exhausted` 和 `scanned_pages` 记录本轮扫描范围。只在匹配发送者、会话、操作标识、摘要说明和文档长度后修复回执，内容完整性仍需下载后验证。

| 返回状态 | 含义与后续行为 |
| --- | --- |
| `prepared` | 尚未进入发送阶段，校验暂存；默认保留并返回 `retain_staging_not_submitted`，添加 `--resume-prepared` 后复用原暂存继续发送 |
| `uploaded` | 已找到已完成消息，或等待原 pending 消息完成，保存最终消息编号 |
| `waiting_retry` | 已找到明确失败的消息，记录 `can_retry`、`retry_after_seconds` 和可用时的错误码，保留暂存 |
| `unresolved` | 本轮查找范围内无法确认，保留暂存，可再次核对 |

默认核对不调用 `sendMessage` 或 `resendMessages`。原 pending 消息由 TDLib 原队列接续，核对命令观察其完成结果。添加 `--resume-prepared` 后，只发送通过暂存路径、大小和摘要校验的 `prepared` 回执，并复用原操作标识。添加 `--retry-failed` 后，只对现有回执匹配且 TDLib 标记可重发、等待时间为零的失败消息调用 `resendMessages`，不会新建文件消息。其他失败继续保留为 `waiting_retry`。重复重试命令可能再次调用 TDLib，因此仅在有意请求重试时使用。核对成功后也保留此前暂存，后续统一清理策略尚待实现。第 1 版回执缺少操作标识，自动核对会明确拒绝，已有上传回执仍可提供消息编号用于下载。

同一回执由操作系统文件锁串行更新，进程退出后锁自动释放。新回执以不覆盖方式原子创建，后续原子替换遇到 Windows 共享或访问冲突时最多尝试 20 次，间隔 10 毫秒。传输开始前先保留 `preparing` 回执，此阶段尚无可信源摘要，恢复时会标为准备未完成且要求重新提供源文件。`prepared` 状态则会校验已完成暂存的大小和摘要。核对无结果和待重试状态以 JSON 返回，进程成功退出仅表示核对命令执行完成，应检查 `status` 判断上传是否已完成。

下载核对会话、消息、文件标识、完成状态、长度与 SHA-256，全部通过后才发布目标文件，不覆盖已有文件。`cache_present_before_request` 标记是否已存在完整本地文件，`cold_download_verified` 当前固定为 `false`。要验收冷恢复，需要另行使用新会话与空缓存验证，当前不会主动删除用户缓存。

每个传输等待阶段最多 600 秒，超时后不自动重试发送。发送成功后的回执更新或客户端关闭仍可能失败，需要按回执与实际远端结果核对。回执替换与文件刷新已有实现，Windows 断电下目录项持久性尚未验证。

## 远端分片计划入口

### Telegram 多分片验证

```powershell
$library = "$PWD\.local\tdlib\extracted\tdlib\bin\tdjson.dll"
$chat = Read-Host "测试会话 ID"
.\target\release\tele-drive.exe telegram-multipart-upload --tdlib $library --chat $chat .\test.bin --receipt .\multipart.json --remote-part-size 8388608
$receipt = Get-Content -LiteralPath .\multipart.json -Raw | ConvertFrom-Json
.\target\release\tele-drive.exe telegram-multipart-download --tdlib $library --chat $chat --message $receipt.manifest_message_id --sha256 $receipt.manifest_sha256 .\restored.bin
```

会话示例需替换成可写测试会话。当前入口采用 4 MiB 本地校验块，远端大小参数按整块分组。示例 8 MiB 仅为 M0 实验参数，CLI 默认 1 GiB 也属于实验目标，生产参数尚未确定。

上传先将源文件处理为本地内容寻址块，再逐片物化和发送，全部确认后发送 JSON 清单。主回执、每片 `.part-000000.json` 回执与 `.manifest.json` 清单回执均持久化。使用原主回执重复运行上传命令即可恢复，源参数在已有回执时不再重新读取。结果未知先按原操作标识核对，不自动重发；子回执缺失且曾进入发送阶段会停止。单片明确失败后可用已有 `telegram-reconcile --retry-failed` 处理子回执，再运行多片入口。

恢复需保留本地数据目录和回执，主回执绑定账号及目标会话。换源上传应使用新回执。`uploaded` 表示分片和清单均确认，未表示目录操作发布或冷恢复校验通过。原文件、本地内容块、TDLib 文件缓存、保留分片暂存可能同时占用空间，当前不自动清理暂存或提供磁盘预算。

下载入口只需要目标会话、远端清单消息编号和清单摘要，不依赖本地上传主回执或内容块。下载清单后依次校验各片摘要与长度，流式重组并校验整文件摘要，全部成功才发布新目标。完整清单与已校验分片保存在数据目录 `telegram/downloads` 下，按会话、清单消息和清单摘要隔离，并用文件锁串行化。重试时会复用完整有效的缓存分片，损坏缓存会重新下载，失败时不发布或覆盖目标。发布成功后会尝试清理缓存数据，保留空目录与锁文件。实际 CLI 进程在首个 8 MiB 分片校验后被结束，重启后成功复用缓存并完成重组。单个分片传输进行中的进度由 TDLib 管理，尚未单独验证其进程退出后的恢复行为。

多片下载命令的 `--sha256` 参数是远端清单文件的摘要，即上传回执中的 `manifest_sha256`，整文件摘要从已验证清单中读取。

### 代理中继中断验证

开发回归可使用 `scripts/verify-network-interruption.py` 在本机临时中继上传流量，并在指定分片的持久回执进入 pending 后切断已有代理连接。恢复中继后，验证器检查主操作与分片操作标识、既有确认编号、最终清单和上传状态。中继只监听 `127.0.0.1`，上游地址由 `--upstream-port` 指定，不记录文件内容。

运行 `python scripts/verify-network-interruption.py --help` 查看接口。仅在隔离的测试环境中使用经授权的测试数据。
脚本自测：`python -m unittest discover -s scripts/tests -v`。

### 本地计划与物化

已完成的本地文件可以先生成远端分片计划并物化每个已校验分片，不连接 Telegram：

```powershell
.\target\debug\tele-drive.exe remote-plan /remote.bin `
  --operation aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa `
  --remote-part-size 1073741824 `
  --materialize-dir .\remote-parts
```

`remote-plan` 校验本地文件清单和内容寻址块，输出第 1 版 `RemoteFileManifest`。`--materialize-dir` 会将每个远端分片流式写成 `part-000000.bin` 等暂存文件，目标已存在或摘要不匹配时失败。该入口只建立应用层计划，不发送 Telegram 消息。实际 Telegram 分片传输通过 `telegram-multipart-upload` 与 `telegram-multipart-download` 执行。

## 持久化与恢复约定

- 本地任务与文件目录位于 `metadata.db`。
- 内容块位于 `blobs`，名称为块的 SHA-256。
- 写入临时块并刷新文件后发布块路径，再记录分片进度。
- 全部分片确认且整文件摘要匹配后，在同一数据库事务中发布文件并完成任务。
- 进程中断可能留下无引用块或临时文件，目前保留它们，尚无垃圾回收。
- 不完整文件不会进入文件列表。重试会核对源文件，并复核、复用已保存的有效分片。
- SQLite 使用单连接和回滚日志，尚未启用 WAL。
- 仓库锁由操作系统持有，进程退出后释放，无需删除锁文件。

测试覆盖进程直接退出后的恢复。断电、存储设备损坏和文件系统元数据持久性尚未验证，尤其 Windows 的目录项刷新需要后续专项处理。

## 代码位置

| 路径 | 内容 |
| --- | --- |
| `crates/core/src/lib.rs` | 任务、目录、提交、恢复与文件读取 |
| `crates/core/src/blob.rs` | 内容寻址块存储和校验 |
| `crates/core/src/cache.rs` | 可丢弃下载缓存统计与限额清理（CLI、桌面共用） |
| `crates/core/src/schema.sql` | 本地数据库第一版结构（迁移后 schema 版本 16） |
| `crates/core/src/staging.rs` | 可写暂存层：随机写、截断、刷新、重命名、删除与上传状态 |
| `crates/core/src/trash.rs` | 本地回收站：删除入站、恢复原路径/新路径、永久删除与清空 |
| `crates/core/src/maintenance.rs` | 统一维护：暂存/回收站保留期与预算、孤立任务/分片/内容块/暂存清理 |
| `crates/core/src/naming.rs` | 跨平台名称映射：NFC、非法字符、保留名、长度限制与冲突后缀 |
| `crates/core/src/imports.rs` | 收藏夹/群组/频道文件引用索引、映射路径、源消息状态与已验证下载摘要 |
| `crates/core/src/sync.rs` | 同步配置、本地扫描、三模式规划、批量删除门控、基线/运行/差异记录、同步基线内容存取、cron/每日墙钟调度与包含/排除通配符过滤 |
| `crates/core/src/merge.rs` | JSON 对象/YAML 映射/XML 文档递归三方合并与 UTF-8 文本行级三方合并（保守冲突/二进制/超大回退） |
| `crates/core/src/timestamps.rs` | WinFsp 创建/访问/写入/更改时间戳持久化、子树重命名与删除清理（schema v16） |
| `crates/core/src/m4.rs` | 同步删除墓碑、同步游标、版本化事件与同步快照交换、后台快照监视配置、周期性联合审计/告警历史、远端历史保留裁剪 |
| `crates/core/src/migration.rs` | 账号迁移路径选择、任务日志、源/目标映射与进度汇总 |
| `crates/core/src/crypto.rs` | 分块认证加密、范围读取、保险库密钥材料、口令更换、目录批量轮换与主密钥轮换 |
| `crates/core/src/backup.rs` | 明文/加密独立内容备份、覆盖范围、校验/恢复与可续做迁移包 |
| `crates/cli/src/sync.rs` | 同步计划执行：上传、下载、远端删除、冲突保留双方、本地 sync-trash、基线更新、快照发布/取回与后台快照监视执行 |
| `crates/cli/src/audit.rs` | 周期性联合审计配置、执行、告警与历史查询 |
| `crates/cli/src/diagnostics.rs` | 脱敏诊断报告与导出 |
| `crates/cli/src/migration.rs` | 迁移规划、任务/状态查询与下载重传执行器 |
| `crates/cli/src/crypto.rs` | 保险库、加密、解密、范围读取、恢复材料、密钥轮换与加密备份 CLI |
| `crates/cli/src/encryption.rs` | 仓库级加密配置、保险库解锁/启用/停用与上传加密解析 |
| `crates/cli/src/telegram/migration.rs` | 迁移服务端复制只读校验与 `forwardMessages(send_copy=true)` 原语 |
| `crates/cli/src/main.rs` | CLI 命令和 JSON 输出（薄入口，调用共享服务库） |
| `crates/cli/src/lib.rs` | 共享服务库入口：CLI 与桌面共用的模块 |
| `crates/cli/src/desktop.rs` | 桌面非终端服务入口：会话凭证、事件观察器、取消标志 |
| `crates/cli/src/i18n.rs` | 语言选择、帮助和错误翻译 |
| `crates/cli/src/network.rs` | 网络配置、凭据引用与端点诊断 |
| `crates/cli/locales/` | 简体中文与英文资源 |
| `crates/cli/src/tdlib.rs` | TDLib 动态库诊断 |
| `crates/cli/src/telegram.rs` | Telegram 原生客户端、交互登录与认证状态测试 |
| `crates/cli/src/telegram/forum.rs` | 论坛会话只读设置与话题分页检查 |
| `crates/cli/src/telegram/imports.rs` | 收藏夹/群组/频道文件引用只读扫描、状态刷新与按引用下载校验 |
| `crates/cli/src/telegram/transfer.rs` | 单文件上传回执、发送确认及下载校验验证入口 |
| `crates/cli/src/telegram/transfer/recovery.rs` | 第 2 版回执、原任务核对、历史查找与回执锁 |
| `crates/cli/src/mount.rs` | Windows 可写暂存挂载适配器（含可停止的 `serve_until` 与时间戳持久化） |
| `crates/cli/src/cache.rs` | 缓存策略、上传模式（staged/direct）持久化与多片暂存清理 |
| `src-tauri/src/lib.rs` | Tauri 状态、托盘/挂载联动、远端任务队列、全部桌面命令与 `teledrive` Range 流协议 |
| `src-tauri/build.rs` | Tauri 构建与 WinFsp 延迟加载链接 |
| `src/main.ts` | 桌面界面、登录流程、风险确认、远端任务、设置（含上传模式/自动更新）、回收站、文件导入、定时同步（cron/过滤）、快照监视、联合审计、诊断导出、按需读取与图片/视频预览对话框 |
| `src/i18n.ts` | 桌面端中英文资源、错误码本地化与数字/字节/时长格式化 |
| `src/styles.css` | 设计 token、浅/深色主题、布局与弹窗样式 |
| `docs/RISK-WARNINGS.md` | 红／黄／绿风险分级与当前桌面入口 |
| `crates/core/tests/storage.rs` | 真实文件、数据库及进程退出测试 |
| `crates/core/tests/staging.rs` | 可写暂存、覆盖读取、编辑器替换、冲突与上传状态测试 |
| `crates/core/tests/trash.rs` | 回收站删除、恢复、冲突、覆盖层与永久清空测试 |
| `crates/core/tests/maintenance.rs` | 暂存/回收站保留期与预算、孤立任务/分片/内容块/暂存/同步基线清理测试 |
| `crates/core/tests/naming.rs` | NFC、非法字符、保留名、UTF-16 长度与冲突后缀测试 |
| `crates/core/tests/imports.rs` | 导入映射、冲突、幂等刷新与状态更新测试 |
| `crates/core/tests/sync.rs` | 同步配置、三模式规划、基线、批量删除门控与源根缺失保护测试 |
| `crates/core/tests/stress.rs` | 120 暂存/回收站条目维护压力与 150 文件镜像同步规划压力测试 |
| `crates/core/tests/m4.rs` | 墓碑防复活、游标持久化、同步事件幂等/冲突、快照往返/本地根覆盖、快照监视、联合审计历史/告警与远端历史保留测试 |
| `crates/core/tests/merge.rs` | JSON/YAML/XML/文本三方合并、冲突拒绝与输入边界测试 |
| `crates/cli/src/activity_log.rs` | 脱敏活动日志追加、轮换、读取与导出 |
| `crates/core/tests/migration.rs` | 迁移路径顺序、任务/源目标映射持久化、进度汇总与非法输入测试 |
| `crates/core/tests/crypto.rs` | 分块认证加密、篡改/乱序/截断、范围读取、恢复材料、目录批量轮换与密钥轮换测试 |
| `crates/core/tests/backup.rs` | 明文/加密独立内容备份边界、覆盖范围、校验、恢复冲突与迁移包续做测试 |
| `crates/cli/tests/cli.rs` | 多进程 CLI 与真实可写盘符测试 |
| `crates/cli/tests/desktop_service.rs` | 桌面服务真实账号（会话、导入、同步）与 WinFsp 挂载专项验证（默认忽略） |
