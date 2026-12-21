# Windows 原生依赖与发布检查

**当前发布范围：源码。** 本地生成的 NSIS、便携 ZIP、CLI、签名清单和校验文件放在 `release/v<版本>/`，不加入 Git。公开提供二进制前，维护者应逐项记录许可依据与验证结果。项目的 [GPL-3.0-only](../LICENSE) 不改变第三方组件各自的条款。

| 组件 | 当前处理 | 对外分发前的检查 |
| --- | --- | --- |
| TDLib 1.8.61、OpenSSL、zlib | [依赖脚本](../scripts/setup-native.ps1) 固定 Windows 归档来源与 SHA-256 | 对照实际二进制确认构建提交、依赖版本、版权及许可全文。归档版本号不足以证明对应源码。 |
| WinFsp | 不随包分发，也不自动安装；只有挂载盘符需要，缺少时应用和便携包说明提示用户从官方下载页安装，设置中保留版权与仓库链接 | 核实链接/调用方式与 WinFsp 许可条件；对外二进制不应携带或静默安装官方 MSI。 |
| Microsoft Visual C++ Runtime | 不随包分发；[打包脚本](../scripts/package-release.ps1) 只复制 TDLib/OpenSSL/zlib，应用、安装器和便携包说明会提醒用户单独安装 x64 运行库 | 按 Microsoft 条款由用户自行安装；不要从 System32 复制或再分发。 |
| WebView2 | 依赖系统运行时；缺少时 NSIS 使用下载引导程序 | 区分系统已有组件、引导程序与实际随包文件，核查各自条款。 |
| libclang 18.1.1 | 生成绑定的构建依赖 | 不进入桌面发布包。 |

## WinFsp

[WinFsp - Windows File System Proxy, Copyright (C) Bill Zissimopoulos](https://github.com/winfsp/winfsp)

WinFsp 是可选挂载功能的外部依赖，当前桌面包不再附带官方 MSI，也不再请求管理员授权安装。缺少时设置页、挂载流程和便携包说明会提示用户从官方下载页 <https://winfsp.dev/> 安装，并在应用设置与文档中保留版权和源码仓库链接。

核对 [v2.2 许可原文](https://github.com/winfsp/winfsp/blob/v2.2/License.txt) 和[官方发行包](https://github.com/winfsp/winfsp/releases/tag/v2.2)。GPLv3 附加的 FLOSS 例外涵盖指定 DLL 链接及未修改官方安装程序的分发；本项目仍动态链接 WinFsp 组件，并依赖 WebView2 系统运行时，对外分发前应确认对应许可边界，不能用文件哈希或更新签名代替许可判断。

当前桌面包不再分发微软 VC++ 运行库，也不再分发 WinFsp 安装包；VC++ 运行库、WinFsp 与 WebView2 均由用户在本机安装。本地构建可使用自签 Authenticode 签名做本机测试（见[开发说明](DEVELOPMENT.md#release)），但自签证书不受其他机器信任，不能替代公开可信 CA 签名。对外发布本地构建的二进制前仍需取得受信任的 Windows 代码签名（CA、SignPath Foundation 或 Artifact Signing 等）并完成最终许可核对。

## 发布清单

1. 从已审查的源码提交构建，保存锁文件、工具链版本、实际依赖清单和许可证。为 GPL 分发准备对应源码及构建材料。
2. 核对安装器和 ZIP 的内容及[第三方声明](THIRD-PARTY-NOTICES.md)。排除用户数据、凭据、私钥、日志和个人路径。
3. 在隔离环境完成[安装与恢复验收](VALIDATION.md)。先完成可执行文件签名，再生成 SHA-256 与 Ed25519 更新清单，独立核对公钥。
4. 仅在分发条件确认后，将安装器、便携包、CLI、校验和、清单和公钥作为独立发布附件提供。私钥始终离线保管。
