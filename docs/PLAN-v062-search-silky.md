# v0.6.2 · search-silky · 搜索最后一公里

基线：main `88f70cb`（v0.6.1 已发布），worktree `runenote-wt-v062-search-silky`，
分支 `feat/v062-search-silky`。

## 现象

wow 真机（v0.6.1）：正文搜索输入前 1–3 个字仍有非常轻微的顿挫，3 字之后基本没有。
后台 worker / 150ms 防抖 / LRU / 30 条分页 / 每帧 poll 已经在 v0.6.1 落地，所以剩下的
不是查询本身，而是 UI 线程每帧的重复工作。

## 根因审计

用 8000 篇合成库 + headless `Runtime` 量 `frame_damage().rebuilt` 与每帧耗时
（`bench_search_typing_frames`）：

- 每次按键后的防抖/在途帧里，view 都会重跑；rune 的保留式运行时只在有
  `memo`/`region`/virtual-list 缓存时整体复用子树，普通元素即使 key 不变也会重建。
- 于是每帧重建 **321–322 个元素**，其中 **156–157 个在 `sidebar/sidebar-scroll`**：
  30 张结果卡（标题行、L 行号、snippet 文本、press/secondary handler）全部重造，
  尽管命中集一个字都没变。
- 「搜索中…」原来插在结果卡上方：出现/消失都会让 30 张卡整体下移/上移一次（重排）。
- 答案落地那一帧，`poll_search_results` 还会把整页命中 `clone()` 一份（最多
  `max_hits`=100 条 `SearchHit`，每条 3 个 `String`）进 `body_hits`，再 move 进 LRU。

结论：短词只是「命中多、在途时间长」，把上述每帧重建暴露得更明显；3 字后命中少，
卡片少，所以感觉不到。

## 改动

1. **结果页 memo 化**（`src/view/sidebar.rs`）：结果卡列表包进
   `rune::memo("body-result-cards", version, …)`，`version = (visible_limit, 总命中数,
   当前页命中的哈希)`（`result_page_version`）。只在页面真的会变时才重建：
   - 输入变化、查询在途、pending 状态切换 → 复用整棵卡片子树；
   - 新答案如果渲染出同一页（短行时 snippet 与查询词无关，常见）→ 也复用；
   - 哈希覆盖 rel/title/line/snippet 与顺序，页面不同一定重建。
   handler 只捕获 `rel`，而 `rel` 在哈希里，所以复用不会拿到旧笔记。
2. **pending 指示移到固定高度的区块标题**（`sidebar-body-head`）：有命中时
   「搜索中…」不再插进卡片列表，最多只让 22px 的标题行重排，卡片位置不动。
   列表为空时仍保留原来的占位。
3. **丢弃过期的在途答案**（`TextInput::on_change`）：文本一变就清 `pending_id`，
   旧查询的答案回来时由 `poll_search_results` 的 request-id 校验丢掉，避免快速输入时
   先闪一页旧结果、150ms 后再换一页。

没有改 worker、索引 SQL、同步 API 或查询语义；`state.rs` 未改。

## 基准（8000 篇合成库，release，本机 8 核）

`cargo test --release bench_search_typing_frames -- --ignored --nocapture`

改前（同一 bench，单次）：

| 查询 | peak 帧 | rebuilt peak |
| --- | --- | --- |
| 中 | 3.12ms | 321 |
| 中文 | 5.26ms | 322 |
| 中文测 | 5.28ms | 322 |
| 数 | 4.73ms | 322 |
| 数据 | 6.81ms | 322 |
| 数据库 | 6.03ms | 322 |

每帧明细：防抖/在途帧全部 `321–322 reb`，其中 `sidebar/sidebar-scroll` 156–157。

改后（最终版 memo，每查询 3 次中位数）：

| 查询 | peak 帧（median, min–max） | rebuilt median |
| --- | --- | --- |
| 中 | 4.87ms（4.42–5.25） | 170 |
| 中文 | 5.43ms（4.96–6.62） | 170 |
| 中文测 | 5.86ms（4.46–6.05） | 170 |
| 数 | 4.99ms（4.58–6.11） | 170 |
| 数据 / 数据库 | 单次：3.71 / 3.90ms | 170 |

（最后两条的中位数没跑完就按用户要求收尾了；单次值来自前一轮。）

- 峰值重建 **321–322 → 169–170**，且 `sidebar/sidebar-scroll` 从每个阶段的重建榜上
  消失；剩下的 169 个是右侧 AI 面板（约 60）、编辑器标题/模式切换、状态栏、标签栏，
  与搜索无关。
- 每键帧总耗时（基线 15.7–29.0ms → 改后 12.9–29.5ms）噪声大（共享机器），不作为
  结论；重建数量与「搜索子树在不在重建榜」是稳定指标。
- 空闲帧 1.57ms → 0.49ms。
- 查询本身仍在 worker 线程，未改；短词 SQL 的提前退出沿用 v0.6.1。

bench 已改为每查询 3 次（每次清 LRU）、输出 peak/total/rebuilt 中位数，并同步量一次
`refresh_search`。注意后者走同步 API（`force_sync`，按设计每次全量校验索引），8000 篇
上是 4.4–6.2s，**不是**打字路径的查询耗时，只用来确认同步语义没变。打字路径的查询仍在
worker 线程，本 lane 未改。

## 测试

- `cargo check --release --bin runenote --tests`：0 warnings。
- 搜索相关 + 侧栏/视图：73 条搜索测试全过；侧栏 11 条全过（含新增
  `result_page_memo_key_tracks_only_what_the_page_renders`：同页 key 相等，snippet /
  分页大小 / 总命中数变化时 key 必变）。
- 全量：1130 passed / 2 failed / 12 ignored；两条失败都是既有 wall-clock 断言
  （`find_matches_one_megabyte_no_hit_is_fast`、`preview_key_hash_truncated_...`），
  并行满载时超阈值，单独重跑均通过，与本改动无关。

## 遗留 / 合并点

- 合并点：`src/view/sidebar.rs`（memo + pending 位置 + on_change）、
  `src/view/mod.rs`（只加 `#[ignore]` bench）、本文档、`CHANGELOG.md` 一行。
- 剩下的每键 169 个重建在搜索之外（AI 面板等），属于通用 memo 化，不属本 lane。
- 若真实 vault 里每次按键页面都不同，答案帧仍要重建 30 张卡；下一步可以用
  `GrowthSpec::virtual_rows` 只挂可见的几张（风险更高），或按 hit 身份逐卡 memo。
- `poll_search_results` 的双份 `SearchHit` 克隆（body_hits + LRU）尚未消除；
  要零拷贝需把两者改成 `Rc<Vec<SearchHit>>`，牵动较多测试，留作后续。
