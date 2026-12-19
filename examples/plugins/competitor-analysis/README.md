# competitor-analysis：竞品分析 recipe

`types: ["recipe"]` 的参考插件，**无运行入口（无 `command`）**，只提供模板与 AI 提示词片段。用于把「竞品分析」这个常见场景当插件使用：AI 读目录、套模板、按提示词产出，再用 `runenote check-note` 风格的检查表自查。

## 包含内容

| 文件 | 作用 |
|---|---|
| `templates/report.md` | `kind: report`、`status: draft` 模板：竞品矩阵 / 证据 / 结论（成果·教训·展望） / 风险 / 后续 |
| `prompts/competitor.md` | 给 AI 的提示词片段：约束凭空捏造、要求标注证据口径、分项写结论/风险/后续 |
| `plugin.json` | 清单：声明 `types: ["recipe"]`，无 `command` |

## 如何使用

### 1. 安装到插件目录

把本目录完整复制到应用数据目录的插件目录：

- Linux：`~/.config/runenote/plugins/competitor-analysis/`
- macOS：`~/Library/Application Support/RuneNote/plugins/competitor-analysis/`
- Windows：`%APPDATA%\RuneNote\plugins\competitor-analysis/`

（或 `$RUNENOTE_APP_DIR/plugins/competitor-analysis/`。）

### 2. 发现模板

模板发现顺序（见 `docs/PLUGIN-FRAMEWORK-PLAN-2026-12-19.md` §2.2）：

1. `vault/templates/<name>.md` —— 用户自带模板（优先覆盖）
2. `app_dir/plugins/<id>/templates/<name>.md` —— 插件模板，即本 recipe 提供的 `templates/report.md`
3. 内置模板（core 兜底）

AI 或 CLI 的「从模板新建」会按此顺序列出；选择 `report` 即可得到竞品分析骨架。

### 3. 让 AI 按 recipe 工作

把 `prompts/competitor.md` 的内容作为提示词片段发给 AI（或由 AI 面板自动拼进系统提示词），示例：

```
请按 examples/plugins/competitor-analysis/prompts/competitor.md 的要求，
使用 templates/report.md 模板，完成对「竞品 A / 竞品 B」的竞品分析。
已收集材料贴在下方：……
```

AI 会输出带 frontmatter 的 Markdown；你再把结果保存为 vault 里的笔记（如 `reports/competitor-2026-12.md`）。

### 4. 检查与验收

- frontmatter 是否包含 `kind: report`、`status: draft`、`date`、`evidence`？
- 竞品矩阵每行是否都有对应的证据出处？
- 风险项是否都带了可能性/影响/应对？
- 后续待办是否用 `- [ ] #编号 ★ 条目` 格式？

## 如何改成自己的

- 改 `templates/report.md` 的小节、表格列、示例占位符，即可得到自己团队的报告模板。
- 改 `prompts/competitor.md` 的约束，即可改变 AI 的行为（如加「输出英文」、「加 SWOT 小节」）。
- 改 `plugin.json` 里的 `label`、`tags` 等元数据；不需要改代码，因为 recipe 类插件没有运行入口。
- 想让该 recipe 能直接发布，可配合 `edgeever-publish` 插件：报告写完后用 `runenote publish edgeever-publish <note-path>` 推到 EdgeEver。
