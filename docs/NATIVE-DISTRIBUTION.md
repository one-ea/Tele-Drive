# Windows 原生依赖与发布检查

**当前发布范围：源码。** 本地生成的 NSIS、便携 ZIP、CLI、签名清单和校验文件放在 `release/v<版本>/`，不加入 Git。公开提供二进制前，维护者应逐项记录许可依据与验证结果。项目的 [GPL-3.0-only](../LICENSE) 不改变第三方组件各自的条款。

| 组件 | 当前处理 | 对外分发前的检查 |
| --- | --- | --- |
| TDLib 1.8.61、OpenSSL、zlib | [依赖脚本](../scripts/setup-native.ps1) 固定 Windows 归档来源与 SHA-256 | 对照实际二进制确认构建提交、依赖版本、版权及许可全文。归档版本号不足以证明对应源码。 |
| WinFsp 2.2.26323 | 桌面包包含未修改的官方 MSI 与许可文件。只有安装系统驱动需要管理员授权。 | 核实下述例外条件，或确认其他适用许可依据。 |
| Microsoft Visual C++ Runtime | 不随包分发；[打包脚本](../scripts/package-release.ps1) 只复制 TDLib/OpenSSL/zlib，应用、安装器和便携包说明会提醒用户单独安装 x64 运行库 | 按 Microsoft 条款由用户自行安装；不要从 System32 复制或再分发。 |
| WebView2 | 依赖系统运行时；缺少时 NSIS 使用下载引导程序 | 区分系统已有组件、引导程序与实际随包文件，核查各自条款。 |
| libclang 18.1.1 | 生成绑定的构建依赖 | 不进入桌面发布包。 |

## WinFsp

[WinFsp - Windows File System Proxy, Copyright (C) Bill Zissimopoulos](https://github.com/winfsp/winfsp)

核对 [v2.2 许可原文](https://github.com/winfsp/winfsp/blob/v2.2/License.txt) 和[官方发行包](https://github.com/winfsp/winfsp/releases/tag/v2.2)。GPLv3 附加的 FLOSS 例外涵盖指定 DLL 链接及未修改官方安装程序的分发。它同时要求自由或开源许可、用户界面与用户文档中的版权及仓库链接，并限制与专有软件链接或共同分发。

当前桌面包不再分发微软 VC++ 运行库，仅在缺少时提醒用户自行安装；仍包含 WinFsp 官方 MSI，并依赖 WebView2 系统运行时。WinFsp 混合分发条件是否满足仍需结合 WebView2 等依赖取得明确许可依据，不能用文件哈希或更新签名代替许可判断。

## 发布清单

1. 从已审查的源码提交构建，保存锁文件、工具链版本、实际依赖清单和许可证。为 GPL 分发准备对应源码及构建材料。
2. 核对安装器和 ZIP 的内容及[第三方声明](THIRD-PARTY-NOTICES.md)。排除用户数据、凭据、私钥、日志和个人路径。
3. 在隔离环境完成[安装与恢复验收](VALIDATION.md)。先完成可执行文件签名，再生成 SHA-256 与 Ed25519 更新清单，独立核对公钥。
4. 仅在分发条件确认后，将安装器、便携包、CLI、校验和、清单和公钥作为独立发布附件提供。私钥始终离线保管。
