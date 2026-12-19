# Recipe：竞品分析（report）

## 场景

需要对 2~4 个竞品做横向对比并给出结论，常见于产品/技术选型周评、季度竞品复盘。核心痛点是「结论拍脑袋、证据找不到、矩阵列不齐」。本 recipe 约定：只谈用户提供的竞品，每条关键信息必须标来源与时间/口径，输出 `kind: report`、`status: draft` 的笔记。

## 涉及文件

| 文件 | 位置 | 作用 |
|---|---|---|
| 插件清单 | `examples/plugins/competitor-analysis/plugin.json` | `types: ["recipe"]`，无 `command` |
| 报告模板 | `examples/plugins/competitor-analysis/templates/report.md` | `kind: report` / `status: draft` / `date: {{date}}`，含矩阵/证据/结论/风险/后续 |
| AI 提示词 | `examples/plugins/competitor-analysis/prompts/competitor.md` | 约束 AI 按 template 产出、不捏造、标证据 |

## 步骤

1. **安装 recipe**（一次性）：
   ```bash
   cp -r examples/plugins/competitor-analysis ~/.config/runenote/plugins/
   runenote plugins validate competitor-analysis
   ```
2. **新建报告笔记**：按模板 `report` 新建 `reports/competitor-<竞品>-<日期>.md`，frontmatter 示例：
   ```yaml
   ---
   kind: report
   status: draft
   date: 2026-12-19
   tags: [competitor, analysis]
   evidence: []
   rollback: ""
   ---
   ```
3. **给 AI 提示词**（示例，可直接复制到 AI 面板）：
   ```
   请按 examples/plugins/competitor-analysis/prompts/competitor.md 的要求，
   使用 templates/report.md 模板，完成对「竞品 A / 竞品 B」的竞品分析。
   已收集材料如下：
   - 竞品 A 定价页：https://...（2026-12-18 抓取）
   - 竞品 B 更新日志 rev=abc1234：https://...
   只分析这两个竞品，每条关键信息在 `证据` 小节标明出处与时间。
   ```
4. **复核与补全**：检查 `一句话结论` 是否超三句话；`证据` 小节每条是否有来源/时间；`后续` 是否用 `- [ ] #编号 ★ 条目` 格式。
5. **自查**：对照模板小节与证据要求人工/AI 检查（`check-note` 检查命令尚未实现，规划见插件方案 §2.1）。
6. **可选发布**：如需沉进 EdgeEver，用 `edgeever-publish` 插件（默认 notebook 为 `03`；可在 `app_dir/plugin-data/edgeever-publish/config.json` 改 `notebook`）：
   ```bash
   runenote publish edgeever-publish reports/competitor-<...>.md --dry-run
   runenote publish edgeever-publish reports/competitor-<...>.md
   ```

## 证据与验收要求

验收通过需同时满足：

- [ ] frontmatter 包含 `kind: report`、`status: draft`、`date`；
- [ ] `一句话结论` 不超过三句话；
- [ ] 竞品矩阵每行至少对应一条 `证据` 出处，且出处带时间/口径（链接、rev、路径、截图等）；
- [ ] 没有凭空捏造的功能、定价或近期动作（未知项用 `—`）；
- [ ] `风险` 小节每条带：描述 / 可能性 / 影响 / 应对；
- [ ] `后续` 待办用 `- [ ] #编号 ★ 条目`，可按编号勾选；
- [ ] `evidence` frontmatter 字段已列出引用的证据条目；
- [ ] dry-run 发布通过（若配合 `edgeever-publish`）：`python3 main.py` 干跑返回 `{"ok":true,...}`，不联网。

## 怎么改成自己的

- 改 `templates/report.md`：增删小节、改表格列、改占位符示例 → 得到自己团队的报告格式；放到 `vault/templates/report.md` 即最高优先级覆盖。
- 改 `prompts/competitor.md`：加约束（如「输出英文」「加 SWOT 小节」「结论必须带数字」） → 改变 AI 行为，无需改代码。
- 不需要发布？只保留模板与提示词，当纯本地写作配方用；需要发布？见上文第 6 步与 `edgeever-publish` 插件。
