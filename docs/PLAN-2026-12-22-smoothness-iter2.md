# 启动与搜索丝滑度 · 迭代 2（2026-12-22，仍属 v0.6.1 未发布）

基线：main `6d0b73c`（v0.6.1 候选，已含 search-smooth / startup-smooth）。
现场补充：wow 0.6.0 日志显示首次 0.6.0 启动冷扫 3.0s（无 warm cache），且搜索索引在首次查询时才建；v0.6.1 已把索引同步/查询放到后台，但仍有可继续压的空间。

## Lane 1 `search-warm`（branch `feat/v062-search-warm`）

目标：搜索索引在用户打字前就准备好；首次查询不等同步/重建；保存后自动增量回温。

- `search_worker` 新增后台预热请求：vault 安装/重扫后（等启动任务基本落定、先在后台窗口排队）对当前 generation 预同步索引；首次 v0.6.1 启动时 schema v2 重建也在后台完成，不等第一次输入。
- 保存/重命名/重扫/内容变化（`invalidate_search_sync`）后按防抖调度后台增量同步，保持索引热；不阻塞输入与保存。
- 预热与查询请求在 worker 内串行/合并：同一 generation 仍只同步一次；查询先到则等正在进行的预热完成；vault 切换/generation 变化丢弃旧预热结果。
- 加 `search: warm ...` 日志（generation、notes、ms、ok）与测试：安装/重扫后触发、查询不再重复 sync、保存后回温、切换 vault 丢弃、不阻塞 UI。
- 文件所有权：`src/search_worker.rs`、`src/state.rs`（仅 search 区域 + install/rescan/save 的 warm 钩子调用 + 测试）、`src/app.rs`（仅 search poll 区）、`docs/PLAN-v062-search-warm.md`、`CHANGELOG.md` 一行。
- 验收：`cargo check --bin runenote --tests` 0 warnings；新增测试；全量测试；不改 vault 数据。

## Lane 2 `startup-io`（branch `feat/v062-startup-io`）

目标：把首帧前/安装时最后几处同步 SMB/写盘移出 UI 线程。

- `load_ai_chats_with_legacy_migration`（`setup_inner` 首帧前读 vault `.runenote/ai-chats.json`）在 GUI shell 路径后台加载 + poll 安装；headless/同步 `AppState::setup` 保持同步兼容；vault 切换/过期任务丢弃；加载完成后绑定当前对话，不覆盖用户新产生的会话（防竞态）。
- `load_views_for_vault`（安装时读 vault `.runenote/views.json`）后台加载 + poll 安装（空/失败回退空视图）；同样处理切换/过期。
- 冷启动扫描完成后的 `store_vault_cache(snapshot)` 改走 `queue_vault_cache_save` 后台写（与 warm 路径一致）；不再在 UI 线程 encode 8k JSON。
- 加 `startup:` 日志（chats/views/snapshot store 后台完成耗时）；测试：延迟加载安装、headless 同步行为不变、切换丢弃、后台写盘、并发修改保护。
- 文件所有权：`src/state.rs`（setup/ai_chats/views/install/scan 区域 + 测试）、`src/app.rs`（仅 startup poll 区）、`src/views.rs`/`src/ai.rs`（仅在需要异步 helper 时，最小改动）、`src/main.rs`（仅模块注册）、`docs/PLAN-v062-startup-io.md`、`CHANGELOG.md` 一行。
- 验收：`cargo check --bin runenote --tests` 0 warnings；新增测试；全量测试；vault 仍是唯一真源。

## 主线

合并 → 解决 `state.rs`/`app.rs`/`CHANGELOG.md` 冲突 → main 全量测试 + acceptance + guardrails → 更新文档；不自动发版（v0.6.1 仍待用户真机验证）。


## 执行结果（2026-12-22 19:18）

- 两条 lane 已合入 main（search `6dd0af7` / startup `613e023` / 测试竞态修复后续 commit）：
  - **search-warm**：`Job::Warm` + `SearchWorker::warm()`；vault install/rescan 后等启动任务落定再防抖预热；保存/重命名/重扫 `invalidate_search_sync` 后回温；worker 内同 generation 只同步一次、查询复用进行中的预热、切换 vault 丢弃旧 warm；`search: warm` 日志；lane 新增 4 条测试。
  - **startup-io**：GUI shell 下 AI 对话（`.runenote/ai-chats.json`）与 views（`.runenote/views.json`）后台读+poll 安装（headless/同步 setup 保持不变；切换 vault 丢弃；读盘期间新会话合并保护）；冷扫快照走 `queue_vault_cache_save` 后台串行写；`startup:` 日志补 ai chats/views/snapshot 行；lane 新增 4 条测试。
- 修复：`deferred_vault_load_reads_the_cache_off_thread_then_installs` 在 acceptance 中因后台 rescan 太快在同一次 poll 被消费而偶发失败；测试改为只 poll cache-load 任务再断言 rescan 已启动（产品行为不变）。
- 验收：`cargo check --bin runenote --tests` 0 warnings；全量 **1131 passed / 11 ignored**；`scripts/run-acceptance.sh` 全绿（662 秒）；`scripts/guardrails.sh` OK。
- 未做：版本 bump / tag / Release / Hub 与三端落机未做（v0.6.1 仍待 wow 真机验证）。
