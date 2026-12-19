# competitor-analysis：竞品分析 recipe

`types: ["recipe"]` 的参考插件，**无运行入口（无 `command`，无权限声明，不联网）**，只提供模板与 AI 提示词片段。用于把「竞品分析」这个常见场景当插件使用：AI 读目录、套模板、按提示词产出，再对照模板的验收项自查。

## 包含内容

| 文件 | 作用 |
|---|---|
| `plugin.json` | 清单：声明 `types: ["recipe"]`，无 `command`，无 `permissions` |
| `templates/competitor.md` | `kind: report`、`status: draft` 模板：一句话结论 / 事实与证据 / 对比表 / 差异与机会 / 待验证 |
| `prompts/analyze.md` | 给 AI 的提示词片段：约束不捏造、标证据口径、按模板小节产出 |
| `templates/report.md`、`prompts/competitor.md` | 原有的通用竞品报告模板与提示词（保留兼容） |

## 模板字段（`templates/competitor.md` frontmatter）

| 字段 | 含义 | 填写说明 |
|---|---|---|
| `kind` | 笔记类型 | 固定 `report`（core 识别的内置 kind） |
| `status` | 草稿状态 | 固定 `draft` |
| `date` | 日期 | `{{date}}` 由模板渲染填充 |
| `description` | 描述 | 模板说明 |
| `competitor` | 竞品名 | 填具体竞品，如未知留空 |
| `category` | 类别 | 所在市场/品类 |
| `as_of` | 分析基准日期 | 材料截止日期，如 `2026-12-19` |
| `platforms` | 支持平台 | 字符串列表，无则 `[]` |
| `pricing` | 定价 | 有则填，未知则留空 |
| `sources` | 来源列表 | 所有引用出处 |
| `evidence` | 证据列表 | 正文引用的证据条目 |
| `last_checked` | 最后核验时间 | 最近一次核实事实的时间 |
| `our_difference` | 我们的差异 | 本产品相对竞品的差异一句总结 |

正文小节：**一句话结论** / **事实与证据** / **对比表** / **我们的差异与机会** / **待验证**。

## 如何使用

### 1. 安装到插件目录

把本目录完整复制到应用数据目录的插件目录：

- Linux：`~/.config/runenote/plugins/competitor-analysis/`
- macOS：`~/Library/Application Support/RuneNote/plugins/competitor-analysis/`
- Windows：`%APPDATA%\RuneNote\plugins\competitor-analysis/`

（或 `$RUNENOTE_APP_DIR/plugins/competitor-analysis/`。）

### 2. 验证

```bash
runenote plugins validate competitor-analysis
```

### 3. 新建报告笔记

从模板新建（CLI 示例）：

```bash
runenote template new competitor --title "竞品 A vs 本产品" --vault <vault>
```

得到带 frontmatter 的骨架后，保存为 vault 里的笔记（如 `reports/competitor-2026-12.md`）。

### 4. 让 AI 按 recipe 工作

把 `prompts/analyze.md` 的内容连同收集的材料一起发给 AI（AI 面板可自动拼进系统提示词），例如：

```
请按 examples/plugins/competitor-analysis/prompts/analyze.md 的要求，
使用 templates/competitor.md 模板，完成对「竞品 A / 竞品 B」的竞品分析。
已收集材料贴在下方：……
```

AI 会输出带 frontmatter 的 Markdown；你再把结果保存为 vault 笔记，并复核证据、补全 `evidence`、`last_checked`、`our_difference` 等字段。

### 5. 检查与验收

- frontmatter 包含 `kind: report`、`status: draft`、`date`、`description`；
- `一句话结论` 不超过三句话；
- 事实与证据每条有来源/时间/口径，未知项用 `—`，无凭空捏造的功能或定价；
- 对比表同一列只放同维度信息；
- `我们的差异与机会` 分“差异/机会/风险”写；
- `待验证` 用 `- [ ] #编号 ★ 条目` 格式。

## 无核心依赖

本 recipe 是纯文本插件：不新增 core 数据模型、不新增同步类型、不修改 `src/`，不联网、不写 vault 以外的文件。vault 始终可被人类与任意 agent 直接读写；模板可放到 `vault/templates/competitor.md` 由用户自行覆盖改成团队自己的格式。

## 可选发布

报告写完后，如需沉进 EdgeEver，可配合 `edgeever-publish` 插件：

```bash
runenote publish edgeever-publish reports/competitor-<...>.md --dry-run
runenote publish edgeever-publish reports/competitor-<...>.md
```

更多细节见 `docs/recipes/competitor-analysis.md` 与 `docs/PLUGIN-FRAMEWORK-PLAN-2026-12-19.md`。
