# 多笔记 P1 实现记录（2026-12-21）

分支 `feat/multi-note-p1`（worktree `runenote-wt-multinote`，基线 `deaeb12`）。在 P0（只读「查笔记」）之上补齐四项：

## 1. 自定义提问自动附相关笔记

- `send_ai` 在发出普通提问前，用提问文本做 query 走同一套本地检索（`related_notes_for`）。
- `ai_search.auto_attach` 默认 `true`，Settings → AI 可关；关掉后只有「查笔记」按钮会检索。
- 零命中或没有 vault 时不构造 `RelatedNotes`，请求与原行为完全一致（不阻塞、不弹错）。
- 当前笔记的「附加当前笔记」开关独立保留，不因自动附带而改变。
- 来源列表显示本次附上的笔记；日志只记元数据：
  `自动附相关笔记: query=… scope=… hits=… notes=… rels=[…] snippet_chars=… truncated=… search_ms=…`（无正文、无 key）。

## 2. 当前文件夹范围

- `ai_search.scope` = `vault`（默认）或 `current_folder`，在 AI 面板与 Settings → AI 都可切换，持久化到 `config.json`。
- 当前文件夹 = 当前笔记所在目录及子树；检索在 `search_bodies` 的 note 过滤阶段生效（不是命中后再筛，避免文件夹外命中占满上限）。
- 没有打开的笔记时回退全库，面板标签写明「回退全库」，日志也记一条说明。

## 3. 预算进 Settings

`config.json` → `ai_search`：

| 字段 | 默认 | 使用范围 |
|---|---|---|
| `top_k` | 6 | 1–20 |
| `snippet_chars` | 600 | 100–4000 |
| `total_chars` | 4000 | 200–20000 |

- 加载 `config.json` 时 `sanitized()` 统一 clamp；使用时 `effective_*()` 再 clamp 一次。
- 旧配置没有 `ai_search` 段 → serde 默认值，行为与 P0 相同。
- 检索 top-k、片段长度、总预算截断、system prompt 的截断提示、来源列表与日志都用新值（不再写死常量）。

## 4. 跨笔记改写 diff 确认

入口：来源列表每条笔记旁的「改写」。流程：

1. `stage_cross_note_rewrite(rel)` 读磁盘原文、算 sha256、把全文放进 prompt（不附当前笔记），走现有发送前确认（`PendingKind::CrossRewrite`）。
2. 发送后记住目标 rel、base sha 与回答所在消息下标；回答气泡出现「预览改写」。
3. `preview_cross_note_rewrite(i)` 解析候选（优先第一个 ``` 代码块，否则整段），重读磁盘并校验 sha；生成
   `ApplyPreview`（整篇替换），卡片显示目标 rel、sha 前后、字符数、行级 diff 与 +/- 行数。
4. `confirm_cross_apply()` 再次校验：磁盘 sha 不一致 → 拒绝；目标在 tab 里且有未保存 draft / 内容与磁盘不一致 → 拒绝；
   通过后若 tab 打开则更新 draft/dirty 并走 `save_tab_if_dirty`，否则 `vault::write_note` 原子写。
5. 取消/冲突绝无写入；模型输出为空或代码块为空时给出可操作错误。

## 测试

- `state::multi_note_p1_tests`（7 条）：旧配置兼容与 roundtrip/clamp、自动附带开关与零命中、当前文件夹范围与回退、top-k/片段/总预算截断、跨笔记发送前确认与目标记录、预览/取消/外部改动冲突/未保存草稿冲突/打开 tab 写入、未打开 tab 磁盘写入与坏候选。
- `view::settings`：`ai_search_settings_roundtrip_clamp_and_reset`。
- `ai::tests`：跨笔记 prompt/解析、相关笔记预算与提示。
- 验收：`ai_search_notes_attaches_related_notes_and_sources_open_the_note` 增加范围开关与来源「改写」入口断言。
- 命令（独立 target，不碰主工作区）：
  `RUSTUP_TOOLCHAIN=1.99.1 CARGO_TARGET_DIR=<worktree>/target cargo check --bin runenote --tests`（0 warnings）
  `… cargo test --bin runenote` → **1005 passed / 8 ignored**。

## 遗留 / 未决设计点

- 候选改写目前是「整篇替换」；若要逐段/选区级跨笔记改写，需要在 `ApplyKind` 上加更细的范围。
- 打开目标笔记会切到该笔记自己的 AI 对话，跨笔记上下文随 `clear_sources` 清空（与现有 per-note 对话一致）；预览需在发起改写的笔记对话里做。
- 自动附带每次提问都会触发一次本地扫描/缓存校验（P0 实测 8k 篇约 0.5 s），尚未做节流。
- 检索仍是关键词 AND，不是向量检索。
