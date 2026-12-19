# model-tracking：模型追踪 recipe

`types: ["recipe"]` 的参考插件，**无运行入口（无 `command`，无权限声明，不联网）**，只提供模板与 AI 提示词片段。用于把「追踪 AI 模型规格、定价、评测与变化」这个常见场景当插件使用：AI 读目录、套模板、按提示词产出，再对照模板自查。

## 包含内容

| 文件 | 作用 |
|---|---|
| `plugin.json` | 清单：声明 `types: ["recipe"]`，无 `command`，无 `permissions` |
| `templates/model.md` | `kind: report`、`status: draft` 报告模板：一句话结论 / 规格与价格（含来源日期） / 评测与证据 / 对比 / 追踪变化 / 待验证 |
| `templates/model-watch.md` | `kind: daily`、`status: draft` 观察笔记模板：每日/每次记录关注模型的变化、来源与影响 |
| `prompts/update.md` | 给 AI 的提示词片段：约束不捏造、标证据口径、按模板小节产出 |

## 模板字段

### `templates/model.md` frontmatter

| 字段 | 含义 | 填写说明 |
|---|---|---|
| `kind` | 笔记类型 | 固定 `report`（core 识别的内置 kind） |
| `status` | 文档状态 | 固定 `draft`（正文另填模型生命周期状态，如 GA/预览/已停止） |
| `date` | 日期 | `{{date}}` 由模板渲染填充 |
| `description` | 描述 | 模板说明 |
| `model_id` | 模型 ID | 如 `model-x`，未知则留空 |
| `provider` | 提供商 | 模型供应商 |
| `family` | 家族 | 所属模型家族 |
| `context_window` | 上下文窗口 | 有则填，未知则留空 |
| `pricing` | 定价 | 必须附来源日期，未知则留空 |
| `modalities` | 多模态 | 字符串列表，无则 `[]` |
| `release_date` | 发布日期 | 必须附来源日期，未知则留空 |
| `eval_date` | 评测日期 | 评测数据的日期，未知则留空 |
| `evidence` | 证据列表 | 正文引用的证据条目 |

正文小节：**一句话结论** / **规格与价格（含来源日期）** / **评测与证据** / **对比** / **追踪变化** / **待验证**。

### `templates/model-watch.md` frontmatter

| 字段 | 含义 |
|---|---|
| `kind` | 固定 `daily` |
| `status` | 固定 `draft` |
| `date` | 观察日期，`{{date}}` |
| `watched_model` | 关注模型 |
| `change` | 变化概述 |
| `source` | 变化来源与时间 |
| `impact` | 影响 |

正文小节：**日期** / **关注模型** / **变化** / **来源** / **影响** / **证据** / **后续**。

## 如何使用

### 1. 安装到插件目录

把本目录完整复制到应用数据目录的插件目录：

- Linux：`~/.config/runenote/plugins/model-tracking/`
- macOS：`~/Library/Application Support/RuneNote/plugins/model-tracking/`
- Windows：`%APPDATA%\RuneNote\plugins\model-tracking/`

（或 `$RUNENOTE_APP_DIR/plugins/model-tracking/`。）

### 2. 验证

```bash
runenote plugins validate model-tracking
```

### 3. 新建笔记

```bash
runenote template new model --title "模型 X 追踪" --vault <vault>
runenote template new model-watch --title "模型 X 观察" --vault <vault>
```

### 4. 让 AI 按 recipe 工作

把 `prompts/update.md` 的内容连同收集的材料一起发给 AI（AI 面板可自动拼进系统提示词），例如：

```
请按 examples/plugins/model-tracking/prompts/update.md 的要求，
使用 templates/model-watch.md 模板，记录「模型 X」的本次变化。
已收集材料贴在下方：……
```

AI 会输出带 frontmatter 的 Markdown；你再保存为 vault 笔记，并复核 `source`、`evidence`、发布日期与定价的日期口径。

### 5. 检查与验收

- frontmatter 包含 `kind`/`status`/`date`/`description`（`report` 或 `daily`）；
- 定价/发布日期等关键数据附来源日期，未知项留空或用 `—`，无凭空捏造的数字；
- 证据每条带出处与时间；
- `待验证`/`后续` 用 `- [ ] #编号 ★ 条目` 格式。

## 无核心依赖

本 recipe 是纯文本插件：不新增 core 数据模型、不新增同步类型、不修改 `src/`，不联网、不写 vault 以外的文件。vault 始终可被人类与任意 agent 直接读写；模板可放到 `vault/templates/` 由用户自行覆盖。

更多细节见 `docs/PLUGIN-FRAMEWORK-PLAN-2026-12-19.md`（plugin v1 协议）与 `docs/recipes/README.md`（recipe 用法）。
