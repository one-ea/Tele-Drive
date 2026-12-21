# 参考依据

核对日期为 2026-12-18。

## 参考项目

参考版本为 Tele2Drive 提交 [`398d2b1af6ad614797206bf064de8a1151c23701`](https://github.com/dimzfrantic/Tele2Drive/commit/398d2b1af6ad614797206bf064de8a1151c23701)，提交日期为 2026-12-10。此次通过 GitHub API 确认该提交是读取时的 main 分支头。

| 来源 | 支持的判断 | 证据边界 |
| --- | --- | --- |
| [README](https://github.com/dimzfrantic/Tele2Drive/blob/398d2b1af6ad614797206bf064de8a1151c23701/README.md) | 功能基线，以及 Electron、GramJS、本地 WebDAV、rclone 和 WinFsp 调用链 | 作者描述，未安装逐项验证 |
| [PROJECT-NOTES](https://github.com/dimzfrantic/Tele2Drive/blob/398d2b1af6ad614797206bf064de8a1151c23701/PROJECT-NOTES.md) | 构建、更新行为与已说明限制 | 部分内容仍使用较早版本号 |
| [LICENSE](https://github.com/dimzfrantic/Tele2Drive/blob/398d2b1af6ad614797206bf064de8a1151c23701/LICENSE) | 存在自定义使用和分发条款 | 本次从 contents API 取得文本，未据此给出法律结论 |

Tele-Drive 独立实现，项目采用 [GPL-3.0-only](../LICENSE)。参考项目保留各自的许可条款。

## 官方技术资料

| 来源 | 用途 |
| --- | --- |
| [Tauri 架构](https://v2.tauri.app/concept/architecture/) | 核对 Rust、系统 WebView 与桌面集成方向 |
| [Tauri 权限](https://v2.tauri.app/security/capabilities/) | 后续界面与本地命令权限设计 |
| [TDLib](https://github.com/tdlib/td) | Telegram 接入候选及原生依赖 |
| [TDLib API schema](https://github.com/tdlib/td/blob/master/td/generate/scheme/td_api.tl) | 后续核对生成文件、范围下载与认证接口 |
| [WinFsp API](https://github.com/winfsp/winfsp/wiki/WinFsp-API-winfsp.h) | 核对读取、刷新、清理和关闭操作的语义 |
| [WinFsp 许可证](https://github.com/winfsp/winfsp/blob/master/License.txt) | 核对可选挂载组件的许可与分发边界 |
| [SQLite WAL](https://www.sqlite.org/wal.html) | 本地索引并发、检查点、持久性与版本修复要求 |
| [WinFsp Rust 绑定](https://docs.rs/winfsp/0.13.3+winfsp-2.1/winfsp/) | 只读挂载实现使用的绑定及其接口 |
| [TDLib 原生发布包](https://github.com/FedericoBruzzone/tdlib-rs/releases/tag/v1.4.0) | 本地加载验证使用的 Windows x64 TDLib 1.8.61 |
| [Telegram 客户端配置](https://core.telegram.org/api/config#channels-limit-default) | 官方区分普通与 Premium 用户可加入频道及超级群组的上限，具体值由服务配置提供 |
| [Telegram Limits](https://limits.tginfo.me/en) | 社区整理的频道及超级群组总名额，读取时普通账号为 500、Premium 为 1,000，包含自有会话，属于非官方参考 |
| [固定 TDLib 的 Td.cpp](https://github.com/tdlib/td/blob/6d509061574d684117f74133056aa43df89022fc/td/telegram/Td.cpp) | 原生版本返回的 commit_hash 对应源码，核对初始化前代理排队及网络初始化时的处理顺序 |
| [固定 TDLib 的 Requests.cpp](https://github.com/tdlib/td/blob/6d509061574d684117f74133056aa43df89022fc/td/telegram/Requests.cpp) | 核对嵌套代理结构与 testProxy 请求转发 |
| [固定 TDLib 的 ConnectionCreator.cpp](https://github.com/tdlib/td/blob/6d509061574d684117f74133056aa43df89022fc/td/telegram/net/ConnectionCreator.cpp) | 核对原生代理测试的 IP 地址处理、数据中心选择和超时 |

实际测试范围见[验证说明](VALIDATION.md)。

## 尚无证据的事项

- Rust 与 Tauri 组合相对参考应用的实际包体、启动和内存优势。
- 直接 WinFsp 接入相对 WebDAV 调用链的端到端收益。
- 不同网络条件下大文件暂存与恢复的资源开销。
- Telegram 真账号下的容量、速度和服务限制表现。
- 多设备协议与加密格式的正确性。

这些项目目前均作为待验证事项，不能据此宣称已经超越参考产品。
