# startup-io：把启动剩余同步 I/O 移出 UI 线程（v0.6.1 iter2）

基线：main `6d0b73c`（含 search-smooth / startup-smooth）。分支 `feat/v062-startup-io`，
worktree `runenote-wt-v062-startup`。契约见 `docs/PLAN-2026-12-22-smoothness-iter2.md` Lane 2。

## 目标

首帧前 / 安装时最后三处同步 SMB/写盘移到后台，UI 线程只 poll 安装：

1. `load_ai_chats_with_legacy_migration`（`setup_inner` 中首帧前读 vault
   `.runenote/ai-chats.json` + 旧 app_dir 迁移）。
2. `load_views_for_vault`（vault 安装时读 `.runenote/views.json`）。
3. 冷扫完成后的 `store_vault_cache(snapshot)`（UI 线程 encode 8k 笔记 JSON）。

## 行为

### AI 对话

- GUI shell 路径（`setup_shell` / `defer_vault = true`）：`start_ai_chats_load` 起 worker，
  `poll_ai_chats_load` 在 `poll_startup_work` 中安装。`ai_chats_epoch` 每次启动读取或
  adopt/切换 vault 时自增；epoch 或 `ai_chats_root` 不匹配的结果直接丢弃（`startup: ai
  chats load ... (discarded)`）。
- 合并规则（防竞态）：磁盘读回的对话只补内存里没有的 key；同 key 时磁盘历史拼在内存新消息
  前面。读盘期间 `flush_ai_chat` 只更新内存、不写盘（避免把不完整的 map 覆盖到 vault）；
  若读盘期间已有内存改动，安装后把合并结果整体写回。
- 安装后仅在「没有进行中的请求、没有流式回复、当前对话为空」时重新绑定当前笔记的对话，
  不会覆盖用户新产生的会话。
- headless / 同步 `AppState::setup`：保持原来的同步读取 + `sync_ai_chat_to_active`。

### 保存视图

- `load_views_for_vault` 在 GUI shell 路径改为 `start_views_load` + `poll_views_load`：
  vault generation 或 root 不匹配则丢弃；文件缺失/损坏与原来一样回退空视图
  （`ViewsStore::new`），失败写 `views load failed` 日志。
- headless / 同步 setup 仍同步读。

### 快照写盘

- `step_vault_scan` 收尾由 `store_vault_cache(snapshot)` 改为 `queue_vault_cache_save`
  （与 warm 路径同一个串行后台写者，`vault_cache_save` / `vault_cache_save_next`）；
  不再在 UI 线程序列化大 vault 的 JSON。

### 日志

`startup:` 时间线新增：`ai chats load N ms (I installed, M merged)` / `(discarded)`、
`views load N ms (C views)` / `(discarded)`、`snapshot store queued (... ms to build,
cold scan)`，后台写完成仍是 `snapshot store N ms (X notes, background)`。

## 文件所有权

- `src/state.rs`：`AiChatsLoadTask` / `ViewsLoadTask`、字段、setup、poll、views 加载、切换丢弃、
  合并写回、冷扫写盘 + 测试。
- `src/app.rs`：未改动（`poll_startup_work` 已由现有启动 poll 驱动）。
- `src/views.rs` / `src/ai.rs` / `src/main.rs`：未改动（无需异步 helper）。
- `docs/PLAN-v062-startup-io.md`、`CHANGELOG.md` 一行。

## 测试

- `deferred_setup_loads_chats_from_the_pending_vault`（更新）：shell 路径延迟读、poll 安装、
  `startup: ai chats load` 日志。
- `ai_chats_load_merges_under_a_conversation_created_meanwhile`：读盘期间新会话不被覆盖、
  期间不写盘、合并后落盘。
- `vault_switch_discards_the_old_vaults_ai_chats_load`：切换后旧读取被丢弃。
- `deferred_shell_loads_views_off_thread_then_installs`：views 延迟读 + poll 安装；
  同步 setup 仍内联。
- `cold_scan_queues_the_snapshot_write`：冷扫后写盘进后台队列并最终落盘。

## 验收

- `cargo check --bin runenote --tests` 0 warnings。
- 全量 `cargo test` 通过（见交接报告）。
- vault 仍是唯一真源：后台只写 `app_dir` 派生缓存与 vault 自己的对话/视图文件。
- 不 commit、不推远端。
