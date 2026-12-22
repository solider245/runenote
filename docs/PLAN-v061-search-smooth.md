# v0.6.1 · Lane 1 `search-smooth`（搜索丝滑）

基线：main `29325e4`（v0.6.0）。契约见 `docs/PLAN-2026-12-22-startup-search-smoothness.md` 的 Lane 1。

## 问题

wow 实测：正文搜索输入前 1–2 个汉字明显卡顿（<3 字走 `instr` 全表扫，3 字起才走 FTS trigram），
而且每敲一个字都在 UI 线程同步跑 `ensure_search_index` → `sync_or_rebuild` + 查询 + 全量结果渲染。
所以卡的是「每键一次同步索引 + 一次全库扫描 + 100 张卡片」，不只是查询本身。

## 设计

- **`src/search_worker.rs`（新）**：一个后台线程独占 SQLite 搜索索引（`SearchIndex`），
  负责「打开 / 同步索引 + 查询 + 保存视图候选」。
  - `SearchEngine`：索引 + 已同步的 vault generation。`ensure_synced` 在同一 generation 内
    只跑一次 `sync_or_rebuild`；换 vault 重开库；索引损坏仍由 `sync_or_rebuild` 自动重建。
  - UI 线程只 `submit()`（发请求）和 `try_recv()`（poll 结果）。
  - 队列里**未开始的异步查询会被新查询覆盖**（合并/取消）；已开始的查询无法打断，
    但结果带 request id，UI 只接受最新 id 的答案，旧答案丢弃。
  - 同步 API（Enter / 测试 / AI 检索 / 保存视图）走 `search_blocking` / `notes_matching_blocking`，
    语义与原来完全一致，只是答案由 worker 线程算。
- **索引同步从查询里拿掉**：每 vault generation 在后台同步一次（首次搜索请求触发，之后查询复用），
  保存/重命名等 vault 内容变化会让 generation 失效并在下一次查询重同步；缓存查询结果同步清空。
- **输入防抖后走异步**：`on_change` → 150ms 防抖 → `submit_search_query()`；UI 每帧
  `poll_search_results()`，结果回来前保留上一批命中并显示「搜索中…」。
- **LRU 缓存**：`(query, max_hits)` → 命中，最多 8 条，重复查询立即返回。
- **短词（1–2 字）**：语义不变（仍是 `instr` 精确子串，和线性扫描逐条一致）。
  查询 SQL 改为从 `notes`（按 rel 唯一索引有序）驱动 `CROSS JOIN lines`，并给
  `lines(note_id, line_no)` 建索引：输出天然按 `(rel, line)` 有序，带 `LIMIT` 时命中够数就提前退出，
  不再把全部匹配行materialize 再排序。3+ 字仍走 FTS trigram。
- **渲染上限**：侧栏默认只渲染前 30 条，`显示更多` 每次加 30 条（上限仍是 `search.max_hits`）。
- **时间线日志**：`search: sync …` / `search: query …` / `search: render …` / `search: drop stale …`
  记录 ms 与命中数，写进 `runenote.log`。

## 短词基准（`bench_short_query_latency`，8000 篇合成库）

本机跑的是 **debug** 构建（同一进程里对比索引查询和内存里的线性扫描，比值有意义，绝对值偏慢）：

```
sync 8000 notes in 8.5s
query "中"   (1 chars): 21.9ms/query  vs linear 9.5ms  -> 0.4x
query "中文" (2 chars): 19.7ms/query  vs linear 10.5ms -> 0.5x
query "中文测"(3 chars): 28.7ms/query vs linear 13.0ms -> 0.5x
query "数"   (1 chars): 16.3ms/query  vs linear 7.7ms  -> 0.5x
query "数据" (2 chars): 15.3ms/query  vs linear 9.4ms  -> 0.6x
query "数据库"(3 chars): 27.5ms/query vs linear 7.3ms  -> 0.3x
```

读法：
- 线性扫描是「全部正文已经在内存里」的理想对照，索引还要逐行从 SQLite 取；debug 下比值不到 1 不奇怪，
  release 下差距会小很多（另见 `bench_index_vs_linear`）。
- 改 notes 驱动 + `lines(note_id, line_no)` 索引后，常见 3 字词从 52/61ms 降到 28/27ms（提前退出生效）。
- 用户感知的关键不是这几毫秒，而是**全部发生在后台线程**：输入不再冻结 UI，同步索引每代只做一次。

## 测试

- worker：后台查询、同 generation 只同步一次、阻塞 API 语义、队列合并、索引损坏重建、
  1/2/3 字查询与线性扫描逐条一致。
- state：旧结果按 request id 丢弃、LRU 有界、渲染分页、异步查询不阻塞提交并最终落屏。
- `cargo check --bin runenote --tests` 0 warnings；全量测试。
