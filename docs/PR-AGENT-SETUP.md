# PR-Agent 自托管代码审查配置说明 / Self-hosted PR-Agent setup

Tele-Drive 使用开源 [PR-Agent](https://github.com/The-PR-Agent/pr-agent)（MIT 许可证，非 Qodo 商业免费版）通过 **GitHub Actions** 进行代码审查。

**为什么用它代替兔子（Qodo PR-Agent SaaS）的仓库绑定？**
- PR-Agent 商业云版免费档只绑定 1 个仓库（或少量仓库）。
- **自托管模式只消耗你自己的模型 API Key（按 Token 计费）和免费的 GitHub Actions 运行时长**（公开仓库 Actions 免费），**不限仓库数量**——同一个 API Key 可以同时给任意多个仓库做审查。

---

## 1. 当前已生效配置（100MilionSeek 官方免费模型 + Jev 前置分诊）

Tele-Drive 当前已配置使用 **100MilionSeek 官方 API**（注意官方域名模型 ID 为全小写，与第三方镜像站不同）：
- Secret `PR_AGENT_API_KEY`：100MilionSeek 官方 API Key（`hms-` 前缀，已通过 `gh secret set` 加密存入 GitHub Secrets）。
- Variable `PR_AGENT_API_BASE` = `https://100milionseek.top/v1`
- Variable `PR_AGENT_MODEL` = `openai/deepseek-v4.1-flash-free`
- Variable `PR_AGENT_CUSTOM_MAX_TOKENS` = `128000`
- Variable `PR_AGENT_MAX_OUTPUT_TOKENS` = `16384`（为推理模型的思考链预留足够输出 Token，避免 YAML 被截断）
- Variable `PR_AGENT_TRIAGE` = `true`（启用 Jev 决策模型前置分诊）
- Variable `PR_AGENT_TRIAGE_MODEL`（可选，默认 `jev-1.13-free`）：Jev 决策模型 ID。

### Jev 前置分诊（`jev-1.13-free`）如何工作

在每次自动 PR 审查（`opened` / `reopened` / `ready_for_review`）之前，workflow 会先运行 `scripts/jev_triage.py`，调用 Jev 专属端点 `POST <PR_AGENT_API_BASE>/systemone`（`{model, state, questions}` 协议）：

- Jev 是 TypeSafe 的 **System One 裁判模型**，只返回结构化判断（`choice` 选项、`noul` 概率、`score` 评分），不生成自由文本。本配置一次调用同时问 4 个问题：变更类型（纯文档 / 纯锁文件 / 代码 / CI 配置）、回归风险等级（低 / 中 / 高）、需要深度审查的概率、建议审查重点方向。
- **低风险纯文档 / 纯锁文件自动跳过**：仅当代码逻辑确认 `change_type ∈ {docs_only, deps_lock_only}` 且 `risk_level == low` 且深度审查概率 `< 0.35` 时，跳过昂贵的 DeepSeek 全量审查，并在 PR 下留一条简短的 Jev 分诊说明评论（附带如何手动触发审查）。这样纯改文档的 PR 零聊天模型 Token 消耗。
- **高风险代码定向提示**：对于需要审查的 PR，脚本会把 `.pr_agent.toml` 里原有的项目审查规则**原样保留**，并在其后追加一段由固定模板生成的 Jev 审查重点提示（例如重点检查同步覆盖与回收站保护、IPC camelCase 参数、凭据泄露等），通过宿主环境变量 `DYNACONF_PR_REVIEWER__EXTRA_INSTRUCTIONS` 传给 PR-Agent。
- **绝不阻塞、永不漏审兜底**：
  - **手动命令（评论 `/review` 等）和手动触发 workflow（`workflow_dispatch`）永远不经过跳过逻辑**，必定执行审查；
  - Jev 调用超时、网络故障、返回非预期格式时，脚本**自动 fail-open（`skip_review=false`）**回退到正常的 PR-Agent 审查，不会给 PR 留红叉；
  - 所有跳过阈值判断都在 Python 代码里确定执行，Jev 只输出固定选项与概率，不存在提示词注入风险。
- 想关闭分诊：把 Variable `PR_AGENT_TRIAGE` 设为 `false` 即可，PR-Agent 行为立即恢复为每个非 Draft PR 都全量审查。

2026-12-30 在官方域名 `https://100milionseek.top/v1` 的端到端实测（测试 PR #2 与 #3，均已关闭并删除分支）：
- **代码 PR #2**：Jev 分诊识别 `change_type=code` 正常放行并注入分诊提示，PR-Agent 用 `openai/deepseek-v4.1-flash-free` 在 11.2s 内（3,353 输入 / 1,281 输出 tokens）完成中文审查，精准识别出非原子覆盖写文件导致原内容截断丢失的风险并给出原子替换修复代码；
- **纯文档 PR #3**：Jev 分诊返回 `change_type=docs_only`（置信度 1.00）、`risk_level=low`、需要深度审查概率 `0.03`，脚本自动跳过 DeepSeek 审查容器（零聊天模型 Token 消耗），并在 PR 下发布了 Jev 分诊说明评论（全流程 21 秒完成）；
- CodeRabbit 评论及本工作流 bot 评论触发的 `issue_comment` 均自动 `skipped`，无循环触发。

早期在镜像渠道上的实测记录（2026-12-30，测试 PR #1，已关闭未合并）：
- 自动生成了中文 PR 描述（含变更摘要与 Mermaid 结构图）；
- 审查耗时约 12 秒，消耗约 4,509 tokens（输入 3,359 / 输出 1,150）；
- 精准识别了测试文件里故意植入的全部 4 个问题（硬编码密钥、日志泄露密钥、`fetch` 未检查 `response.ok`、嵌套字段未校验），发布为 4 条中文行内评论并附可直接提交的修复代码块；
- 外部机器人（如 CodeRabbit）的评论触发的 `issue_comment` 事件被自动 `skipped`，无循环触发风险。

如果需要换成其他 Key / 模型，按下面方法改 Secrets 或 Variables 即可立即覆盖生效。

## 2. 手动修改配置（换 Key 或换模型时）

在仓库页面打开 **Settings → Secrets and variables → Actions**。

### 必填：Secrets（机密）

三选一（推荐第一种，兼容性最广）：

| Secret 名称 | 用途 | 示例 |
| --- | --- | --- |
| **`PR_AGENT_API_KEY`** | 任何 **OpenAI 兼容 API** 的 Key（推荐） | DeepSeek / Kimi / 硅基流动 / OpenRouter / 各类中转网关的 API Key |
| `ANTHROPIC_KEY` | Anthropic Claude 原生 API Key | `sk-ant-...` |
| `OPENAI_KEY` | OpenAI 官方原生 API Key | `sk-...` |

### 按需可选：Variables（普通变量，非机密）

如果你用的是 **`PR_AGENT_API_KEY`**（OpenAI 兼容接口），建议配套设置以下 Variables（同一个页面切换到 **Variables** 标签添加）：

| Variable 名称 | 说明 | 常用示例 |
| --- | --- | --- |
| `PR_AGENT_MODEL` | 模型 ID，**OpenAI 兼容接口必须带 `openai/` 前缀** | `openai/deepseek-chat`、`openai/deepseek-reasoner`、`openai/moonshot-v1-32k`、`openai/kimi-k2.5` |
| `PR_AGENT_API_BASE` | OpenAI 兼容接口根地址（通常以 `/v1` 结尾，不要带 `/chat/completions`） | `https://api.deepseek.com/v1`、`https://api.moonshot.cn/v1`、`https://openrouter.ai/api/v1` |
| `PR_AGENT_CUSTOM_MAX_TOKENS` | 模型上下文最大输入 Token 数（非内置模型建议显式设置） | `64000` 或 `128000` |
| `PR_AGENT_AUTO_DESCRIBE` | 开 PR 时是否自动生成 PR 描述（`true`/`false`，默认 `true`） | `true` |
| `PR_AGENT_TRIAGE` | 是否启用 Jev 前置分诊（`true`/`false`，默认 `true`；模型端点无 `/systemone` 时也会自动回退） | `true` |
| `PR_AGENT_TRIAGE_MODEL` | 前置分诊使用的 Jev 模型 ID（需与 `PR_AGENT_API_BASE` 网关支持的名称一致） | `jev-1.13-free` |

#### 常见 Provider 一键参考

- **DeepSeek**（便宜、代码能力好）：
  - Secret `PR_AGENT_API_KEY` = 你的 DeepSeek Key
  - Variable `PR_AGENT_API_BASE` = `https://api.deepseek.com/v1`
  - Variable `PR_AGENT_MODEL` = `openai/deepseek-chat`
  - Variable `PR_AGENT_CUSTOM_MAX_TOKENS` = `64000`
  - 若用推理模型 `deepseek-reasoner`：另外建议在仓库 workflow 里把 `DYNACONF_CONFIG__NO_TEMPERATURE_MODELS` 设为 `'["deepseek-reasoner"]'`，或保持用 `deepseek-chat` 最稳。
- **Kimi / Moonshot**：
  - Secret `PR_AGENT_API_KEY` = Moonshot Key
  - Variable `PR_AGENT_API_BASE` = `https://api.moonshot.cn/v1`
  - Variable `PR_AGENT_MODEL` = `openai/kimi-k2-0905-preview`（或你在控制台开通的模型名）
- **原生 Claude**（只加 Secret `ANTHROPIC_KEY`，可选 Variable `PR_AGENT_MODEL` = `anthropic/claude-sonnet-4-6`）
- **原生 OpenAI**（只加 Secret `OPENAI_KEY`，可选 Variable `PR_AGENT_MODEL` = `gpt-4o-mini`）

配置完 **立即生效**，不用改代码也不用重启任何服务。

---

## 2. 怎么触发审查

1. **自动审查**：仓库内非 Draft 的 Pull Request 被创建（`opened`）或标记为就绪（`ready_for_review`）时，自动运行：
   - `/describe`：生成中文 PR 摘要、修改文件清单；
   - `/review`：输出结构化代码审查报告（安全问题、测试缺口、关键问题定位 `inline_key_issues` 行内评论）。
   - 每次 push 新提交（`synchronize`）**不会**自动重跑（防止刷 Token）；想看新提交的审查，手动评论 `/review` 即可。
2. **手动评论命令**（仅限仓库 Owner / Collaborator 且有写权限的用户，防止陌生人消耗额度）：
   - `/review`：重新审查当前最新代码
   - `/review -i`：只审查上次审查以来的增量改动（当 PR 描述里存在上次审查记录时）
   - `/describe`：重新生成 PR 描述
   - `/ask 这段改动在高并发下会有竞态吗？`：针对整个 PR 提问
   - `/ask_line`（在具体代码行评论里使用）：针对单行代码提问
   - `/help`：查看 PR-Agent 自带命令帮助
3. **手动在 Actions 页面触发**：打开 **Actions → PR-Agent Review → Run workflow**，输入 `pr_number`（PR 编号），它会自动跑一次完整审查。

---

## 3. 本项目的安全与成本控制设计

- **镜像版本锁定**：使用 Docker 镜像不可变 SHA-256 摘要 `pragent/pr-agent@sha256:94c7134d…`（对应官方 v0.51.0 发布版，带 GitHub Artifact Attestations 溯源），不随滚动标签更新而漂移。
- **防外部白嫖 / 防恶意注入**：
  - 外部 Fork PR **不会**自动触发审查（避免不可信代码改动 PR 描述触发提示词注入并消耗你的 API 额度）。
  - 评论区命令会**通过 GitHub API 实时校验评论者的 collaborator 角色**，只有 `admin` / `maintain` / `write` 角色才会真正执行。
  - 模型名称、API Base、模型上下文上限等 host-only 配置只放在 `.github/workflows/pr_agent.yml` 的 `env` 中，PR 分支里的 `.pr_agent.toml` **不能覆盖模型端点或注入自定义 API Key**。
- **未配置 Key 时不红叉**：没设置任何模型 API Secret 时，工作流会打印 Notice 并绿色退出，不会给 PR 留下失败红叉。
- **不阻塞合并**：`FAIL_ON_COMMAND_ERRORS` 设为 `false`；审查报告作为普通评论 / PR 描述更新发布，不作为强制 status check 拦截合并（除非你主动在分支保护里加它）。

---

## 4. 复制到其他仓库（不受仓库数限制）

PR-Agent 自托管没有任何机器码或仓库绑定限制。要把同一套审查能力复制到你账号下的任何其他仓库：

1. 把这几个文件复制到目标仓库根目录（`.pr_agent.toml` 可按项目改规则；若目标仓库不需要 Jev 前置分诊，可不复制 `scripts/jev_triage.py` 并在 Variables 里设 `PR_AGENT_TRIAGE=false`）：
   - `.github/workflows/pr_agent.yml`
   - `.pr_agent.toml`
   - `scripts/jev_triage.py`
2. 在目标仓库（或者 GitHub 组织级别 `Settings → Secrets and variables → Actions`，用 Organization Secrets 一次性共享给多个仓库）设置同样的 Secret 和 Variables。
3. 如果用的是组织（Organization）Secrets，设成 `All repositories` 或勾选需要的仓库即可一键共享，完全不受数量限制。

English quickstart: set secret `PR_AGENT_API_KEY` plus variables `PR_AGENT_API_BASE` and `PR_AGENT_MODEL` (`openai/<model-id>`) for any OpenAI-compatible API, or `ANTHROPIC_KEY` / `OPENAI_KEY` for native providers. PR-Agent runs automatically on non-draft PRs from branches in the same repository and responds to `/review`, `/describe`, `/ask`, `/help` from users with write access. There is no repository count limit; the same secrets can be shared via Organization Secrets across unlimited repositories.
