# Lane 4 · open-fast（2026-12-22）

目标：打开/切换笔记的首帧不再在 UI 线程同步等大笔记预览；超大笔记降级为加载骨架；
后台预取最近/可见笔记正文。总计划见 `docs/PLAN-2026-12-22-performance-100x.md`。

## 文件所有权（只改这些）

- `src/state.rs`：`open_note` / preview / body cache / 预取相关函数 + 测试
- `src/view/editor.rs`
- `src/view/mod.rs`（打开/预览必要处 + 测试）
- 本文件、`CHANGELOG.md`（一行）

## 设计

### 1. 首帧骨架（不阻塞 UI）

- `load_editor_for_active`（每次打开/切换/关标签都会走）在清 `preview_full` 时记一个一次性
  标记 `preview_first_paint = Some(tab.id)`，并清掉上一篇的 `preview_render_large`。
- `preview_pane` 命中 `PreviewCache` 时照常复用（语义不变）；未命中时问
  `AppState::preview_paint`：
  - 可见源码 < `PREVIEW_FIRST_PAINT_DEFER_BYTES`（16KB）→ 直接渲染（骨架只会闪一下）；
  - ≥ 16KB 且有运行时 `Waker` → 本帧只画骨架并消费标记，请求下一帧，下一帧正常渲染。
    没有 waker（headless 场景渲染、单帧测试）时照常渲染，避免永远停在骨架。
- `Waker` 由已有的 `install_image_waker` 一并保存到 `repaint_waker`（同一个 runtime waker），
  不需要改 `app.rs`。headless / 测试没有 waker 时 `schedule_preview_repaint` 是 no-op。

### 2. 超大笔记降级预览

- `PREVIEW_LARGE_BYTES = 256KB`。草稿 ≥ 256KB 且未「查看全文」、未点「渲染预览」时，
  `preview_paint` 恒返回 `SkeletonLarge`：不解析 Markdown、不写预览缓存，骨架卡片显示
  文件大小 + 「渲染预览」/「编辑」按钮。
- 「渲染预览」调 `request_large_preview(rel)`（清标记、记下这一篇），下一帧渲染
  （仍受原有 200KB 截断与「查看全文」语义约束）。
- 这样 455KB 笔记打开/切换时不可能再出现 0.8–3s 的同步冻结；需要预览时由用户显式触发。

### 3. 打开走 body cache

- `BodyCacheEntry` 增加 `frontmatter`（原来只存 body）。
- `open_note` 新建标签前先 `drain_body_prefetch`，再 `cached_body_for_open`：对缓存条目做
  一次 `stat`（mtime + size 校验，SMB 上远便宜于整篇读），命中就直接组装标签；
  不命中/过期才 `vault::read_note`。搜索、`ensure_body_cache` 仍按原 mtime/size 规则复用。

### 4. 后台预取（限并发）

- `BodyPrefetch`：共享队列 + 去重集合 + 结果队列 + `active`/`peak` 计数，`Arc<Mutex<..>>`。
- `open_note` 结束后调度：最近打开（≤8）+ 当前笔记在扫描列表中的邻居（±6），上限 12 条；
  已有 body cache 或已排队的跳过。
- 最多 2 个 worker：先 `compare_exchange` 抢槽位再取任务，`active` 永远不超过
  `PREFETCH_MAX_THREADS`（即使上一轮线程还没退出）。读完 push 结果并请求一帧。
- 结果在下一次 `open_note` / `ensure_body_cache` 时合并进 `body_cache`；输入永远不等线程。
- 只有真实 GUI（`install_image_waker`）打开预取；headless 测试默认关闭，保持确定性。

## 测试与基线

新增 4 个测试（全量 `cargo test --bin runenote`：**1074 passed / 8 ignored**）：

- `state::tests::open_note_serves_a_validated_cached_body_without_rereading_disk`：
  缓存正文与磁盘不同 → 打开得到缓存；mtime 过期 → 回退磁盘。
- `state::tests::preview_paint_defers_the_first_frame_and_keeps_large_notes_loading`：
  小笔记直接渲染；大源码只延一帧；≥256KB 持续骨架，`request_large_preview` 后才渲染。
- `state::tests::prefetch_reads_recent_notes_into_the_body_cache_with_bounded_concurrency`：
  6 篇笔记预取完成、结果落缓存、峰值并发 ≤ 2。
- `view::tests::first_preview_frame_after_open_is_a_skeleton_then_renders`：
  真实视图下首帧有骨架且预览缓存零新增，下一帧才渲染；≥256KB 多帧都保持加载卡片。

可复现基线（`probe_455kb_preview_to_edit_frame`，debug 构建，仅看相对量）：
465,942 字节笔记，预览首帧 **52.1ms** 且 `deferred=true`（旧行为是在这一帧同步解析
~200KB Markdown；计划里记录的 release 观察是 0.8–3s / 799ms 级别的冻结）。
同一探针里 455KB 的编辑首帧仍需 65s（debug 下 TextArea 全量排版，属于既有编辑路径，
不在本 lane 范围）。release 数字没有重测：本机共享 target 没有 release 产物，重建全部依赖
代价太大，按「省机器负载」的约定跳过。

## 合并点 / 遗留

- `src/state.rs` 与 links/vault 两条 lane 可能在同一区域相邻（body cache / vault 安装），
  冲突由主线解决；本 lane 没动扫描、链接图、搜索索引逻辑。
- 预取结果目前只在 `open_note` / `ensure_body_cache` 合并（`app.rs` 不在本 lane 所有权内，
  不能加 `poll` hook）。真实使用中打开下一篇就会吃到；如果主线后续在 `poll` 里加一个
  `drain_body_prefetch` hook（需要把方法提到 `pub`），落地会更及时。
- `load_editor_for_active` 里加了标记写入：它不属于其他 lane，且是 open/switch 的公共路径。
- 不 commit、不推远端。
