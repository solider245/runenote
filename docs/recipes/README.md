# RuneNote recipes：按配方工作

本目录放「recipe」页面：每个 recipe 一页，写清「这个流程做什么 / 需要哪个插件或模板 / 给 AI 的提示词示例 / 怎么改成自己的」。用户直接说「按 docs/recipes/竞品分析.md 帮我改」，AI 照文档改模板或插件即可，无需动核心代码。

## 现有 recipe

- [竞品分析（report）](competitor-analysis.md)
- [变更台账（ledger）+ EdgeEver 发布](change-ledger.md)
- [故障复盘（incident review）](incident-review.md)

## 什么是 recipe

recipe 是 RuneNote 的「AI 操作配方」，由一组**模板 + 提示词 + 检查约定**组成，以插件形式存在（`types: ["recipe"]`），无运行入口，无网络，不改 vault：

- `templates/*.md`：带 frontmatter 的 Markdown 模板（如 `kind: report`、`status: draft`、`date: {{date}}`）。
- `prompts/*.md`：给 AI 的提示词片段，约束 AI 按什么结构、什么规则产出内容。
- `plugin.json`：清单，声明 `types: ["recipe"]` 与模板/提示词清单；无 `command`，无权限要求。

recipe 的核心价值：让重复场景（竞品分析、变更台账、故障复盘、决策记录……）可复制、可修订、可由 AI 稳定复现。

## 如何让 AI 按 recipe 工作

建议的 AI 使用流程（也是 `docs/PLUGIN-FRAMEWORK-PLAN-2026-12-19.md` §4.1 的理想路径）：

1. **装插件**：把 recipe 目录复制到 `app_dir/plugins/<id>/`，运行 `runenote plugins validate <id>`。
2. **新建笔记**：在「从模板新建」或 CLI `runenote template new <name>` 里选 recipe 的模板（如 `report`），得到带 frontmatter 的骨架。
3. **喂提示词**：把 `prompts/<id>.md` 的内容连同收集的材料一起发给 AI（AI 面板可自动拼进系统提示词）。
4. **填内容**：AI 按模板小节产出 Markdown；你复核证据、补全 `evidence`、`rollback` 等字段。
5. **自查**：用 `runenote check-note <path>` 风格的检查（缺 evidence、缺 rollback、未勾选待办等只提示，不阻止保存）。
6. **导出/发布**：如有 publish 插件（如 `edgeever-publish`），用 `runenote publish <id> <note-path>` 推到目标系统；否则复制 Markdown 即可。

## 模板与插件发现顺序

AI 或 UI 列出可用模板时，按以下优先级（越前越优先）：

1. `vault/templates/<name>.md` —— 用户自带模板，最高优先级，用于覆盖内置/插件模板。
2. `app_dir/plugins/<id>/templates/<name>.md` —— 插件自带模板，如 `competitor-analysis` 提供的 `templates/report.md`。
3. 内置模板（core 兜底）。

模板本身带 `kind` 与 `description`；`kind` 决定 AI 默认提示词、默认模板、检查规则（`report / ledger / daily / decision / checklist / handoff / runbook / lesson / glossary / note`）。

## 如何改成自己的

- **改模板**：编辑 `templates/*.md` 的小节、表格列、占位符（`{{date}}` `{{time}}` `{{weekday}}` `{{title}}`），直接得到自己的报告格式；放到 `vault/templates/` 即覆盖同名插件模板。
- **改提示词**：编辑 `prompts/*.md` 的约束（如「不许凭空捏造」「每条需标证据出处」「输出英文」），无需改代码。
- **新 recipe**：复制 `examples/plugins/competitor-analysis/` 为 `app_dir/plugins/<你的id>/`，改 `plugin.json` 的 `id`/`description`，替换 `templates/` + `prompts/`，再 `runenote plugins validate` 即可被发现。
- **配合发布**：如需把 recipe 产出推到外部系统，新增或复用 publish 插件（如 `edgeever-publish`），并在 recipe 页面里写明发布步骤。
