# search-warm · 搜索索引后台预热（v0.6.1 iter2，Lane 1）

目标：用户打字之前索引就已同步好；首次查询不再等同步/重建；保存后自动增量回温。

## 行为

- **安装 / 重扫后预热**：`install_scanned_vault`（冷扫、warm cache 安装）、`poll_vault_rescan` 合并、`refresh_vault` 都会 `schedule_search_warm()`。
- **启动窗口排队**：`poll_search_warm` 先等 `startup_work_pending()` 落定（不与启动扫描/重扫/缓存写抢 I/O），再经过 `SEARCH_WARM_DEBOUNCE_SECS`（0.3s）防抖后把 `Job::Warm` 推给 worker。
- **保存后回温**：`invalidate_search_sync`（保存 / 重命名 / 重扫 / AI 改稿）也会重新计时；一串保存只回温一次。
- **worker 内串行/合并**：单线程 worker 天然串行；`Queue::push_warm` 只保留最新一条 warm（同 generation 的新 notes 覆盖旧的），查询排在 warm 后面时直接复用它的同步结果；同一 generation 只 `sync_or_rebuild` 一次。
- **切换 vault 丢弃**：`Queue` 记录最新 generation；旧 generation 的排队 warm 在入队时被清掉，已在执行的 warm 在开始时再校验一次并记为 discarded。旧结果最多是旧 vault 索引的一次同步，新查询会因 vault key/generation 不同重新打开。
- **日志**：`search: warm gen=<g> notes=<n> ms=<ms> ok=<bool>`（丢弃时 `search: warm gen=… discarded (vault moved to gen …)`）。
- **不阻塞 UI**：`warm` 只做一次 channel push；索引同步全在 worker 线程。

## 文件

- `src/search_worker.rs`：`Job::Warm`、`Queue::push_warm` / `note_generation`、`SearchWorker::warm`、run 循环、测试。
- `src/state.rs`：`SearchState.warm_at`、`schedule_search_warm` / `poll_search_warm` / `submit_search_warm`、install/rescan/save 钩子、测试。
- `src/app.rs`：搜索 poll 区的防抖轮询与唤醒。

## 验收

- `cargo check --bin runenote --tests` 0 warnings。
- 新测试：warm 先于首次查询且查询不重复 sync；invalidate 后回温；warm 合并/旧 generation 丢弃；状态层安装触发 + 保存回温。
- 全量测试；不改 vault 数据（索引仍只写 `app_dir/search-index/`）。
