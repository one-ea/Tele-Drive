# 更新记录 · Changelog

以下为本地版本里程碑，公开下载以实际发布的附件为准。 / These milestones describe local builds. Only published release assets are public downloads.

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
