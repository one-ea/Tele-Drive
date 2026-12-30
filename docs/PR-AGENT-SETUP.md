# Tele-Drive AI 代码审查机制说明 / PR-Agent + Jev + DeepSeek review pipeline

Tele-Drive 使用开源 [PR-Agent](https://github.com/The-PR-Agent/pr-agent)（MIT 许可证，非 Qodo 商业免费版）通过 **GitHub Actions** 进行代码审查，并结合：

- **`jev-1.13-free`**（TypeSafe System One 决策/裁判模型）：PR 前置风险分诊与审查路由（只输出结构化 `choice` / `noul` 概率，不生成自由文本，成本倍率仅 0.2）；
- **`deepseek-v4.1-flash-free#max`**（即 `deepseek-v4.1-flash-free` + `reasoning_effort=max`）：执行实际的代码审查、风险评级、合并建议与行内问题定位。

**为什么用自托管 PR-Agent 代替商业 SaaS 的仓库绑定？**
- 商业 PR-Agent SaaS 免费档只绑定 1 个仓库；自托管模式只消耗你自己的模型 API Key 和免费的 GitHub Actions 时长（公开仓库 Actions 免费），**不限仓库数量**。

---

## 1. 当前已生效配置（100MilionSeek 官方 API）

> 官方域名 `https://100milionseek.top/v1` 的模型 ID 为**全小写**（`deepseek-v4.1-flash-free`、`jev-1.13-free`），与旧镜像站不同。

| 配置项 | 当前值 | 说明 |
| --- | --- | --- |
| Secret `PR_AGENT_API_KEY` | `hms-...`（已加密存入 GitHub Secrets） | 同时用于 DeepSeek 聊天审查与 Jev 分诊 |
| Variable `PR_AGENT_API_BASE` | `https://100milionseek.top/v1` | OpenAI 兼容根地址；Jev 调用 `<base>/systemone` |
| Variable `PR_AGENT_MODEL` | `openai/deepseek-v4.1-flash-free#max` | workflow 自动把 `#max` 拆成 `reasoning_effort=max` + 裸模型 ID（LiteLLM 不接受 `#max` 作为模型名） |
| Variable `PR_AGENT_REASONING_EFFORT` | `max` | 当 `PR_AGENT_MODEL` 不带 `#后缀` 时使用的推理强度 |
| （自动派生）`DYNACONF_CONFIG__ADDITIONAL_REASONING_EFFORT_MODELS` | `["deepseek-v4.1-flash-free"]` | workflow 从 `PR_AGENT_MODEL` 去掉 `openai/` 前缀自动生成并导出，让 PR-Agent 对自定义 OpenAI 兼容模型转发 `reasoning_effort`；换模型无需额外变量 |
| Variable `PR_AGENT_CUSTOM_MAX_TOKENS` | `320000` | 模型上下文上限 320K（官方网关 `/models` 标称 198000 偏保守，实际可突破 198K 到 320K） |
| Variable `PR_AGENT_MAX_OUTPUT_TOKENS` | `65536` | 输出上限 64K（官方模型输出上限 64K，为 `#max` 推理链 + 完整审查报告预留） |
| Variable `PR_AGENT_TRIAGE` | `true` | 启用 Jev 前置分诊与路由；设为 `false` 可关闭 |
| Variable `PR_AGENT_TRIAGE_MODEL` | `jev-1.13-free`（默认） | Jev 模型 ID |
| Variable `PR_AGENT_CODERABBIT_TRIGGER` | `deep`（默认；可选 `all` / `off`） | 兔子（CodeRabbit）二轮审查自动触发范围：`deep`=仅深度审查层级，`all`=standard+deep，`off`=关闭 |
| Secret `CODERABBIT_TRIGGER_TOKEN`（可选） | 未设置时不自动发命令评论 | 细粒度 PAT（Issues: write），以真人账号自动发 `@coderabbitai review`（实测 CodeRabbit 会忽略 `github-actions[bot]` 的评论）；未设置时仍打标签并可手动触发 |
| Variable `PR_AGENT_AUTO_DESCRIBE` | 默认 `true` | 自动生成中文 PR 描述 |

模型分工与实测参数：

| 模型 | 端点 | 能力 | 用途 |
| --- | --- | --- | --- |
| `jev-1.13-free` | `POST /v1/systemone`（`{model, state, questions}`） | `choice` / `noul` / `score`，无自由文本；quota_multiplier 0.2 | 变更分类、风险等级、专项重点、5 项护栏概率 |
| `deepseek-v4.1-flash-free`（`#max`） | `POST /v1/chat/completions`（经 PR-Agent/LiteLLM） | **320K 上下文**（官方网关 `/models` 标称 198K，实际可突破 198K 到 320K）/ **64K（65536）最大输出**，`reasoning_effort=max` | 中文 PR 描述、深度代码审查、行内修复建议、风险评级/合并建议/优先文件 |

---

## 2. 详细审查机制（三层路由：skip / standard / deep）

每次事件进入 workflow 后先经过权限与安全门禁（Fork PR 不自动审、Bot 评论跳过、评论命令需写权限），再执行 `scripts/jev_triage.py`：

```mermaid
flowchart TD
    A[PR opened / reopened / ready_for_review<br/>或 /review 等评论命令] --> B{安全门禁}
    B -- Fork PR / Bot / 无权限 --> Z[跳过]
    B -- 通过 --> C[Checkout 脚本 + .pr_agent.toml]
    C --> D[Jev 分诊: POST /v1/systemone<br/>读取 PR diff + 项目背景]
    D -->|调用失败/超时/异常| F[Fail-open: standard 正常审查]
    D --> E[Python 确定性策略:<br/>路径硬保护 + Jev 概率阈值]
    E --> S{审批层级}
    S -- 仅自动 PR 事件<br/>纯文档/锁文件 + 低风险 --> SKIP[跳过 DeepSeek 审查<br/>发 Jev 跳过说明评论]
    S -- 普通变更 --> STD[standard: DeepSeek #max 审查<br/>注入 Jev 重点提示 + 对应检查清单]
    S -- 关键路径/高风险 --> DEEP[deep: DeepSeek #max 深度审查<br/>注入多域详细检查清单<br/>更多 findings / 更低置信阈值<br/>发 Jev 深度审查说明评论]
    STD --> R[PR-Agent 发布中文审查<br/>风险评级 + 合并建议 + 优先文件 + 行内评论]
    DEEP --> R
    F --> R
```

### 2.1 Jev 一次调用回答的 9 个问题（`scripts/jev_triage.py`）

- `change_type`（choice）：`docs_only` / `deps_lock_only` / `tests_only` / `ui_frontend` / `core_logic` / `sync_storage` / `ipc_contract` / `security_crypto` / `telegram_network` / `release_ci` / `build_config`
- `risk_level`（choice）：`low` / `medium` / `high`
- `focus_area`（choice）：`sync_safety` / `security_credentials` / `ipc_ui` / `persistence_migrations` / `concurrency_locking` / `telegram_network` / `release_packaging` / `tests_quality` / `general`
- `needs_deep_review`（noul 概率）
- 5 项护栏概率（noul，全部 ≥ 0.5 即强制 deep）：
  - `may_lose_or_overwrite_data`（数据丢失/覆盖/同步冲突/删除/恢复/迁移包）
  - `may_expose_or_weaken_secrets`（凭据/加密/签名密钥/会话保护）
  - `changes_schema_or_ipc`（SQLite `user_version` 迁移或 Tauri IPC 契约）
  - `changes_release_or_ci`（GitHub Actions/发布清单/NSIS 安装器/分发策略）
  - `needs_tests`（需要新增/更新测试）

发送给 Jev 的 `state` 包含：项目安全背景（含**动态读取**的当前 SQLite schema 版本）、PR 标题/描述、全部变更文件清单（最多 200 个）、关键 diff 片段（最多 36K 字符，单文件最多 6K 字符）。

### 2.2 确定性硬保护（不依赖模型“觉得安全”）

`scripts/jev_triage.py` 内置 Tele-Drive 路径规则；命中以下任一域**强制 deep**，无论 Jev 返回什么：

| 风险域 | 触发路径（glob，节选完整表见脚本 `PATH_RULES`） |
| --- | --- |
| `sync_data` | `crates/core/src/{sync,merge,trash,staging,m4,backup,migration,remote_index}.rs`、`crates/cli/src/{sync,recovery,migration}.rs` |
| `security_credentials` | `crates/core/src/{crypto,local_crypto,staging_crypto}.rs`、`crates/cli/src/{crypto,encryption,tdlib,network,release,desktop}.rs`、`crates/cli/src/telegram/**` |
| `ipc_contract` | `src-tauri/src/{lib,main}.rs`、`scripts/check-ipc-args.py`；以及 `src/main.ts` diff 中出现 `invoke(` / `#[tauri::command]` 增删 |
| `persistence` | `crates/core/src/{lib,schema.sql,model,directories,imports,timestamps,catalogue,sync,m4,trash,staging,migration}.rs` 等；diff 中出现 `PRAGMA user_version` / `CREATE/ALTER TABLE` |
| `concurrency` | `crates/core/src/{lib,m4}.rs`、`src-tauri/src/lib.rs`、`crates/cli/src/desktop.rs` |
| `telegram_network` | `crates/cli/src/telegram.rs`、`crates/cli/src/telegram/**`、`tdlib.rs`、`network.rs`、`desktop.rs` |
| `release_ci` | `.github/workflows/**`、`scripts/{package-release,code-sign,self-signed-cert,setup-native,generate-third-party-notices,measure-storage}.*`、`src-tauri/nsis/**`、`src-tauri/tauri.conf.json`、`crates/cli/src/release.rs` |
| `winfsp_mount` | `crates/cli/src/mount.rs` |

**可跳过（skip）必须同时满足 5 个条件**：
1. 仅自动 `pull_request` 事件（`opened` / `reopened` / `ready_for_review`）——**评论 `/review` 等手动命令与 `workflow_dispatch` 永不跳过**；
2. 所有变更文件都在安全白名单内：`README.md`、`CHANGELOG.md`、`CONTRIBUTING.md`、`LICENSE`、`SECURITY.md`、`docs/**`、`.github/PULL_REQUEST_TEMPLATE.md`、`.github/ISSUE_TEMPLATE/**`、`.github/CODEOWNERS`、`Cargo.lock`、`package-lock.json`、`docs/THIRD-PARTY-NOTICES.md`；
3. Jev `change_type ∈ {docs_only, deps_lock_only}` 且 `risk_level == low`；
4. `needs_deep_review < 0.35`；
5. 4 项关键护栏（数据丢失 / 凭据 / Schema+IPC / 发布+CI）全部 `< 0.25`。

跳过时 workflow **不启动 PR-Agent Docker 容器**（零 DeepSeek Token 消耗），并通过带 `<!-- jev-triage-skip -->` 标记的 PR 评论说明分诊结果（同一 PR 不重复评论）。

### 2.3 standard 与 deep 的区别

| 项目 | standard | deep |
| --- | --- | --- |
| 进入条件 | 未命中跳过也未命中 deep | 命中任一关键路径域 / Jev `risk_level=high` / Jev `change_type ∈ {sync_storage, ipc_contract, security_crypto, release_ci}` / 护栏概率 ≥ 0.5 |
| 模型 | `deepseek-v4.1-flash-free` + `reasoning_effort=max` | 同左 |
| `num_max_findings` | 6 | **10**（`DYNACONF_PR_REVIEWER__NUM_MAX_FINDINGS` 覆盖） |
| `min_finding_confidence` | 3 | **2**（更容易暴露边界问题） |
| 注入给 PR-Agent 的提示 | `.pr_agent.toml` 原规则 + Jev 分诊摘要 + 主 `focus_area` 对应检查清单 | `.pr_agent.toml` 原规则 + Jev 分诊摘要 + **多域详细检查清单**（按路径 flags/护栏概率叠加） |
| PR 评论 | 无额外分诊评论（结果写入 Actions Step Summary） | 发布 `<!-- jev-triage-deep -->` 说明评论（含触发原因/护栏概率，去重） |

**深度检查清单覆盖的领域**（由 `scripts/jev_triage.py` 的固定模板生成，不含任何模型自由文本，无提示词注入面）：
- **同步/数据安全**：不静默覆盖已分叉内容；`keep_remote` 先入同步回收站；`keep_both` 保留双版本；冲突选择只在成功后清除；删除确认与批量删除门控；恢复/快照/迁移包先验证完整性与源/目标身份、可断点续传；原子写入与中断恢复测试。
- **凭据/加密**：绝不硬编码/打印/落盘明文 `api_id`/`api_hash`/手机号/验证码/2FA/口令、TDLib 会话材料、本地与暂存加密密钥、签发私钥、API Token；加密 AAD/密钥派生/篡改校验；路径穿越/符号链接/压缩包校验；更新 URL 强制 HTTPS。
- **IPC/UI/i18n**：Tauri 2 裸 `#[tauri::command]` 参数在 `src/main.ts` `invoke()` 必须是 camelCase；`scripts/check-ipc-args.py` 必须通过；新增/改名/可选参数/动态 spread 需 UI 测试覆盖；`src/i18n.ts` 中英双语键齐全；不可信文件名禁止 `innerHTML` 注入。
- **持久化/迁移**：`PRAGMA user_version` 必须版本化幂等迁移并更新 `crates/core/src/lib.rs` allowlist；**当前 schema 版本由脚本从源码 `match version` 动态读取**（本次为 v18，以后升级自动生效）；fresh + upgrade 测试；`Engine::open` 中 `migrate_*` 顺序与事务。
- **并发/锁**：`Engine::open` 持有独占 `repository.lock`；禁止长循环/await/网络/UI 持有 Engine；调度器/监听器遵循取消与退避；Tauri UI 线程不得阻塞。
- **Telegram/网络**：速率限制与 Retry-After 退避；分片上传/下载与 Range 的偏移、长度与最终 SHA-256 校验；失败/取消清理临时文件并返回可操作错误。
- **发布/CI/打包**：**Windows Beta 明确保持未签名（Authenticode `NotSigned`）——不得要求代码签名证书、SmartScreen 绕过或 SignPath 恢复**；Ed25519 清单签名 + 产物大小/SHA-256 校验 + HTTPS 更新源；NSIS 安装/卸载与 Restart Manager；Actions 最小权限、Fork/PR 表达式注入防护、评论权限校验。
- **WinFsp 挂载**：挂载盘写入仅是本地暂存；挂载期间暂停上传/同步/维护，卸载后才能上传暂存文件。
- **测试质量**：新行为/变更需要 Rust 测试（错误/中断/冲突/迁移路径）及 UI/IPC 的 Playwright/TS 测试；禁止削弱或删除测试。

### 2.4 PR-Agent 结构化输出（`.pr_agent.toml`）

- 启用 `require_risk_assessment = true`、`require_merge_recommendation = true`、`require_priority_files = true`：审查报告包含总体风险等级、是否可合并建议和优先人工查看文件清单；
- `require_security_review = true`、`require_tests_review = true`、`require_estimate_effort_to_review = true`；
- `inline_key_issues = true` + `num_max_findings`（standard 6 / deep 10）+ `min_finding_confidence`（standard 3 / deep 2）；
- `extra_risky_shapes` 正则额外标记风险代码片段：`keep_local|keep_remote|keep_both`、`sync_trash`、`PRAGMA user_version`、`#[tauri::command`、`repository.lock`、`api_hash|api_id|private_key|passphrase|seed_phrase`、`remove_file|remove_dir_all`、`unsafe {`；
- 静态项目规则全部集中在 `.pr_agent.toml` 的 `extra_instructions`（即使 Jev 失败回退，完整项目规则仍然生效）。

### 2.5 兔子（CodeRabbit）二轮审查

除 Jev + DeepSeek 主审查链路外，仓库还配置了 **CodeRabbit 二轮审查**（与主流程互不冲突，两者评论互不触发循环）：

- **项目规则文件 `.coderabbit.yaml`**：中文审查（`language: zh-CN`）、项目专属 merge risk 说明（同步/删除/冲突、凭据/加密、SQLite 迁移、IPC 契约、工作流/NSIS 安装器为高风险；纯文档/锁文件/孤立测试为低风险）、路径级审查指示（`crates/core/src/**`、`crates/cli/src/**`、`src-tauri/src/**`、`src/main.ts`、`src-tauri/nsis/**`、`.github/workflows/**`、`scripts/**`、`**/*.rs`）、忽略锁文件与生成物。
- **自动触发策略（`PR_AGENT_CODERABBIT_TRIGGER`，默认 `deep`）**：
  - 工作流在 Jev 路由为 `deep`（或设 `all` 时的 `standard`）时自动：
    1. 给 PR 打 `coderabbit-review` 标签（未来仓库满 10 星后启用 CodeRabbit 自动审查，纯文档 skip 的 PR 不打标签）；
    2. 若配置了可选 Secret `CODERABBIT_TRIGGER_TOKEN`（细粒度 PAT，权限 Issues: write），则以该真人账号针对当前提交发一条带 `<!-- jev-coderabbit-trigger:<head_sha> -->` 去重标记的 `@coderabbitai review` 评论（每个新提交只触发一次）。
  - `off` 可完全关闭自动触发；纯文档 skip 的 PR 不会触发 CodeRabbit。
- **当前 <10 星限制与额度（实测）**：
  - 公开仓库免费 OSS 审查不扣 Carrot 额度，但 CodeRabbit 对 **<10 星仓库禁用了自动审查**（PR 评论提示 `This repository does not receive automatic reviews because it has fewer than 10 stars`，标签事件返回 `Review skipped: excluded by label configuration`）；
  - 手动 `@coderabbitai review`（带隐藏标记行也能识别）或 CodeRabbit 评论里的 `Trigger review` 复选框**仍可手动触发审查**，但受免费 OSS 频率限制（实测约 1 次/小时；额度用尽会回复 `Review limit reached` 并告知下次可用时间，CodeRabbit check 保持绿色不阻塞合并）；
  - 实测 `github-actions[bot]` 发出的 `@coderabbitai review` 评论被 CodeRabbit 忽略，而仓库所有者账号发出的同一命令 8 秒内生效；因此**没配 `CODERABBIT_TRIGGER_TOKEN` 时工作流不会发无效的 bot 评论**，只打标签并在 Actions 日志给出提示，需要兔子审查时在 PR 评论 `@coderabbitai review` 或勾选 `Trigger review` 即可；
  - 一旦仓库满 10 星，标签 + `.coderabbit.yaml` 会让 CodeRabbit 对 standard/deep 的 PR 自动审查（纯文档 skip 的 PR 无标签不会触发）。
- **互不循环**：本工作流对 `sender.type == 'Bot'` 的 `issue_comment` 直接跳过，CodeRabbit 评论不会触发 PR-Agent，反之亦然。

### 2.6 安全与成本控制

- **镜像版本锁定**：`pragent/pr-agent@sha256:94c7134dc1d6addde4e3d62738d6076996e3cf0ef561fc5e15eb72d46667e2dd`（v0.51.0）。
- **防外部白嫖 / 防提示词注入**：Fork PR 不自动触发；评论命令实时校验 collaborator `admin`/`maintain`/`write`；模型名、API Base、Key、`reasoning_effort` 等宿主配置只在 workflow `env` 中，PR 分支 `.pr_agent.toml` 不能覆盖（宿主 env 优先）；Jev 只返回固定枚举与概率，脚本校验取值后从固定模板拼装提示，绝不把自由文本注入审查提示。
- **永不因外部模型故障阻塞审查**：Jev 超时（25s）/网络错误/非预期 JSON → `skip_review=false, review_tier=standard` 继续正常 PR-Agent 审查；没配任何模型 Secret 时输出 Notice 绿色跳过；`FAIL_ON_COMMAND_ERRORS=false`，审查结果不作为合并硬门禁。
- **Key 安全**：脚本只从环境变量读取 Key，不打印、不写文件；workflow 已设置 `persist-credentials: false`。
- **测试保障**：`scripts/test_jev_triage.py`（20+ 用例）覆盖路径硬保护、跳过条件、手动不跳过、fail-open、提示保留与未签名政策；CI（`.github/workflows/ci.yml`）自动运行。

---

## 3. 怎么触发审查

1. **自动审查**：同仓库非 Bot 的 PR 在 `opened` / `reopened` / `ready_for_review` 时自动运行：
   - Jev 分诊（可能直接 skip 并发说明评论）→ PR-Agent `/describe`（中文摘要）+ `/review`（中文结构化审查）。
   - push 新提交（`synchronize`）不会自动重跑（防止刷 Token）；评论 `/review` 即可。
2. **手动评论命令**（仅限 OWNER/MEMBER/COLLABORATOR 且 API 校验 `admin`/`maintain`/`write`）：
   - `/review`、`/review -i`、`/describe`、`/ask ...`、`/improve`（0.51 中为 `/review` 别名）、`/help`；
   - 手动命令**永不跳过**，仍会调用 Jev 生成审查重点提示（advisory）并执行 DeepSeek `#max` 审查。
3. **Actions 页面手动触发**：Actions → PR-Agent Review → Run workflow → 输入 `pr_number`。

---

## 4. 以后项目更新时怎么改（保持机制贴合项目）

| 项目变化 | 需要改哪里 | 自动/手动 |
| --- | --- | --- |
| SQLite schema 版本升级（如 v18→v19） | 只需按现有流程更新 `crates/core/src/lib.rs` allowlist；`scripts/jev_triage.py` 自动读取当前最大版本并写入 Jev 状态与深度检查清单 | **自动生效** |
| 修改模型或推理强度（如换 `#high`、换模型 ID） | 改 Variables：`PR_AGENT_MODEL`（可带 `#max/#high`）、`PR_AGENT_REASONING_EFFORT`、`PR_AGENT_TRIAGE_MODEL`；`ADDITIONAL_REASONING_EFFORT_MODELS` 会自动从模型名派生 | 改完即生效 |
| 新增关键模块/目录（如同步新子模块、新 IPC 文件） | 在 `scripts/jev_triage.py` 的 `PATH_RULES` 加 glob、必要时加入 `FORCE_DEEP_FLAGS`，并在本文件 2.2 节风险表登记 | 手动 + 跑测试 |
| 项目政策变化（如分发政策、安全红线） | 同步改三处：`.pr_agent.toml` 的 `extra_instructions`、`scripts/jev_triage.py` 对应清单常量、`docs/PR-AGENT-SETUP.md`；并更新 `scripts/test_jev_triage.py` 断言 | 手动 |
| 新增 Tauri command / 改 IPC 契约 | 运行 `python scripts/check-ipc-args.py`；如需支持动态调用，更新检查脚本与 IPC 检查清单 | 手动 |
| 网关不支持 `/systemone` 或 Jev 模型改名 | 修改 `PR_AGENT_TRIAGE_MODEL`；临时关闭设 `PR_AGENT_TRIAGE=false`；Jev 失败本身会 fail-open 不影响审查 | 改变量即生效 |
| 审查规则/镜像版本升级 | 更新 `.github/workflows/pr_agent.yml` 中镜像 digest（必须固定在不可变 SHA-256），跑 `actionlint` 并开测试 PR 验证 | 手动 |

每次修改审查机制后本地/CI 必跑：

```powershell
python scripts/test_jev_triage.py
python scripts/check-ipc-args.py
& .local\tools\actionlint\actionlint.exe .github\workflows\pr_agent.yml .github\workflows\ci.yml
```

---

## 5. 复制到其他仓库（不受仓库数限制）

1. 复制这几个文件到目标仓库根目录（`.pr_agent.toml` 可按项目改规则；不需要 Jev 分诊时可不复制脚本并设 `PR_AGENT_TRIAGE=false`）：
   - `.github/workflows/pr_agent.yml`
   - `.pr_agent.toml`
   - `scripts/jev_triage.py`
   - `scripts/test_jev_triage.py`（推荐，CI 可校验策略）
2. 设置同样的 Secret `PR_AGENT_API_KEY` 和 Variables（或使用 GitHub Organization Secrets/Variables 一次性共享给多个仓库，不受数量限制）。
3. 如果目标仓库没有 `crates/core/src/lib.rs`，`detect_schema_version` 会安全回退到默认版本并在提示中使用；按需在脚本中调整 `PATH_RULES`。

English quickstart: set secret `PR_AGENT_API_KEY` plus variables `PR_AGENT_API_BASE`, `PR_AGENT_MODEL` (supports optional `#max`/`#high` effort suffix), `PR_AGENT_REASONING_EFFORT`, and `PR_AGENT_ADDITIONAL_REASONING_MODELS` for any OpenAI-compatible API, or `ANTHROPIC_KEY` / `OPENAI_KEY` for native providers. Jev pre-review triage (`/v1/systemone`, default `jev-1.13-free`) runs before PR-Agent; it skips low-risk docs/lockfile PRs on automatic PR events only and fails open on any error. PR-Agent runs on non-draft same-repository PRs and responds to `/review`, `/describe`, `/ask`, `/help` from users with write access. There is no repository count limit; Organization Secrets can be shared across unlimited repositories.

---

## 6. 已验证记录

2026-12-30 在官方域名 `https://100milionseek.top/v1` 的端到端实测：
- 早期测试 PR #2（代码）：Jev 分诊识别 `change_type=code` 放行；PR-Agent 用 `openai/deepseek-v4.1-flash-free` 在 11.2s 内（3,353 输入 / 1,281 输出 tokens）完成中文审查，精准识别出非原子覆盖写文件导致原内容截断丢失的风险并给出原子替换修复。
- 早期测试 PR #3（纯文档）：Jev 返回 `docs_only`（置信度 1.00）、`risk_level=low`、需要深度审查概率 `0.03`，自动跳过 DeepSeek 审查容器（零聊天模型 Token 消耗），发布 Jev 分诊说明评论，全流程 21 秒完成。
- 扩展为三层机制后（本文件 2.x 节）：本地 20 个单元测试全部通过；真实 Jev 矩阵验证 5 类代表性变更全部准确分层（纯文档 → skip；同步破坏性覆盖 → deep/sync_safety；Tauri snake_case IPC 改动 → deep/ipc_ui；工作流泄密 → deep/security_credentials；SQLite 迁移 → deep/persistence_migrations）。
- GitHub Actions 端到端测试 PR（#4–#7，均已关闭并删除分支）：
  - **PR #4（纯文档）**：Jev 判 `docs_only` / `low` / deep 概率 `0.03` → **skip**，未启动 PR-Agent 容器，发布 `<!-- jev-triage-skip -->` 评论，全流程约 28 秒；
  - **PR #7（纯 UI CSS）**：Jev 判 `ui_frontend` / `low` / `general` → **standard**，`NUM_MAX_FINDINGS=6`、`MIN_FINDING_CONFIDENCE=3`，成功发布审查；
  - **PR #6（新增 `src-tauri/nsis/_tmp_review_deep_probe.nsh`）**：路径 `release_ci` 硬保护 + Jev `risk=high`、`focus=security_credentials` → **deep**，发布 `<!-- jev-triage-deep -->` 评论；PR-Agent 审查输出 Risk level **High**、Merge recommendation **Changes required**、Priority files，并准确指出明文 HTTP 下载可执行文件缺少签名/完整性校验、删除卸载程序等高危问题；
  - **PR #5（普通脚本）**：Jev 保守判 `release_ci` → deep，审查输出 Risk level 与行内“非原子写入”问题；说明 `change_type` 为 `release_ci` 时也会进入 deep；
  - **手动 `/review`（在 PR #6 评论）**：权限校验通过（`Authorized one-ea (admin)`），Jev advisory 分诊仍执行但不跳过，PR-Agent 审查成功；
  - **`#max` 实证**：PR-Agent 日志确认 `Adding reasoning_effort with value max to model openai/deepseek-v4.1-flash-free.`，且无 `Invalid additional_reasoning_effort_models` 警告（`ADDITIONAL_REASONING_EFFORT_MODELS` 已改为从模型名自动派生）。
  - **上下文与输出配置**：`PR_AGENT_CUSTOM_MAX_TOKENS=320000`（320K 上下文，突破网关 `/models` 标称的 198K）、`PR_AGENT_MAX_OUTPUT_TOKENS=65536`（64K 输出上限）。
  - **CodeRabbit 接入（PR #8，已关闭）**：工作流成功自动打 `coderabbit-review` 标签并验证 `.coderabbit.yaml` 被加载（Review profile CHILL / Repository YAML）；因仓库 <10 星，标签触发被 CodeRabbit 跳过自动审查；实测真人账号 `@coderabbitai review` 可触发（PR #7 成功完成审查；PR #8 触发时命中免费 OSS 频率限制约 1 次/小时），而 `github-actions[bot]` 发出的命令评论被 CodeRabbit 忽略。因此自动命令评论改为仅在使用可选真人 PAT（`CODERABBIT_TRIGGER_TOKEN`）时发送。
- CodeRabbit 评论及工作流 bot 自身评论触发的 `issue_comment` 均自动 `skipped`，无循环触发。
