# RuneNote 性能体检汇总（Phase 1，2026-12-21）

> 基线 v0.4.2（代码 `38fec09`；`79e9230` 仅 plan 文档）。全部 lane 只用免费模型；真实库只读，写入 bench 用 `/tmp` 副本；未改 `src/`。各 lane 原始数据/脚本见 `docs/perf/B1..B8-*.md` 与 `scripts/perf/`。
> **先说明**：B3 初版与 B5 初版是 Gemini 免费档写的模拟/无效表格，已用 SubQ 重测覆盖；以下只引用 B1/B2/B3(重测)/B4/B5(重测)/B6/B7/B8 中可复现的真实数据。

## 0. 环境与可信数据
- omarchy：Xeon E5-2698B v3 8 核 / 11 GiB，无 GPU（headless 软件渲染）；真实库 8,126 篇 / 90.3 MB 正文；release 0.4.2。
- 跨机 `check-note --all`（热）：omarchy P50 **0.369s** / macmini **0.33s** / P16 **1.743s**；RSS ~12–14 MB。三机 GUI scene 在无显示/无 GPU 远程会话均超时，scene 时间不可作为运行时性能依据。
- 启动/扫描（B1）：`check-note --all` 冷读 4.1–4.3s vs 热 0.34–0.36s（I/O 主导，CPU ~1.2s）；GUI 启动到扫描完成 0.87–2.86s；CLI 地板 ~20.8ms / 17.5MB RSS。

## 1. 已修/已验证正常
- v0.4.2 链接图后台化有效：8,126 篇/90.3MB，release `LinkGraph::build` **4.04s**（P50），读盘暖 0.31s / 冷首读 4.4s；`request_links_build` UI 线程 **2.5ms**；链接面板每帧约 11–12ms（AI/大纲 1/1.4ms）。小库 ≤64 篇同步 0.43–1.6ms。
- 快照/暂存/取消：1 MiB 暂存 0.56ms、取消 0ms、确认前 0 网络；apply diff LCS 临界 990×990 约 11.8ms、超限退化 3ms，均可接受。
- 布局 CLI 4.5–5.3ms，`set_layout` 0.30ms（未触发全量扫描/链接重建）；设置保存 0.2–0.25ms；100 标签切换 1.45ms/次；1 MB 编辑插入 0.135ms、保存 4.3ms；粘贴图片 8.9ms（1MB）/33ms（5MB）。

## 2. 问题清单（按优先级 / 并行归属）

### P1（可感知卡顿或全库重复工作；全部免费模型修复）
1. **正文搜索 / body cache 重复全库 stat（B3 + B7 P1-1）**：稀有词/无命中必须扫全库 **0.89–1.06s**（热缓存仍 0.92–1.08s）；每次 `ensure_body_cache` 对 8126 篇 `stat`；`search_body` 每行 `to_lowercase()` 一次搜索≈重分配 90MB。修复：`search.rs` 热路径降分配 + `state.rs` 缓存校验避免每搜全量 stat（用 TTL/NoteMeta mtime + 事件失效）。
2. **虚拟视图过滤（B5 + B7 P1-7）**：8,126 篇 `apply_view` **1.06–1.20s**（罕见/无命中同样）；`AppState` 首次打开视图 **6.48s**，暖重算 1.17s；根因 `views.rs` 每篇正文 `to_lowercase()` + `state.rs` `cached_bodies()` 克隆 90MB（瞬时 ~180MB）。修复契约：`views.rs` 新增 `apply_view_borrowed(spec, notes, bodies: &[(&str,&str)], limit)` 共享实现并优化大小写匹配；`state.rs` 用 `&body_cache` 引用表调用，去掉 90MB 克隆。
3. **AI 流式 O(n²) 克隆 + 每帧渲染（B4 + B7）**：4MB 流式写线程 1033ms、UI poll 8.3ms/帧且与写线程共锁（`ai.rs` 每块 `t.delta = full.clone()`、`app.rs` 持锁克隆 delta）；1MiB AI 回复面板每帧 50.9ms；`flush_ai_chat` 4MB 会话 10.9ms/写 3.9MB；pending 摘要 1MiB 3.76ms/次。修复：`ai.rs` 增量快照/避免 O(n²) 全量克隆 + `app.rs` 缩短锁内拷贝；`ai_confirm::preview_text` 不再整段 flatten 后截断；其余 `right_panel`/flush 记 P2。
4. **链接失效重复构建（B2 P1）**：`invalidate_links` 不取消运行中的后台建图；保存后再次请求会让同一库建两遍（CPU 8.88s vs 4.30s，2.06×）；`current_links/related_notes_current` 内部同步 `ensure_links` 是 4.20s UI 陷阱（当前生产 UI 不调用）。修复：后台构建加 cancel 标志/request 复用（或旧结果按 vault 签名丢弃），移除/改异步化同步兜底（至少确保生产路径不触发；测试可同步）。
5. **每帧无效构建（B7 P1-3/4/5）**：palette 的 quick/命令面板/快捷键帮助在关闭状态仍每帧构建；`quick_open_matches`/`register_recent_note` 每次 O(N) 克隆 8126 rel + 线性查找；侧栏文件树每帧全量重建且 Recent 每帧 stat（`state.rs` + `sidebar.rs`，较大）。本轮先修 `palette.rs` early-return + `state.rs` quick/recent 去 O(N) 克隆/查找；侧栏派生索引留 P2/后续。
6. **Embedding 相关笔记每帧全表（B7 P1-6）**：链接页每帧 `search_top_k` 全表 cosine + 全量 sort + 每 entry `rel.clone()` + `entry` 线性扫 + titles HashMap 重建（8k×dim 每帧）；`embed.rs` 增加 `by_rel` 索引 + top-k 用堆/只克隆入选项，`right_panel.rs` 缓存或至少降低每帧成本（若需 state 字段则留下轮）。
7. **搜索标题模糊评分（B7 P1-12）**：`fuzzy_score` 每候选分配两份 `Vec<char>`（8k×2/击键）；`search.rs` 去分配/复用缓冲；侧栏过滤 P50 85ms 的根因之一。
8. **大笔记预览/编辑帧（B3 P1）**：455KB 切编辑一帧 **799ms**；`preview_source_hash` 每帧哈希整份草稿（5MB 占 12.1ms/帧）；5MB 预览帧 60–70ms。本轮优先查 `preview_source_hash`/editor 缓存 key（若单独可改则修，否则记 P2 方案）。
9. **embedding 构建准备同步 UI（B7 P1-8）**：点构建时在 spawn 前做 `ensure_body_cache` + 全库 text format/截断/SHA-256（~100–300ms 冻结）；把准备搬进后台线程（若 state 改动可控则修，否则下轮）。
10. **切库/Vault 操作同步全扫（B7 P1-9）**：`switch_vault` UI 线程 `while !step_vault_scan(MAX)`；新建/重命名/删除/导出/日记各触发全库 scan + `scan_signature` 重复 stat。较大改动，建议 P2/下轮拆 lane；本轮可先消除 `scan_signature` 重复遍历（若安全）。
11. **查找栏/编辑器克隆（B7 P1-10/11）**：O(M·m) 匹配 + 每次克隆 draft；每帧比较/克隆全文。P2 下轮或独立 lane。

### P2（记录，不在本轮优先）
- 链接面板每帧 11–12ms（软件渲染）、AC 节点 366k ~40MB、`split_frontmatter` 90MB 复制、views 2000 个 O(n²)、sidebar 200 结果未分页、AI 面板 1MB 每帧 50.9ms（需渲染层缓存）、flush ai-chat 全量重写、B6 CLI RSS 采样口径偏低（以 B1/B8 为准）。
- 各 lane 限制：无 GPU/真实 GUI 帧，无 root 丢页缓存，P16 未跑 GUI scene，B6 无长驻 GUI 内存；B1/B8 已证明三端真实库只读指纹不变。

## 3. Phase 2（并行修复契约，免费模型）
- 回退点：`rollback/pre-perf-2026-12-21`（基线 `38fec09`）。
- 文件所有权（互斥）：L1 `src/search.rs`；L2 `src/state.rs`；L3 `src/views.rs` + `src/layout.rs`；L4 `src/view/palette.rs`；L5 `src/ai.rs` + `src/app.rs`；L6 `src/ai_confirm.rs` + `src/ai_vision.rs`；L7 `src/embed.rs` + `src/links.rs`。每个 lane 只改自己的文件/测试，不改其他文件；最后主线集成 + `cargo check --tests` + 全量 `cargo test` + `scripts/run-acceptance.sh` + `guardrails.sh`。
- 默认**只 commit，不发版/不部署**；等用户确认再发。


## 4. Phase 2 执行结果
见 `docs/PERF-FIX-2026-12-21.md`：7 条免费 lane 修复 + 主线借用视图集成；check 0 warnings，967 passed / 7 ignored，acceptance 247s；未发版/未部署。
