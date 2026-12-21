# Tele-Drive 设计规范：经典桌面主题

本文定义桌面端的视觉与交互规范。设计令牌以 `src/styles.css` 为准，调整令牌时同步更新本文。

## 定位与参考来源

界面采用受 **Windows 2000 / Windows XP Classic（Windows Classic）** 经典工具窗口启发的清爽复古风格，面向 Windows 10/11 x64 桌面环境，同时适配浅色与高对比深色主题。

历史参照：

- 《Microsoft Windows User Experience》（Windows 2000 / 98 官方界面指南）：窗口与对话框层级、控件一致性、状态反馈和克制用色。
- Win32 Classic 主题的系统度量与系统色：`GetSystemMetrics`、`GetSysColor`、标准控件高度、标题栏渐变、3D 倒角与焦点虚线框。
- Windows 经典公共控件规范：按钮、输入框、复选框、单选按钮、分组框、表头与滚动条。

这不是逐像素复刻，也不引入第三方复古控件库或像素字体。实现只保留“经典桌面工具”的秩序感，并针对现代高 DPI 屏幕、中文排版和长时间使用做可读性取舍。

## 设计原则

1. **内容优先**：文件、路径、传输进度和错误原因占据主视觉层；导航、装饰和状态条保持克制。
2. **经典但不陈旧**：浅灰窗口、1px 边框、白色输入域、蓝色焦点、扁平渐变按钮；不使用玻璃拟态、柔和阴影堆叠或装饰插画。
3. **状态必须可解释**：颜色只做辅助，状态同时提供文字、图标、进度或原因；高风险操作必须有明确的确认路径。
4. **可预测的控件**：按钮、输入框、焦点、禁用、选中和悬停在浅/深色主题下语义一致，键盘可完整操作。
5. **可访问性优先于形式**：正文与关键状态满足对比度要求；不为了复古牺牲中文清晰度或焦点可见性。

## 设计令牌

令牌定义在 `src/styles.css` 的 `:root`（浅色）与 `:root[data-theme="dark"]`（深色）。组件规则必须通过 `var(--token)` 引用：

- `:root` 之外不出现裸十六进制颜色或裸 `rgb()`。
- `:root` 之外不出现裸 `font-size` 像素值。
- `border-radius` 只允许使用圆角令牌或 `0` / `50%`。
- 需要新颜色、字号、圆角或关键尺寸时，先新增令牌、再写组件规则，并更新本文档。

### 颜色：基础表面与文字

| 令牌 | 浅色 | 深色 | 用途 |
| --- | --- | --- | --- |
| `--desktop` | `#e4e4e4` | `#161616` | 应用窗口外底色 |
| `--window-bg` | `#f0f0f0` | `#2b2b2b` | 窗口主体、侧栏、对话框内容区 |
| `--surface` | `#ffffff` | `#1f1f1f` | 表格、输入框、卡片、对话框标题栏按钮 |
| `--surface-soft` | `#f7f7f7` | `#262626` | 表头、工具条、分组区块 |
| `--surface-hover` | `#e5f1fb` | `#33485e` | 悬停底色 |
| `--surface-active` | `#cce8ff` | `#1e4468` | 按下/激活底色 |
| `--border` | `#a0a0a0` | `#6d6d6d` | 输入框、面板主边框 |
| `--border-soft` | `#d6d6d6` | `#444444` | 分隔线、卡片弱边框 |
| `--border-strong` | `#707070` | `#8a8a8a` | 窗口外框、强调边框 |
| `--ink` | `#111111` | `#f0f0f0` | 主文字 |
| `--ink-soft` | `#333333` | `#d0d0d0` | 次级文字、正文说明 |
| `--muted` | `#5b5b5b` | `#b0b0b0` | 元数据、辅助说明 |
| `--subtle` | `#808080` | `#8a8a8a` | 占位符、装饰性标记 |
| `--disabled` | `#a0a0a0` | `#777777` | 禁用文字 |
| `--accent` | `#0078d7` | `#4da6ff` | 焦点、主操作边框、进度填充、激活指示 |
| `--accent-hover` | `#106ebe` | `#75b9ff` | 强调色悬停 |
| `--accent-ink` | `#004578` | `#cce8ff` | 链接、选中态图标、激活导航图标 |
| `--accent-soft` | `#cce8ff` | `#1e4468` | 导航/标签强调底色 |
| `--selected` | `#cce8ff` | `#1e4468` | 表格行选中底色 |
| `--selected-text` | `#000000` | `#ffffff` | 选中态文字 |
| `--on-accent` | `#ffffff` | `#061a2c` | 强调底色上的文字 |
| `--accent-border` | `#9cc9ef` | `#3b6c99` | 激活项、标签强调边框 |
| `--accent-border-soft` | `#b8d6ef` | `#31506b` | 顶栏/导航悬停弱边框 |
| `--hover-border` | `#c5dff5` | `#3a5873` | 列表项/导航悬停边框 |
| `--btn-hover-border` | `#7fb3e0` | `#4d7fa8` | 按钮悬停边框 |

### 颜色：语义状态、文件类型与风险等级

| 令牌 | 浅色 | 深色 | 用途 |
| --- | --- | --- | --- |
| `--green` | `#107c10` | `#4ed164` | 已连接、已同步、完成状态点/文字 |
| `--amber` | `#9d5d00` | `#e8b24a` | 待定、缺失、警告状态 |
| `--danger` | `#c42b1c` | `#ff6b5e` | 失败、不可访问、错误文字 |
| `--success-bg` / `--failure-bg` | `#dff6dd` / `#fde7e9` | `#1c3a1c` / `#4a1f1f` | 完成/失败图标底色 |
| `--folder-ink` / `--folder-bg` / `--folder-border` | `#b07a00` / `#fff4ce` / `#e4d08e` | `#f0c36a` / `#3a3220` / `#6b5a2c` | 目录图标 |
| `--video-ink` / `--video-bg` / `--video-border` | `#5b2c8c` / `#f0e6ff` / `#d8c6f0` | `#c7a6ff` / `#33264a` / `#5d4a85` | 视频文件图标 |
| `--archive-ink` / `--archive-bg` / `--archive-border` | `#006e8a` / `#e0f4fa` / `#b7dce6` | `#7fd4e8` / `#233840` / `#365d6a` | 压缩包图标 |
| `--risk-green-ink` / `--risk-green-bg` | `#0b5a0b` / `#dff6dd` | `#c8f5c8` / `#1c3a1c` | 绿色/低风险确认 |
| `--risk-yellow-ink` / `--risk-yellow-bg` | `#6b4500` / `#fff4ce` | `#ffe4a3` / `#423414` | 黄色/中风险确认 |
| `--risk-red-ink` / `--risk-red-bg` | `#8a1f14` / `#fde7e9` | `#ffd0cb` / `#4a1f1f` | 红色/高风险确认 |

风险提示的文案与确认规则以 [风险提示分级](RISK-WARNINGS.md) 为准；颜色只表达等级，不单独承担含义。

### 颜色：控件、标题栏与特殊表面

| 令牌 | 浅色 | 深色 | 用途 |
| --- | --- | --- | --- |
| `--titlebar-start` / `--titlebar-end` | `#0a5eb5` → `#4aa8f0` | `#083b70` → `#0a5ea8` | 对话框经典蓝色标题栏渐变 |
| `--titlebar-text` | `#ffffff` | `#ffffff` | 标题栏文字 |
| `--titlebar-btn-ink` | `#111111` | `#111111` | 标题栏关闭按钮文字/图标 |
| `--titlebar-btn-top` / `--titlebar-btn-bottom` | `#ffffff` / `#dcdcdc` | 同浅色 | 标题栏按钮渐变 |
| `--titlebar-btn-border` | `#555555` | `#555555` | 标题栏按钮边框 |
| `--titlebar-btn-top-hover` / `--titlebar-btn-bottom-hover` | `#f0f8ff` / `#cce4f7` | 同浅色 | 标题栏按钮悬停 |
| `--titlebar-btn-border-hover` | `#222222` | `#222222` | 标题栏按钮悬停边框 |
| `--topbar-top` | `#fafafa` | `#333333` | 主窗口顶栏渐变起点（终点为 `--window-bg`） |
| `--btn-top` / `--btn-bottom` | `#ffffff` / `#e9e9e9` | `#3a3a3a` / `#2c2c2c` | 标准按钮渐变 |
| `--btn-primary-top` / `--btn-primary-bottom` | `#ffffff` / `#eef7ff` | `#3c4c5c` / `#2a3a48` | 主按钮渐变 |
| `--notice-bg` / `--notice-ink` | `#ffffe1` / `#111111` | `#3a3a2a` / `#ffffff` | 底部轻提示（经典工具提示色） |
| `--danger-btn-ink` / `--danger-btn-bg` / `--danger-btn-bg-hover` / `--danger-btn-border` | `#ffffff` / `#c42b1c` / `#a6281b` / `#8a1f14` | 同浅色 | 高风险确认按钮 |
| `--warning-btn-ink` / `--warning-btn-bg` / `--warning-btn-bg-hover` / `--warning-btn-border` | `#111111` / `#f7d98a` / `#f2c965` / `#b48b36` | 同浅色 | 中风险确认按钮 |
| `--ok-border` / `--warn-border` / `--warn-banner-border` / `--bad-border` / `--bad-banner-border` | `#9bc79b` / `#d9bd6e` / `#e0c26a` / `#d99f99` / `#e8a29c` | `#2f6b3f` / `#8a6a24` / `#8a6a24` / `#8f3a33` / `#8f3a33` | 风险标签、提示条边框 |
| `--scroll-track` / `--scroll-thumb` / `--scroll-thumb-border` / `--scroll-thumb-hover` | `#f0f0f0` / `#cdcdcd` / `#979797` / `#a6a6a6` | `#262626` / `#4a4a4a` / `#6a6a6a` / `#5c5c5c` | 滚动条 |
| `--qr-bg` / `--media-bg` / `--media-canvas` | `#ffffff` / `#0b0b0b` / `#000000` | 同浅色 | 二维码白底、媒体预览背景与画布 |

### 字体与字号

- 界面字体 `--font-ui`：`"Microsoft YaHei UI", "Microsoft YaHei", "Segoe UI", Tahoma, sans-serif`。中文优先使用系统微软雅黑 UI，英文回退 Segoe UI / Tahoma；不使用像素字体。
- 等宽字体 `--font-mono`：`Consolas, "Cascadia Mono", "Lucida Console", monospace`，用于范围查询结果等机器输出。
- 正文默认 `13px`、行高 `1.45`；标题行高 `1.2–1.3`。

| 令牌 | 字号 | 角色 |
| --- | --- | --- |
| `--text-2xs` | `10px` | 快捷键提示、极紧凑标签 |
| `--text-xs` | `11px` | 元数据、容量说明、状态点标签 |
| `--text-sm` | `12px` | 辅助说明、表头、路径链接、次级操作 |
| `--text-md` | `13px` | 正文、按钮、表格、输入框、导航、说明段落 |
| `--text-lg` | `14px` | 空状态标题、设置项动作箭头 |
| `--text-xl` | `15px` | 顶部品牌与抽屉标题 |
| `--text-2xl` | `16px` | 风险确认标题 |
| `--text-title` | `22px` | 页面主标题（如“我的空间”） |

数字列（数量、大小、速度、剩余时间）统一使用 `font-variant-numeric: tabular-nums` 并右对齐。

### 间距、尺寸与圆角

- 间距以 `2px` 为基本单位；常用档位为 `4 / 6 / 8 / 10 / 12 / 14 / 16 / 18 / 22 / 30px`。`1 / 3 / 5px` 只用于边框对齐或紧凑控件的局部微调。
- 主窗口外留白 `4px`，窗口描边 `1px`；主内容区内边距 `18px 22px 30px`。
- 关键尺寸令牌：

| 令牌 | 值 | 用途 |
| --- | --- | --- |
| `--topbar-height` | `46px` | 顶栏高度 |
| `--workspace-sidebar-width` | `224px` | 侧栏宽度 |
| `--workspace-sidebar-width-compact` | `208px` | `≤1180px` 视口侧栏宽度 |
| `--workspace-drawer-width` | `316px` | 传输队列抽屉宽度（`≤1180px` 隐藏） |
| `--settings-nav-width` | `196px` | 设置对话框左侧导航宽度 |
| `--nav-item-height` | `34px` | 主导航项高度 |
| `--settings-nav-item-height` | `32px` | 设置导航项高度 |
| `--table-row-height` | `38px` | 文件表格行高 |
| `--table-head-height` | `30px` | 文件表头高度 |
| `--control-height` | `28px` | 按钮、搜索框、输入框/下拉框高度 |
| `--titlebar-height` | `28px` | 对话框标题栏高度 |
| `--focus-width` | `2px` | 键盘焦点外轮廓宽度 |

- 圆角：`--radius-xs: 1px`（输入框/下拉框）、`--radius-sm: 2px`（按钮、卡片、图标容器、风险标签）、`--radius-md: 3px`（空状态图标）、`--radius-pill: 9px`（侧栏计数胶囊）；窗口、对话框和表格保持直角（`0`），头像与单选按钮使用 `50%`。
- 图标：常规操作使用 16px 线框 SVG（工具栏 14–15px，按钮 14px，导航/表格 16px，空状态 22px）；品牌标记与应用图标使用独立的 64px 等轴几何图稿，Windows ICO 提供 16–256px 多尺寸栅格。

### 阴影与遮罩

| 令牌 | 浅色/深色值 | 用途 |
| --- | --- | --- |
| `--shadow-window` | `0 1px 4px rgb(0 0 0 / 14%)` | 主窗口外壳 |
| `--shadow-soft` | `0 1px 2px rgb(0 0 0 / 8%)` | 面板、任务卡片（浅色） |
| `--shadow-dialog` | `0 8px 28px rgb(0 0 0 / 28%)`（深色 `0 10px 32px rgb(0 0 0 / 55%)`） | 设置/风险/预览对话框 |
| `--shadow-notice` | `0 2px 8px rgb(0 0 0 / 22%)` | 底部轻提示 |
| `--backdrop` | `rgb(0 0 0 / 28%)`（深色 `rgb(0 0 0 / 55%)`） | 模态对话框背景遮罩 |

## 组件规范

### 窗口外壳与顶栏

- 应用窗口为浅灰主体 + `1px` 强边框 + 轻窗口阴影；不使用圆角窗口。
- 顶栏高 `46px`，顶部微渐变 `--topbar-top → --window-bg`，底部 `1px --border-soft` 分隔线。
- 品牌区由 28px 品牌标记和 15px 粗体名称组成；空间切换器与工具按钮为无边框文字按钮，悬停时出现浅蓝底 + 弱边框。
- 搜索框为白底、`1px --border` 边框、`28px` 高；悬停加深边框，聚焦时边框变为 `--accent` 并外扩 `1px` 蓝色光环（合计 2px 视觉焦点）。右侧保留 `Ctrl K` 快捷键提示。
- 状态胶囊（挂载盘符、连接状态）使用 `--accent-soft` 或中性表面 + 弱边框；连接状态点与文字同时表达状态。

### 侧栏与导航

- 主导航项高 `34px`；默认无底色，悬停显示 `--surface-hover` + `--hover-border`；激活项使用 `--selected` 底色、`--accent-border` 边框、左侧 `3px --accent` 内嵌指示条和加粗文字。
- 导航计数胶囊使用 `--radius-pill`，并启用 `tabular-nums`（等宽数字）。
- 底部存储摘要卡片使用 `--surface-soft` + `1px --border-soft` 边框；进度条高 `8px`，白/深色轨道 + `1px --border`，填充色 `--accent`。

### 文件浏览与表格

- 文件面板白底、`1px --border` 外框；工具条高 `40px`，底色 `--surface-soft`，底部 `1px --border-soft`。
- 表头高 `30px`，底色 `--surface-soft`；表头文字使用 `12px --muted`，表头行粘性固定在滚动容器顶部。
- 数据行高 `38px`；悬停底色 `--surface-hover`；选中行底色 `--selected` 并在首列显示左侧 `3px --accent` 指示条。表格行不使用圆角。
- 文件图标为 `26px` 带弱边框的小色块，按目录/视频/压缩包/普通文件使用对应语义令牌；数字列右对齐并使用等宽数字。
- 窄容器（容器宽度 `<680px`）自动切换为纵向卡片列表，使用 `data-label` 呈现字段名；不隐藏字段、不缩小字号。
- 空状态使用 22px 图标容器 + 加粗标题 + 说明文字，居中排列在白底区域。

### 传输队列抽屉

- 抽屉宽 `316px`，左侧 `1px --border-soft` 分隔；`≤1180px` 视口隐藏。
- 任务卡片使用 `--surface`、`1px --border-soft`、`--radius-sm`、`--shadow-soft`；运行中、完成、失败、取消通过状态文字与进度共同区分。
- 进度条高 `8px`、带边框轨道和 `--accent` 填充；失败或取消任务保留原因文本，使用 `--danger` 并允许自动换行。
- 完成态图标使用成功/失败底色令牌（`--success-bg` / `--failure-bg`）。

### 按钮

| 状态 | 规范 |
| --- | --- |
| 默认 | 高 `28px`，`1px --border`，`--radius-sm`，`--btn-top → --btn-bottom` 垂直渐变，主文字色 `--ink` |
| 悬停 | 底色 `--surface-hover`，边框 `--btn-hover-border` |
| 按下 | 底色 `--surface-active`，边框 `--accent`，不位移、不加厚阴影 |
| 主按钮 `.primary` | `2px --accent` 边框 + 加粗文字 + `--btn-primary-top → --btn-primary-bottom` 渐变 |
| 禁用 | 文字 `--disabled`，底色 `--surface-soft`，边框 `--border-soft`，`cursor: not-allowed` |
| 图标按钮 | 透明底、`1px` 透明边框，悬停出现 `--surface-hover` + `--accent-border`；激活时使用 `--surface-active` + `--accent-border` |
| 危险/警告按钮 | 风险对话框内使用 `--danger-btn-*` / `--warning-btn-*` 令牌；禁用时回到普通禁用样式 |

按钮文案使用明确动词；同一对话框最多一个主操作（2px 蓝框）。

### 输入框、下拉框、复选框与单选框

- 输入框与下拉框高 `28px`，白/深色表面、`1px --border`、`--radius-xs`；悬停边框加深为 `--border-strong`。
- 聚焦状态：边框变为 `--accent`，外扩 `1px` 同色光环（共 2px）；不使用浏览器默认外观。
- 占位符使用 `--subtle`；禁用状态使用 `--surface-soft` 与 `--disabled`。
- 复选框/单选框尺寸 `14px`，`1px --border-strong` 边框、直角/圆形；选中时显示 `--accent` 勾选或圆点图形；键盘焦点使用 `2px --accent` 外轮廓、`1px` 外偏移。

### 对话框、设置面板与风险确认

- 对话框卡片使用 `--window-bg`、`1px --border-strong` 直角外框和 `--shadow-dialog`；背景遮罩 `--backdrop`。
- 标题栏高 `28px`，使用 `--titlebar-start → --titlebar-end` 水平渐变、白色 `13px` 粗体标题；右侧关闭按钮为 `22×20px` 浅灰渐变按钮（`--titlebar-btn-*`），悬停时变浅蓝。标题文字固定位于深色起点一侧，保证对比度。
- 设置对话框宽 `min(1040px, 100vw - 24px)`：左侧 `196px` 导航 + 右侧内容区；内容按“连接、导入与同步、缓存与加密、更新与诊断、外观与挂载、恢复与管理”分组。
- 设置内容区内的分组卡片使用 `--surface-soft`、`1px --border-soft`、`--radius-sm`；每行主标题 + 次级说明，行间用 `1px --border-soft` 分隔。
- 挂载设置区在挂载控件下方展示 WinFsp 组件状态与版权归属（`settings-attribution`，`--text-xs --muted`）；仓库链接使用 `link-button`（`--accent-ink` 下划线，悬停取消下划线），满足 WinFsp FLOSS 例外的界面版权与仓库链接要求。
- 风险对话框宽 `min(460px, 100vw - 24px)`，绿色/黄色/红色徽章与等级说明块使用对应 `--risk-*-ink/bg` 令牌；必须在按钮、说明文案和等级上同时表达风险。
- 风险确认按钮位于右下角，顺序为非破坏性操作在左、确认操作在右；禁用的确认按钮保持可见但使用禁用样式。

### 提示、进度与滚动条

- 底部轻提示 `.notice` 使用 `--notice-bg`、`--notice-ink`、`1px --border-strong`、`--shadow-notice`，默认透明并下移，显示时淡入并上移（140ms）；不拦截鼠标事件。
- 进度条统一 `8px` 高、白/深色轨道 + `1px --border`，填充 `--accent`；过渡 `width 180ms ease`。
- 滚动条宽/高 `14px`，轨道与滑块使用 `--scroll-*` 令牌；Firefox 使用 `scrollbar-color` 跟随令牌。

## 经典 Windows 规范对照与刻意偏离

| 项目 | Windows Classic 参照 | Tele-Drive 实现 | 原因 |
| --- | --- | --- | --- |
| 窗口主体与表面 | 按钮面 `#C0C0C0` / Windows 2000 `#D4D0C8`，窗口 `#FFFFFF`，高亮 `#0A246A` | 窗口 `#F0F0F0` / 深色 `#2B2B2B`，表面 `#FFFFFF` / `#1F1F1F`，强调色 `#0078D7` / `#4DA6FF` | 降低大面积灰色疲劳，提升现代高对比屏幕下的焦点可见性 |
| 3D 边框 | 2px 分层高低光外凸/内凹 | `1px` 边框 + 悬停/激活时蓝色描边 + 克制按钮渐变 | 回应“更清爽”的经典工具窗口方向，减少视觉噪声 |
| 标题栏 | 深蓝至浅蓝渐变，系统标题字体 | `#0A5EB5 → #4AA8F0`（深色 `#083B70 → #0A5EA8`），`13px` 微软雅黑 UI 粗体 | 保留经典轮廓，同时适配中文与深色主题 |
| 字体 | Tahoma / SimSun 9pt（约 12px），小尺寸位图感 | 微软雅黑 UI `13px` 正文，11/12px 辅助文字，无像素字体 | 中文可读性与高 DPI 清晰度优先 |
| 控件高度 | 标准按钮/输入框约 23px | `28px` 按钮/输入框/搜索框，表格行 `38px` | 适应现代鼠标精度与键盘焦点环，保持紧凑密度 |
| 焦点 | 1px 虚线焦点矩形 | `2px --accent` 外轮廓 + 输入域 1px 边框/1px 光环 | 深色与浅色主题下都清晰可辨 |
| 进度条 | 经典分段蓝块 | `8px` 细轨道 + 实心蓝色填充 | 更易读的连续进度，同时保留轨道边框与状态文字 |
| 深色主题 | Windows Classic 没有原生深色主题 | 独立语义令牌的深蓝灰高对比变体 | 现代桌面夜间使用需求；不是简单反色 |
| 图标 | 16/32px 像素图标 | 16px 线框 SVG，配语义色块 | 高 DPI 清晰、可缩放、减少像素资产维护 |

## 可访问性要求

- 关键文本对比度（WCAG 2.1 相对亮度计算）：

| 组合 | 浅色 | 深色 |
| --- | --- | --- |
| 主文字 / 窗口底 | `16.57:1` | `12.42:1` |
| 主文字 / 表面 | `18.88:1` | `14.46:1` |
| 次级文字 / 窗口底 | `11.09:1` | `9.18:1` |
| 辅助文字 / 表面 | `6.79:1` | `7.60:1` |
| 选中行文字 / 选中底 | `14.89:1` | `8.85:1` |
| 强调文字 / 窗口底 | `8.68:1` | `11.16:1` |
| 状态色（绿/红/琥珀）/ 表面 | `5.37 / 5.66 / 5.25:1` | `8.34 / 5.90 / 8.55:1` |

  禁用文字（浅色 `2.29:1`、深色 `3.16:1`）不受 WCAG 文本对比度约束，但必须与可用状态有明确视觉和属性区分。标题栏白色文字位于深色渐变起点（浅色 `6.40:1`），渐变末端不承载文字。

- 所有可交互控件在键盘聚焦时都有可见焦点；全局使用 `2px` 蓝色外轮廓，输入类使用边框 + 光环。
- 状态不能只靠颜色：连接、任务、文件和风险等级都有文字标签或图标配合。
- 支持 `prefers-reduced-motion: reduce`，关闭过渡与动画时长；不依赖动画表达状态。
- 长错误信息允许换行（`overflow-wrap: anywhere`），机器输出区允许 `pre-wrap`；不在窄窗口下用缩小字号掩盖溢出。
- 窄视口（`≤760px`）保留搜索、主内容和关键操作，隐藏侧栏、连接胶囊等次要信息；设置导航转为横向可滚动标签。

## 验收与维护清单

新增或修改界面前逐项检查：

1. 只使用 `:root` / 深色块中的令牌；背景、边框、文字、状态色、字号、圆角均无裸值。
2. 同时检查浅色与深色主题，确认悬停、按下、聚焦、选中、禁用状态完整。
3. 检查 `1440×900`、`1280×720`、窄窗口和 `680px` 容器断点下的布局；表格切换为卡片布局后字段完整。
4. 用键盘走通主要流程（包括 `Ctrl+K` 聚焦搜索、对话框焦点、Tab 顺序与 Esc 关闭）；焦点始终可见。
5. 验证错误、空、加载、离线、失败、受限和完成状态具备文字说明与重试/恢复入口。
6. 运行 `npm run build`、`npm run test:ui`、`cargo test --workspace`；提交前确保 `git diff --check` 通过。
7. 修改组件时用模拟数据检查中英文与浅深主题，并按[验收步骤](VALIDATION.md)记录结果。

最近一次令牌收口（2026-12-21）：`:root` 之外的裸颜色、裸 `font-size` 与未令牌化圆角数量均为 0；字号统一收敛到 8 级阶梯（10/11/12/13/14/15/16/22px）。

### 应用图标

银灰硬盘与向右上方飞出的蓝色纸飞机共用深蓝轮廓。绿色指示灯是图标装饰，连接状态以顶栏文字为准。16–24px 版本省略机身投影和灯光高光。源图见 [品牌图标](brand/tele-drive-icon.svg)。
