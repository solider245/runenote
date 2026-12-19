# AI-first 文本协议（v1）

RuneNote 的笔记首先是给人和 AI 都能直接读写的普通 Markdown：**文件即 API，结构即协议**。
本协议只定义约定与提示，不引入私有格式，也不阻止任何保存。

## frontmatter

顶层 YAML frontmatter 可识别但不强制：

```yaml
---
kind: report           # report | ledger | daily | decision | checklist | handoff | runbook | lesson | glossary | note
status: draft          # draft | done | blocked | archived
date: 2026-12-20
tags: [competitor, ai]
evidence: []           # 可选：commit:... / rev=... / path:... / 数字+时间+口径
rollback: ""           # ledger/决策/变更类建议填
---
```

- `kind` 决定默认提示词、模板与检查规则；缺失或未知一律按 `note` 处理。
- `status` / `date` / `tags` 供 UI 与 AI 参考，不参与检查。
- `evidence` 与 `rollback` 是正文小节的补充：填了就算有，空值（`""`、`[]`、`{}`、`null`）不算。

## kind 与固定小节

模板提供骨架，`check-note` 只提示不强制：

| kind | 建议小节 |
|---|---|
| `report` | 一句话结论 / 证据 / 成果·教训·展望 |
| `ledger` | 日期 / 机器 / 改了什么 / 影响 / 回滚方式 / 复盘链接 |
| `daily` | 结论 / 动了什么 / 验证了什么 / 没做什么 / 遗留入口 |
| `decision` | 背景 / 选项 A·B·C / 取舍 / 决定 / 复盘条件 |
| `checklist` | `- [ ] #编号 ★ 条目`（AI 可按编号解析/勾选） |
| `handoff` | 目标 / 边界 / 验收 / 红线 / 文件所有权 |
| `runbook` | 步骤 + 精确命令 + 期望输出 |
| `lesson` | 现象 / 根因 / 修法 / 下次避坑 |
| `glossary` | 术语 / 定义 / 口径来源 |

模板发现顺序：`vault/templates/<name>.md` > `app_dir/plugins/<id>/templates/<name>.md` > 内置模板。
`runenote template list --json` 可列出全部模板及其 `kind`/来源。

## 证据与回滚约定

- 证据尽量可复核：`commit:<sha>`、`rev=<版本>`、`path:<文件>`、或「数字 + 时间 + 口径」。
- 变更类笔记（ledger/decision/发布）写清回滚点或回滚命令（`rollback` 字段或「回滚方式」小节）。
- 证据/回滚缺失只是提示，不是错误：AI 可以先起草，人再补。

## `runenote check-note`

```text
runenote check-note [--vault <dir>] [--json] [--all | <rel>...]
```

- 无窗口、不抢 GUI 单实例锁；`runenote --vault V check-note ...` 与
  `runenote check-note ... --vault V` 等价。
- `--all` 扫描 vault 全部 `.md`（跳过隐藏目录、构建目录与同步冲突副本）；否则检查给定的
  vault 相对 `.md` 路径（可多个，拒绝绝对路径与 `..`）。
- 规则只提示：正常运行**即使有提示也退出 0**；文件缺失/读取失败退出 1，参数错误退出 2。
- 未知/缺失 `kind` 当 `note`，不产生提示；`checklist` 只报告未勾选数量。

人读输出：`path: kind: message [rule]`；`--json`：

```json
{
  "ok": true,
  "files": [
    {
      "path": "reports/a.md",
      "kind": "report",
      "hints": [
        {"rule": "report.evidence", "message": "缺少「证据」（小节或 frontmatter evidence）"}
      ]
    }
  ]
}
```

失败时（`--json`）：`{"ok":false,"error":"..."}`。

## AI 面板与协议

AI 面板会按当前笔记的 frontmatter `kind` 自适应 system prompt：`report` 强调结论与证据、`ledger` 强调机器与回滚、`checklist` 提醒未勾选项，其余 kind 各有对应提示；`note` 或未知 kind 不追加任何指令。

- **检查笔记**：对当前笔记运行与 `check-note` 相同的规则，把 `kind` 与每条 hint（含规则 id）组装成检查/补全提示发给 AI，并自动附上笔记正文。无笔记只提示；无 AI 配置走原有错误提示。
- **导出对话**：把当前笔记的 AI 对话写成普通 Markdown 笔记 `AI对话/<原笔记名>.md`（标题 + `## User` / `## Assistant`；推理过程不导出）。同名文件不覆盖，追加时间后缀；空对话只提示。导出的是普通 `.md`，会随 vault 正常同步。

## 与插件的关系

插件（recipe/publish/command）读写的也是这份纯 Markdown 协议：recipe 插件只提供
模板与提示片段，publish/command 插件经 JSON over stdio 与宿主交互，不拥有 vault 的
唯一读写权。协议细节见 `docs/PLUGIN-FRAMEWORK-PLAN-2026-12-19.md`。
