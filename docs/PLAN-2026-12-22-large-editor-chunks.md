# 大笔记编辑器分块编辑（2026-12-22）

## 背景

- `455KB` 笔记进入编辑/切换时，Rune `TextArea` 对整个 `TextEdit` 做全量 shaping/layout，debug 探针约 65s，release 实测 0.8–3s 冻结。
- Rune `TextArea` 当前没有虚拟滚动/仅可视区 shaping 的应用层接口；先把大笔记切成约 8KB 小块，每次只把一块交给 `TextArea`，保存仍写整篇 Markdown。

## 方案

- 阈值：草稿 ≥ `128KB` 自动分块；块目标 `8KB`。
- 切分：优先在换行后切，尊重 UTF-8 字符边界；超长单行在字符边界切。
- 状态：`AppState.editor_chunk: Option<EditorChunk>` + 每 tab 锚点 `editor_chunk_anchors`（切换预览/编辑保留当前块）。
- 写回：`flush_editor_to_tab` 把当前块替换回 `tab.draft` 的 `[start..end]`；保存/切换 tab/切模式/切块前统一 flush，保存写整篇，不改文件格式。
- 导航：编辑区顶部显示「大笔记分块编辑 · 第 X/Y 块 · 行 A–B / 共 N 行 · 约 K KB」+ 上一块/下一块；块内查找替换只作用于当前块（状态栏语义保持）。
- 兼容：<128KB 笔记完全走旧路径；预览大笔记骨架逻辑保持；大笔记预览模式不构造整篇 TextEdit。

## 测试与验收

- 单测：切分覆盖完整文本/UTF-8/超长单行；分块打开只加载当前块；编辑后 flush 正确更新整篇且不丢前后文；上一块/下一块边界；保存写回整篇；切预览再回编辑保留块；小笔记不分块；chunk 模式 find 只在当前块。
- UI 测试：大笔记编辑 renders 分块条与上一块/下一块；小笔记不出现。
- 性能探针：455KB preview→edit 首帧显著下降（目标 debug <5s，release <150ms）；记录数字。
- 验收：`cargo check --bin runenote --tests` 0 warnings；全量测试；`scripts/run-acceptance.sh` 全绿；guardrails OK。
- 回滚：本改动只在 `src/state.rs`、`src/view/editor.rs` 和测试相关；不涉及磁盘数据迁移。

## 结果（2026-12-22，最终 3KB 块）

- 第二轮压测：块目标 8KB → 3KB（156 块，455KB），并新增跳块输入（默认折叠成「跳块」按钮，避免 TextInput 首帧开销）。
- 探针（455KB，465,942 bytes）：debug first edit frame **64.67s → 543.5ms（~119×）**；release **34.19ms**（目标 20–40ms；preview first frame 3.42ms、next frame 2.50ms、TextEdit::new full 0.36ms）。
- 测试：新增/更新 3 条状态测试 + 1 条 UI 测试（含跳块展开/折叠断言）；全量 **1105 passed / 10 ignored**；`cargo check --bin runenote --tests` 0 warnings。

## 第一轮结果（8KB 块，已被 3KB 取代）



- 实现：`src/state.rs` 新增 `LARGE_EDITOR_MIN_BYTES=128KB` / `EDITOR_CHUNK_TARGET_BYTES=8KB`、`EditorChunk`、`split_editor_chunks` / `editor_chunk_backward`、分块加载/写回/上下块/锚点；`flush_editor_to_tab` 按块替换回整篇；AI `apply_target`/确认应用/跨笔记应用与粘贴图片均适配分块；`find_poll` 在分块模式下只搜当前块；`src/view/editor.rs` 增加 chunk bar（上一块/下一块 + 块/行/大小信息）。
- 探针（455KB，465,942 bytes）：debug first edit frame **64.67s → 1.56s（~41×）**；release **83.16ms**（preview first frame 3.28ms、next frame 4.02ms、TextEdit::new full 0.36ms）。
- 测试：新增 3 条状态测试（切分覆盖/UTF-8/超长行、分块编辑写回与保存、小笔记与预览往返保块）+ 1 条 UI 测试（chunk bar 渲染/小笔记不出现）；全量 **1105 passed / 10 ignored**；`cargo check --bin runenote --tests` 0 warnings。
- 限制：分块模式下 undo 历史按块重置；查找/替换只作用于当前块（不会跨块匹配）；455KB 单块编辑 release 83ms（未到 100×，但已从 0.8–3s 冻结降到 <100ms）。后续若要进一步降到 ~20ms 可把 chunk 目标降到 2–4KB 或做 Rune TextArea 虚拟化。

- 最终验收（2026-12-22 14:27）：`cargo check --bin runenote --tests` 0 warnings；全量 1105 passed / 10 ignored；`scripts/run-acceptance.sh` 全绿（454 秒）；`scripts/guardrails.sh` OK。

- 3KB 最终验收（2026-12-22 16:03）：`cargo check --bin runenote --tests` 0 warnings；全量 1105 passed / 10 ignored；`scripts/run-acceptance.sh` 全绿（468 秒）；`scripts/guardrails.sh` OK。
