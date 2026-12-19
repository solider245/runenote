# Recipe：故障复盘（incident review）

## 场景

生产/运维事故后需要尽快出复盘，并沉进 EdgeEver `03-变更与事故`。本 recipe 约定：`kind: report`（或自建 `kind: incident` 时按 `report` 小节处理），`evidence` 必填，发布后在笔记顶部标注 EdgeEver 笔记本。

## 涉及文件

- 模板：复用 `examples/plugins/competitor-analysis/templates/report.md` 的 `结论（成果 · 教训 · 展望）`，增补「现象 / 根因 / 修法 / 下次避坑」小节（与 `lesson` kind 对齐）。
- 提示词：复用 `examples/plugins/competitor-analysis/prompts/competitor.md`，加约束「现象需含时间与影响面，根因需具体到命令/配置/版本」。
- 发布：`examples/plugins/edgeever-publish/`（默认 notebook `03`，可在 `plugin-data/edgeever-publish/config.json` 修改）。

## 步骤（极简）

1. 新建 `incidents/2026-12-19-<事故>.md`，frontmatter：
   ```yaml
   ---
   kind: report
   status: draft
   date: 2026-12-19
   tags: [incident, review]
   evidence: []
   rollback: ""
   ---
   ```
2. AI 按提示词产出：现象 → 根因 → 修法 → 下次避坑；`证据` 小节标事故发生/恢复时间、涉及机器、日志出处。
3. 复核：无凭空捏造，每条结论都有证据出处。
4. 发布：先 `runenote publish edgeever-publish incidents/2026-12-19-<事故>.md --dry-run` 确认 `{"ok":true}`，再 `runenote publish edgeever-publish incidents/2026-12-19-<事故>.md`（默认 notebook `03`）。
5. 笔记顶部追加发布记录：`> 已发布到 EdgeEver 03-变更与事故，2026-12-19`。

## 验收

- [ ] `evidence` 包含事故/恢复时间与机器；
- [ ] 根因具体到可复现的命令或配置；
- [ ] `下次避坑` 至少一条可执行；
- [ ] dry-run 发布通过，真实发布返回 `{"ok":true,"skipped":false}` 或跳过已存在标题。
