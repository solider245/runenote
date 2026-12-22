# RuneNote 启动与搜索丝滑度（2026-12-22，v0.6.1 候选）

基线：main `29325e4`（v0.6.0，wow 实测版本）。
现场：启动有迟滞感；正文搜索输入前 1–2 个汉字（第 3 个字起才走 FTS trigram）有明显卡顿，后面的字不卡。
结论：不是没上 SQLite——v0.6.0 已将 SQLite FTS5 直接集成到 core（`app_dir/search-index/<vault-key>/index.sqlite`）；问题是热路径仍在 UI 线程同步做索引同步/查询/大列表渲染，以及启动缓存安装/预载/写回仍在 UI 线程。**继续直接集成 SQLite（派生索引，不进 vault、不参与同步、可重建），不做插件。**

## 两条并行 lane（独立 worktree；不 commit、不推远端；共用 `CARGO_TARGET_DIR=/home/solider245/AlmaProjects/runenote/target`）

### Lane 1 `search-smooth`（branch `feat/v061-search-smooth`）

目标：输入不卡；短词不再让 UI 冻结；结果出现快且可取消。

- 新 `src/search_worker.rs`：后台搜索 worker（独立线程 + SQLite 连接），负责「打开/同步索引 + 查询」；UI 线程只发请求和 poll 结果。
- 索引同步从每次查询里拿掉：每个 vault/generation 在后台同步一次（启动后/搜索首次请求时触发），查询不重复 `sync_or_rebuild`；索引损坏仍自动重建。
- 输入防抖后走后台请求：请求可合并/取消，旧结果按 query/request id 丢弃；结果回来前保留上次结果/显示搜索中状态；重复查询走小 LRU 缓存。
- 短词（1–2 汉字）专项：先量基线；保持语义不变的前提下优化，至少确保在后台执行不阻塞 UI；若可行加字符/二元组预过滤或分段提前退出，给出 1/2/3 字查询延迟对比（8k 合成库或等价 fixture）。3+ 字仍走 FTS。
- 搜索输出：侧栏默认只渲染前 30 条（可「显示更多」/上限配置），避免每帧铺 100 张卡片；保持 `max_hits` 语义与现有同步 API（Enter/测试/AI 检索）兼容。
- 时间线日志：`search:` 记录 sync/query/render ms 与命中数。
- 文件所有权：`src/search_worker.rs`（新）、`src/search_index.rs`、`src/search.rs`（必要时）、`src/state.rs`（仅 search 字段/`refresh_search`/`schedule_refresh_search`/异步 apply/poll 区域 + 测试）、`src/view/sidebar.rs`、`src/app.rs`（仅 search poll 区域）、`src/main.rs`（仅模块注册）、`docs/PLAN-v061-search-smooth.md`、`CHANGELOG.md` 一行。
- 验收：新增测试覆盖背景查询、旧结果丢弃、索引只同步一次/不阻塞 UI、短词等价性、渲染上限；基准数字；`cargo check --bin runenote --tests` 0 warnings；全量测试；不改变 vault 文件。

### Lane 2 `startup-smooth`（branch `feat/v061-startup-smooth`）

目标：第一帧壳之后尽快可交互；UI 线程不再做缓存解析/链接预载/快照写盘/git 刷新。

- 启动时间线日志：`startup:` 记录首帧、cache load、install、link preload、last-note open、rescan merge、snapshot store 的 ms。
- 把 UI 线程的重活移走/延后：
  - 启动缓存读取/解析尽量后台化（或至少只保留安装所需最小步骤）；
  - `install_scanned_vault` 里 `preload_links_cache` 改后台/延迟（首帧后可交互再预热），`persist_config` 走延迟写入，`refresh_git_state` 不阻塞安装；
  - `poll_vault_rescan` 合并后 `store_vault_cache` 的 8k 快照序列化/写盘改后台线程；diff 为空时也不要 UI 线程重序列化大 JSON；
  - 保证 vault 是唯一真源、缓存损坏/旧版本回退、vault 切换丢弃过期任务。
- 文件所有权：`src/vault_cache.rs`、`src/links_cache.rs`（必要时）、`src/state.rs`（仅启动/vault install/rescan/link preload/git/config 延迟区域 + 测试）、`src/app.rs`（仅 startup poll 区域）、`src/main.rs`（仅模块注册）、`docs/PLAN-v061-startup-smooth.md`、`CHANGELOG.md` 一行。
- 验收：新增/保持测试：后台 snapshot 写不阻塞、link preload 延迟但结果可用、vault 切换不串库、缓存损坏回退、warm install 工作量下降；基准/日志对比（2k/8k fixture）；check 0 warnings；全量测试。

## 主线

1. 两条 lane 同时起；完成后主线复核并合并（`state.rs`/`app.rs`/`main.rs`/`CHANGELOG.md` 冲突由主线解决）。
2. 合并后 main 跑全量测试 + `scripts/run-acceptance.sh` + guardrails；更新 ROADMAP/CHANGELOG 与实测数字。
3. 不自动发版；验收后报告并决定是否打 v0.6.1。

## 暂不做（本轮之后）

- 把 link-cache / vault-cache JSON 统一迁进 SQLite（先解决 UI 线程阻塞；SQLite 已直接集成在 core 搜索）。
- 插件化数据库/索引（明确否决：核心热路径不做插件）。
- AI 流式增量渲染、Vault 切换异步化、SMB 本地镜像。


## 执行结果（2026-12-22 18:12）

- 两条 lane 已合入 main（`cf8fd5f` / `c436613` / 合并 `d9e128e`）：
  - **search-smooth**：后台 `search_worker` 独占 SQLite 连接；每 vault generation 只同步一次索引，打字防抖后异步查询/旧结果按 request id 丢弃/LRU 缓存；查询 SQL 改 notes 驱动 + `lines(note_id,line_no)` 索引，schema v2 自动重建；侧栏默认渲染 30 条 + 「显示更多」；8000 篇合成库 debug 基准 1/2/3 字查询 21.9/19.7/28.7ms（全在后台，UI 不等）；`search:` 时间线日志。
  - **startup-smooth**：`startup:` 时间线日志；缓存读取解析、link preload、git 探测、延迟 config 写入、rescan 后 snapshot 序列化全部移出 UI 线程（8k 快照 encode 75.5ms / decode 36.3ms 不再压启动路径；spawn_save 174µs 返回）；warm load 18.4ms。
- 验收：`cargo check --bin runenote --tests` 0 warnings；全量 **1123 passed / 11 ignored**；`scripts/run-acceptance.sh` 全绿（654 秒）；`scripts/guardrails.sh` OK。
- 未做：v0.6.1 版本 bump/tag/发布/Hub 与三端落机未做；SQLite 统一缓存与插件化仍按计划暂缓。
