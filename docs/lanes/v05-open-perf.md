# Lane D · v05-open-perf（打开新笔记首帧性能 + 测量）

目标：解决 #2 在 wow 点开新文件首帧卡顿（库为 SMB 映射的 8126 篇 `N:\Obsidian`）。

## 已有调查（2026-12-21）
- wow `runenote.log`：切库扫描 8126 篇 4595ms；链接图后台构建 46394ms（19:57:31–19:58:18）。
- wow 交互会话实测 SMB 单篇 `.md` 读取 2–12ms（3–22KB），根目录列表 10.5ms → 单次读文件不是瓶颈。
- 代码里 `open_note`/`switch_tab` UI 线程同步：读文件、frontmatter、`Tab::new` 字数统计、`load_editor_for_active`、`remember_last_note`（**每次打开都写 `config.json`**）；预览首帧在 UI 线程做 `preview_key`（`note_mtime` 线性扫 8126 条）+ `wikilinks_to_markdown` + `Markdown::build`；链接图后台线程全速读 8126 篇 SMB 文件可能放大首帧卡顿。

## 允许修改的文件（仅限你的独立 worktree）
- `src/state.rs`（open_note/switch_tab/remember_last_note/note_mtime/request_links_build/poll 延迟配置落盘等；不要改 onboarding 新字段/设置搜索/SettingsSection）
- `src/app.rs`（poll 中延迟落盘 config；不改既有 autosave/sync 语义）
- `src/view/editor.rs`（仅 preview key/timing 相关；不要改 editor-header 布局，那是 Lane A）
- tests 放 `src/state.rs` / `src/app.rs` / `src/view/editor.rs` 已有 tests 模块；不要动 `src/acceptance_tests.rs`。

## 必须实现
1. **测量**：`open_note` / `switch_tab` 增加阶段计时（`Instant`）：read / split+tab / editor / config / total；仅当总耗时超过阈值（如 `> 16ms`）写 `runenote.log`（一行结构化 `open_note: rel_len=... read_ms=... tab_ms=... editor_ms=... config_ms=... total_ms=...`，不写笔记正文/key）。`switch_tab` 同样记录（可共用 helper）。
2. **去掉打开时的同步配置写入**：`remember_last_note` 只更新内存 `self.config.last_note` 并标记 `last_note_dirty = true`（或等价 pending 时间），不在每次 open/switch 里 `persist_config()`。在 `app::poll` 中做 ~1s 防抖落盘（`wake_after`），窗口 close/on_close 已有 `persist_config()` 兜底；`switch_vault`/需要立即保存的路径保持正确。测试：连续打开 5 篇笔记后 config.json 不立即被重写，flush 后只落盘一次且 last_note 正确；旧 `last_note` 恢复测试更新为 flush 后断言。
3. **`note_mtime` 去线性扫描**：使用 `vault.notes` 按 `rel` 排序做 binary_search（确认 `vault.notes` 始终按 rel 排序；测试注释已有此假设；若不确定提供缓存/测试）。新增测试证明 8126 条仍能快速取到。
4. **链接图后台构建 I/O 让出**：`request_links_build` 的读者线程每读取 128 篇 `std::thread::sleep(Duration::from_millis(2))`（总计 ~130ms 额外耗时，远小于 46s；减少 SMB/CPU 突发，不改协议/结果）。不影响小库同步路径与现有测试。
5. **打开路径基准测试**：新增测试（可用 `#[cfg(test)]` 内构造 ~2000–8000 个临时小笔记或复用 fixture；不碰真实库）测量 `open_note` 连续打开 20 篇的 state 级耗时，断言中位数/总耗时在合理阈值（debug 环境放宽，例如 20 篇 < 1s；记录实际数字到输出/回复），并验证连续打开期间不触发多次 config 写入；若测试太慢用较小 fixture 但保留逻辑断言。另可加一个 `preview_key` 对 8k notes 的 `note_mtime` 测试。
6. 如发现 `open_note`/`load_editor_for_active` 还有明显同步阻塞（如 `sync_ai_chat_to_active` 每次写 ai-chats），做安全优化并测；不要动 AI 对话语义。

## 红线
- 不新增依赖、不用 unsafe、不改 vault 格式、不改变 `open_existing_in_preview` 默认行为、不改写回确认、不碰真实 vault/配置。
- 不 commit/push；完成后回传：改了哪些函数、基准数字（打开 20 篇 p50/total、config 写入次数、note_mtime 旧/新复杂度）、全量测试结果、遗留。
