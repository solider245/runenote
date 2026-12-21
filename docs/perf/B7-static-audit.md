# B7 · 静态热点审计（Phase 1）

> Lane `B7-static-audit`，2026-12-21。基线 v0.4.2（代码 `38fec09`，工作区 HEAD `79e9230` 只多 docs）。
> 本轮此前一次在 OpenRouter 上 429 失败，现用 SubQ 免费池重开。
> **红线**：只写本文件；未改 `src/`；未 commit/push；未写真实 vault/config；未联网。
> 方法：只读源码 + 交叉引用 B1/B2/B3/B4/B5 的已有测量；本 lane 不做新测量，只给有 `file:line` 证据的静态结论与验收口径。

## 0. 口径与假设

- RuneNote 是「每帧重建整棵 El 树」的即时模式 UI：`view()`（`src/view/mod.rs:12`）每次出帧都会重新构建 sidebar / editor / right panel / 所有 overlay。因此下文所有「每帧」成本都按 **每出一次帧就付一次** 计算，而不是每次布局变化才付。
- 帧何时出现：有动画/输入/滚动/光标闪烁时持续出帧；后台任务运行期间由 `tx.wake_after` 主动续帧（`src/app.rs:410,413,465,532,539`），链接/embedding 构建期间是 200ms 一帧。
- 复杂度里的 N = vault 笔记数（真实库 8126），B = 全库正文字节（90.3 MB），L = 行数，M = 活跃笔记字节数。
- 引用的实测数字来自 `docs/perf/B1/B2/B3/B4/B5`，本文件不重复它们的实验；只补充它们没给出的**根因代码位置**。
- 分级沿用其它 lane：P0 = 崩溃/必现卡死/不可用；P1 = 高影响（每帧几十 ms 或同步全库工作）；P2 = 中低影响或只在特定路径。
- 「并行」= Phase 2 是否能与其它条目同时修：不同文件可并行；同一文件（尤其 `state.rs`）按 PLAN 只在集成 lane 串行落。

## 1. 结论摘要

| 级别 | 数量 | 一句话 |
|---|---:|---|
| P0 | 0 | 静态审计没有发现确定的崩溃/死锁/必现冻结；最重的都在 P1。 |
| P1 | 12 | 主要是「每帧/每击键做全库工作」和「UI 线程同步全库 I/O」。 |
| P2 | 14 | 每帧重复分配、重复复制、缓存键成本、焦点突发等。 |

最高优先的 5 条（Phase 2 建议先做）：

1. **P1-1** `ensure_body_cache` 每次正文搜索都对全库 8126 篇 `stat`。
2. **P1-2** `search_body` 对每一行 `to_lowercase()`，一次搜索≈把 90 MB 正文重新分配一遍。
3. **P1-3** 侧栏文件树每帧全量重建；「最近修改」排序每帧对展开目录内每篇 `stat`。
4. **P1-4** quick / palette / 快捷键帮助三个 overlay **在关闭状态下也每帧构建**。
5. **P1-9** 切换 vault 在 UI 线程同步扫完整库；新建/重命名/删除/导出/日记也各触发一次全库重扫。

---

## 2. P0

无。没有发现确定的 panic、死锁、无限循环或必现 UI 冻结。

可能升级为 P0 的条件（需 Phase 2/动态验证）：P1-7（保存视图时全库正文克隆 + 小写化，峰值内存可能再涨 ~180 MB）在低内存机器上可能触发 OOM；P1-6（链接页签每帧全表语义搜索）在 embedding 维度很大时可能吃掉整帧预算。

---

## 3. P1（高影响）

### P1-1 `ensure_body_cache`：每次正文搜索/相关检索/视图都对全库每篇 `stat`

- **位置**：`src/state.rs:3225-3257`（循环 `3231-3255`，`std::fs::metadata` `3233`，读文件 `3242`，`split_frontmatter` `3246`）；调用者 `src/state.rs:3136`（`refresh_search`）、`3175`（`related_notes_for`）、`3263`（`cached_bodies`）。
- **触发路径**：正文搜索模式下每次停顿 150 ms（`src/app.rs:448-456` 的 debounce → `refresh_search`）；每次「查笔记」；每次保存视图计算；每次 embedding 构建准备。
- **复杂度/量化**：N 次 `root.join(rel)`（每篇一个 `PathBuf` 分配）+ N 次 `metadata` 系统调用，即使全部命中缓存也要跑完。真实库 N=8126。B1 测得同一批文件的一次完整 `read_dir+stat` 是 52 ms（release）/107 ms（debug），所以每次搜索至少多付这个量级；冷盘更差。B3 的正文搜索 P95 ~300 ms 里包含这部分。
- **代码证据**：

```rust
// src/state.rs:3231
for note in &v.notes {
    let rel = note.rel.as_str();
    let meta = std::fs::metadata(root.join(rel)).ok();   // 每次调用都对全库 stat
    ...
    if cache.get(rel).is_some_and(|e| e.mtime_ns == mtime_ns && e.len == len) { continue; }
```

- **建议修复**：`NoteMeta` 已经有扫描时的 `mtime`，缓存条目也存了 `mtime_ns/len`；直接拿 `note.mtime` 与缓存比较，只有不一致时才 `stat`/重读。再加一个「上次校验时间」或按保存/刷新事件驱动失效（`save_tab_if_dirty` 已经会 `body_cache.remove(&rel)`），让搜索路径完全不 stat。另：`3246` 的 `split_frontmatter(&c).1.to_string()` 是第二次全量复制，改成 `split_frontmatter_owned(&c).1` 或借用切片。
- **验收**：8k 库正文搜索一次 `stat` 次数 ≈ 0（可用 strace 计数：`statx` 从 8126 降到 0）；搜索 P50/P95 回到 `search_body` 本身的纯 CPU 水平；B3 的搜索基准复跑不回归。
- **并行**：`state.rs`，与其它 state 条目同 lane 串行。

### P1-2 `search_body`：每行都 `to_lowercase()`，一次搜索把 90 MB 正文重新分配一遍

- **位置**：`src/search.rs:94-141`（小写化 `123`），调用 `src/state.rs:3141`。
- **触发路径**：正文搜索每次刷新（用户每停顿 150 ms 一次）；「查笔记」的相关检索；保存视图。
- **复杂度/量化**：对全库每一行做一次 `String` 分配 + 小写复制，总计≈B（90.3 MB）字节的临时分配/复制，且多关键词时同一行还会被 `terms.iter().all(...)` 反复扫描。就算第一行就命中上限，也要扫描到上限之前的所有行。B3 的 P95 ~300 ms 与这个量级一致。
- **代码证据**：

```rust
// src/search.rs:122
for (idx, line) in body.lines().enumerate() {
    let lower = line.to_lowercase();          // 每行一次分配
    if !terms.iter().all(|t| lower.contains(t.as_str())) { continue; }
```

- **建议修复**：ASCII 快路径用 `eq_ignore_ascii_case`/`memchr` 先找首字符；非 ASCII 时只对确实包含首字符的行做小写；或复用一块 `String` 缓冲逐行 `clear()+push_str`。多关键词先找最长/最罕见词再验证其余。
- **验收**：同一查询结果集不变（已有 `body_search_borrowed_and_owned_bodies_agree` 等单测可扩展成分配计数）；一次全库搜索的分配字节数从 O(B) 降到 O(命中行)。
- **并行**：只动 `search.rs`，可独立并行。

### P1-3 侧栏文件树每帧全量重建；「最近修改」每帧对展开目录内每篇 `stat`

- **位置**：`src/state.rs:7550-7565`（每帧重建 `children_dirs`/`children_notes`，`7563` 每篇做 `Path::parent + to_string_lossy + replace`）、`7601-7610`（Recent 排序 `note_mtime_ns`）、`7624-7632`（`fs::metadata`）；调用 `src/view/sidebar.rs:406`。
- **触发路径**：侧栏可见时的每一帧（空闲、滚动、输入、流式回复都算）。
- **复杂度/量化**：每帧 O(N) 次 `String` 分配（真实库≥8126 个父路径字符串）+ O(N) 次 `BTreeMap` 插入 + 每个展开目录一次 `Vec` 克隆和排序；`TreeSort::Recent` 时再对展开目录里的每篇做一次 `stat`（默认展开所有顶层目录，所以实际≈8126 次/帧）。`tree_limit`（默认 500）只限制最终行数，**不限制**前面的建表工作，函数注释里「walk stops as soon as the limit is reached」只对行输出成立。
- **代码证据**：

```rust
// src/state.rs:7562
for n in &v.notes {
    let parent = Path::new(&n.rel).parent().map(|p| p.to_string_lossy().replace('\\', "/")).unwrap_or_default();
    children_notes.entry(parent).or_default().push(n);
}
...
// src/state.rs:7604
.map(|n| (note_mtime_ns(&v.root, &n.rel), *n))   // Recent: 每帧 stat
```

- **建议修复**：把 `children_dirs/children_notes` 作为 `Vault` 的派生索引，只在扫描安装时构建一次；排序结果按 `(sort, expanded_dirs revision)` 缓存。Recent 用扫描时已有的 `NoteMeta.mtime`，不要每帧 `stat`。
- **验收**：侧栏空闲帧不再有任何文件系统调用（strace 0 次 `statx`）；8k 库每帧树构建的分配次数从 O(N) 降到 O(可见行数)。
- **并行**：`state.rs` + `sidebar.rs`，需同一 lane。

### P1-4 quick / palette / 快捷键帮助：关闭状态下也每帧完整构建

- **位置**：`src/view/palette.rs:132-161`（keys help 全表）、`163-166`（`filtered_commands`）、`273-276`（`quick_open_matches`）；统一由 `src/view/mod.rs:26-30` 每帧调用。
- **触发路径**：任意一帧，即使三个弹窗全关着。
- **复杂度/量化**：每帧至少一次 `quick_open_matches()`（见 P1-5，≈8126 个字符串克隆 + 5×8126 次比较）和一次 `filtered_commands()`（空查询时 `COMMANDS.to_vec()`；非空时每条命令 `label.to_lowercase()`）；keys-help 每帧构建约 50 行元素。真实库上这是纯浪费的常驻开销。
- **代码证据**：

```rust
// src/view/palette.rs:273
fn quick_dialog(s: &AppState, k: &Kit, layer: &mut Vec<El>) {
    let notes = s.quick_open_matches();   // 在检查 s.quick_open 之前
    ...
    Dialog::new("quick", "快速切换").open(s.quick_open)
```

- **建议修复**：像 `vault_switcher_dialog`（`palette.rs:33-35` 有 `if !s.vault_switcher_open { return; }`）一样，在函数开头对 `palette_open` / `quick_open` / `keys_help_open` 提前返回。列表结果可以缓存在 state 里，只在 query 改变时重算。
- **验收**：三个弹窗关闭时三者的构建函数立即返回（可用计数/单测断言）；空闲帧分配次数显著下降；`⌘K/⌘O/⌘/` 打开后内容与现在一致。
- **并行**：只动 `palette.rs`，可独立并行（但 P1-5 的 state 部分需协调）。

### P1-5 `quick_open_matches` / `register_recent_note`：每次调用 O(N) 克隆 BTreeSet + O(R×N) 线性查找

- **位置**：`src/state.rs:3452-3466`（`register_recent_note`）、`3468-3487`（`quick_open_matches`）；调用 `open_note` `3420/3436`、`switch_tab` `3518`、`palette.rs:275/334`、`app.rs:915`。
- **触发路径**：每次打开/切换笔记；每帧（因为 P1-4 的 quick_dialog 无条件调用）。
- **复杂度/量化**：每次调用构造 `BTreeSet<String>` 克隆全部 8126 个 rel；非空查询再走 `filter_notes`（P1-12）；空查询对最近 5 条各做一次全库线性 `find`（5×8126 次字符串比较）并克隆 `NoteMeta`。打开一篇笔记 = 至少 8126 次分配。
- **代码证据**：

```rust
// src/state.rs:3454
let present: BTreeSet<String> = v.notes.iter().map(|n| n.rel.clone()).collect();
...
// src/state.rs:3480
.filter_map(|r| v.notes.iter().find(|n| &n.rel == r).map(NoteMeta::clone))
```

- **建议修复**：vault 里维护 `HashMap<String, usize>`（rel → index）随扫描更新；`present` 检查改成 `contains_key`，最近笔记直接按索引取。`recent_notes` 的清理只在扫描安装/删除时做一次，不要在每次打开时做。
- **验收**：打开/切换笔记时不再有 O(N) 分配；quick 列表内容与顺序与现在完全一致（现有 `quick_open_empty_query_lists_recent_notes_and_enter_opens` 测试可直接复用）。
- **并行**：`state.rs`，与 P1-1/P1-3 同 lane 串行。

### P1-6 链接页签：每帧全表语义搜索 + 全量排序 + 关键字全库扫描 + 标题表重建

- **位置**：`src/view/right_panel.rs:1003-1005`（每帧 `links_for_current` / `semantic_related_view` / `related_for_current`），`1303-1330`（每帧 `index.entry` + `search_top_k` + 构建 `titles` HashMap）；`src/embed.rs:431-434`（`entry` 线性扫描）、`514-534`（`search_top_k` 对每个 entry 算 cosine、`rel.clone()`、全量排序后截断）；`src/links.rs:496-549`（`keyword_related` 全库出链扫描）。
- **触发路径**：右侧切到「链接」页签时的每一帧（滚动、点击、流式回复都会出帧）。
- **复杂度/量化**：`search_top_k` = O(N·dim) 浮点乘加 + N 次 `String` 克隆 + O(N log N) 排序，只为取 top 12；`entry` 再线性扫一次；`titles` 每帧重建 8126 项的 HashMap；`keyword_related` 再 O(N×outgoing)。索引 8k 篇、dim=768 时单次 cosine 全表约 620 万次乘加，每帧都在做，且结果在两帧之间通常完全不变。
- **代码证据**：

```rust
// src/view/right_panel.rs:1313
let hits = index.search_top_k(&entry.vector, crate::state::SEMANTIC_RELATED_K + 1);
// src/embed.rs:519
for entry in &self.entries { ... hits.push(SearchHit { rel: entry.rel.clone(), score }); }
hits.sort_by(...); hits.truncate(top_k);
```

- **建议修复**：按 `(active_rel, index generation)` 缓存 `semantic_related_view` 和 `related` 结果；`EmbedIndex` 增加 `by_rel: HashMap`；`search_top_k` 用固定大小最大堆、只在入堆时克隆 rel，避免全量排序。
- **验收**：同一篇笔记静止时链接页签每帧不再做向量扫描（可用计数断言 cosine 调用次数为 0）；切笔记后结果与现在一致；B2 的面板帧时间不回归。
- **并行**：`right_panel.rs` + `embed.rs`，可相对 state 条目独立并行。

### P1-7 保存视图：先克隆全库正文，再对每篇正文 `to_lowercase`

- **位置**：`src/state.rs:7399-7424`（`view_results` / `compute_view_results` → `cached_bodies`），`src/state.rs:3262-3272`（全库正文克隆），`src/views.rs:253-290`（`apply_view`），`319-327`（`query_matches` 对整篇 body 小写化）。
- **触发路径**：点击一个带 query 或 tags 的保存视图（`open_saved_view`）；每次 `view_results` 缓存未命中。
- **复杂度/量化**：`cached_bodies` 复制 B=90.3 MB 正文（+8126 个 rel），`query_matches` 再为每篇正文生成一份小写副本（再 90 MB）——瞬时约 180 MB，外加 8126 次 `String` 分配。B1 测得带 body_cache 的完整会话 HWM 已 500-630 MB，这里再叠一层。tags 视图还会对每篇跑 `parse_frontmatter_fields`（内部再 `split_frontmatter` 全量复制）。
- **代码证据**：

```rust
// src/state.rs:7420
let bodies: Vec<(String, String)> = if needs_body { self.cached_bodies() } else { Vec::new() };
// src/views.rs:325
let body = body.to_lowercase();
```

- **建议修复**：`apply_view` 改成借用 `&body_cache`（像 `search_bodies` 一样传 `&[(&str, &str)]`）；正文匹配先做大小写无关的关键词预筛（首字符/ASCII 快路径），只在命中时小写；frontmatter tags 在扫描时解析并缓存到 `NoteMeta`。
- **验收**：打开 8k 视图的峰值分配从 ~180 MB 降到 O(结果数)；结果集不变；B5 的视图场景复跑。
- **并行**：`state.rs` + `views.rs`，需协调。

### P1-8 embedding 构建准备：全库文本复制 + SHA-256 全在 UI 线程

- **位置**：`src/state.rs:7213-7225`（在 `std::thread::spawn` 之前）。
- **触发路径**：设置里点「构建索引」/「重建索引」。
- **复杂度/量化**：`ensure_body_cache`（P1-1）+ 对每篇 `format!("{}: {}", title, body)`（又一次 90 MB 复制）+ `truncate_chars(...).to_string()`（每篇 ≤8000 字符）+ `sha256_hex`（8126×8000 ≈ 65 MB 哈希）全部同步跑在 UI 线程，然后才起后台线程。release 下约 100-300 ms 冻结（debug 更久），期间窗口不响应。
- **代码证据**：

```rust
// src/state.rs:7220
let text = format!("{}: {}", note.title, entry.body);
let text = crate::ai::truncate_chars(&text, EMBED_TEXT_CHAR_LIMIT).to_string();
let sha = crate::sync::sha256_hex(text.as_bytes());
texts.push(crate::embed::NoteText::new(note.rel.clone(), sha, text));
```

- **建议修复**：把 `texts` 的构建（读正文、截断、哈希）整体移到刚 spawn 的线程里，UI 线程只负责 `ensure_body_cache` 的快速校验（或也移过去，构建期间只置 `building=true`）。进度用现有的 `processed` 原子量。
- **验收**：点构建按钮到窗口能继续响应 < 16 ms；构建结果与现在一致；取消按钮在准备阶段也可用。
- **并行**：`state.rs`，与 P1-1 强相关，建议同一 lane。

### P1-9 普通 UI 操作触发同步全库重扫（切换 vault 最重）

- **位置**：`src/state.rs:3013-3033`（`switch_vault`：`while !self.step_vault_scan(usize::MAX) {}` 在 `3028`），`3099-3121`（`refresh_vault` 全量 walk + `scan_signature`），以及 `3568`（新建）、`3597`（新建文件夹）、`3620`（重命名）、`3639`（删除）、`4185`（wikilink 新建）、`4372`（导出 AI 对话）、`4469`（写入）、`4504`（日记）；刷新按钮 `src/view/sidebar.rs:133`。
- **触发路径**：切换 Vault、新建/重命名/删除笔记、打开日记、点侧栏刷新。
- **复杂度/量化**：每次都 `vault::scan` 全库（8126 文件：read_dir + symlink_metadata，B1 实测 52-107 ms release 热缓存）+ `scan_signature` 再走一遍（B1 P2 已指出重复）+ 清空预览缓存 + 失效链接图。`switch_vault` 还额外做 `save_all_tabs`（同步写盘）和 `adopt_ai_chats_for_vault`（读整个 ai-chats.json），全程阻塞 UI；启动路径特意做成了分帧扫描（`step_vault_scan`），切库路径却一次性跑完。
- **代码证据**：

```rust
// src/state.rs:3028
while !self.step_vault_scan(usize::MAX) {}
```

- **建议修复**：切库复用启动的增量扫描（设置 `scan_session`，由 `poll` 分帧推进，完成后安装）；新建/删除/重命名改为增量更新 `vault.notes/dirs`（插入/删除一条 + 失效相关缓存），不要全量重扫；`scan_signature` 直接复用扫描结果（B1 P2 已建议）。若必须全扫，至少放到后台线程。
- **验收**：8k 库上切库首个可交互帧 < 100 ms（扫描在后台完成，侧栏显示进度）；新建/删除笔记的 UI 线程工作为 O(1)；真实库前后指纹不变。
- **并行**：`state.rs` + `sidebar.rs`，与其它 state 条目同 lane。

### P1-10 查找栏：O(n·m) 朴素匹配 + 每次重算全量克隆 draft

- **位置**：`src/state.rs:4043-4067`（`find_poll`），`4054` 克隆全文；`1997-2009`（`find_at`），`2011-2032`（`find_matches`）。
- **触发路径**：⌘F 打开查找栏后每次输入/每次编辑（`last_source_len` 变化就重算）。
- **复杂度/量化**：最坏 O(M·m)（M=笔记字节，m=查询长度）：每个起点都尝试匹配，失败只前进一个字符；每个字符比较都要构造两次 `to_lowercase` 迭代器。1 MB 笔记 + 20 字符查询无命中≈2000 万次字符比较，每击键一次，再加一份 1 MB 的 `draft.clone()`。p99 69 KB 时约 140 万次，仍在每击键路径上。
- **代码证据**：

```rust
// src/state.rs:4054
let source = tab.draft.clone();
// src/state.rs:2020
let Some(ch) = haystack[start..].chars().next() else { break };
start += ch.len_utf8();   // 每次只前进一个字符
```

- **建议修复**：ASCII 快路径用 `memchr`/`windows` + `eq_ignore_ascii_case` 一次跳过；非 ASCII 先按首字符定位候选；匹配在 `&tab.draft` 上做，不要克隆；只在 query/内容真正变化时重算（源长度相同但内容变了的旧问题也一并能修）。
- **验收**：1 MB 笔记无命中查询的耗时不随查询长度线性劣化（目标 < 5 ms）；匹配结果与现有 `find_matches_*` 单测一致。
- **并行**：`state.rs`，同 lane。

### P1-11 每次击键全量克隆编辑器文本

- **位置**：`src/app.rs:418-423`（poll 步 1：全量比较后 `s.editor.text.clone()`），`src/state.rs:3273-3282`（`flush_editor_to_tab` 同样的比较+克隆，在保存/切页签/切笔记时又做一次）。
- **触发路径**：编辑时的每一帧；保存/切换时重复。
- **复杂度/量化**：每帧 O(M) 比较 + 变化时 O(M) 复制。真实库 p50 7.4 KB、p99 69 KB、max 455 KB。1 MB 笔记在 60 fps 下≈60 MB/s 复制，并把编辑器和 tab 两份缓冲同时保留。不是最大头，但对大笔记是持续的带宽/内存压力。
- **代码证据**：

```rust
// src/app.rs:420
if s.tabs[idx].mode == EditorMode::Edit && s.tabs[idx].draft != s.editor.text {
    s.tabs[idx].draft = s.editor.text.clone();
```

- **建议修复**：用 TextEdit 的 revision/dirty 计数判断变化（rune 的 TextEdit 若有 generation），不要比较全文；或让 tab draft 与 editor 共享同一份 `Arc<str>`/rope，只在保存时物化。
- **验收**：无输入时每帧 0 次 O(M) 比较；输入时最多一次 O(M) 物化；保存行为不变。
- **并行**：`app.rs` + `state.rs`，需协调。

### P1-12 `fuzzy_score`：每个候选都分配两份 `Vec<char>`

- **位置**：`src/search.rs:14-20`（`q` 和 `hay` 的 `Vec<char>`），`43-63`（`filter_notes` 对每篇 title 和 rel 各调一次）；每击键调用 `src/view/sidebar.rs:363`、`src/view/palette.rs:275`。
- **触发路径**：侧栏标题搜索/快速切换的每次击键（且见 P1-4，每帧）。
- **复杂度/量化**：8126 篇 × 2 次 = 每击键约 1.6 万个 `Vec<char>` 分配，并把约 42 万标题字符 + 60 万路径字符逐个压入堆。B5 测得 8k 笔记过滤 P50 85 ms / P95 160 ms / max 320 ms，本条目是它的根因。
- **代码证据**：

```rust
// src/search.rs:19
let hay: Vec<char> = text.to_lowercase().chars().collect();
```

- **建议修复**：直接在 `str::chars()` 的 `to_lowercase` 迭代器上做子序列匹配，不 collect；query 的 `Vec<char>` 每次过滤只算一次（现在是每个候选都重算）；必要时在 `NoteMeta` 里缓存小写标题。
- **验收**：8k 过滤的分配次数从 O(N) 降到 O(1)；B5 的同一基准 P95 明显下降；匹配结果与现有 fuzzy 测试一致。
- **并行**：只动 `search.rs`，可独立并行。

---

## 4. P2（中低影响）

### P2-1 预览缓存键每帧做 O(N) 查找 + 全篇 FNV 哈希

- **位置**：`src/view/editor.rs:114-126`（`preview_key`，`355` 每帧调用），`src/state.rs:3888-3895`（`note_mtime` 线性找 rel），`src/state.rs:2146-2152`（`preview_source_hash` 遍历全文）。
- **触发路径**：预览/分栏模式的每一帧。
- **量化**：每帧 8126 次字符串比较 + 对整篇 draft（最多 455 KB，预览截断不参与哈希）做 FNV。1 MB 笔记≈1 ms/帧。
- **证据**：

```rust
// src/view/editor.rs:119
mtime: s.note_mtime(&tab.note_path),
// src/state.rs:2148
for b in source.as_bytes() { ... }
```

- **修复/验收**：`note_mtime` 改用 rel→index 的 HashMap（与 P1-5 共用）；`source_hash` 只在 draft revision 变化时重算（缓存到 Tab）。验收：静止帧 0 次哈希。

### P2-2 每帧重建整个 `Kit`，编辑器再克隆一份

- **位置**：`src/view/mod.rs:22`（每帧 `theme::kit_for(dark)`），`src/theme.rs:32-55`（`Kit::from_palette`：Oklab 换算 + 对比度求解 + 构造 Elevation 的多个 `Vec<Shadow>`），`src/view/editor.rs:77-80`（`k.clone()`）、`355`（每帧 `editor_kit`）。
- **触发路径**：每一帧。
- **量化**：每帧至少 1 次 `from_palette`（几十次颜色换算 + 十几次 Vec 分配）和 1 次完整 `Kit` 克隆（再复制 Elevation 的所有 Vec + Metrics/Extensions）。
- **证据**：

```rust
// src/view/mod.rs:22
let k = theme::kit_for(dark);
// src/view/editor.rs:78
let mut ek = k.clone();
```

- **修复/验收**：按 `dark` 缓存 `Kit`（`OnceLock`/两槽缓存），`editor_kit` 只覆盖 `metrics.text_area` 一个字段（或在 Kit 上做 `with_text_area` 构造）。验收：主题不变时每帧 0 次 `from_palette`/0 次 Kit 克隆。

### P2-3 AI 面板每帧多次克隆消息正文（除 Markdown 重建外）

- **位置**：`src/view/right_panel.rs:202`（错误气泡 `text(m.content.clone())`）、`235`（用户气泡）、`342`（`CopyButton::new(m.content.clone())`）。
- **触发路径**：AI 页签可见的每一帧；流式期间每帧都变。
- **量化**：每条消息每帧至少 1-2 份完整正文克隆（CopyButton 内部 `Into<String>` 持有），上限 200 条消息（`AI_CHAT_MAX_MESSAGES`）。B4 已测 Markdown 重建（P1-1），这里是同一循环里额外的 O(content) 复制。
- **修复/验收**：`CopyButton` 接受 `Arc<str>`/惰性取值，或在点击时才取内容；气泡文本用缓存好的元素（按消息 revision）。验收：静止帧 AI 面板 0 次正文克隆。

### P2-4 大纲页每帧克隆整篇正文并全篇扫描

- **位置**：`src/view/right_panel.rs:900`（`vault::outline(&s.active_body())`），`src/state.rs:3860-3865`（`active_body` = `draft.clone()`），`src/vault.rs:629-644`（逐行扫描）。
- **触发路径**：大纲页签可见的每一帧。
- **量化**：每帧 O(M) 复制 + O(L) 行扫描 + 每个标题一个 `String`。
- **修复/验收**：`active_body` 返回 `&str`/Cow，`outline` 直接借用；大纲按 tab revision 缓存。验收：静止帧 0 次正文复制。

### P2-5 AI 面板每帧 `first_local_image`：整篇克隆 + 每个候选 `is_file` stat

- **位置**：`src/view/right_panel.rs:1434-1456`（`first_local_image`），`1332-1341`（`active_apply_text` 全量克隆），调用在 `ai_panel` 每帧。
- **触发路径**：AI 页签可见的每一帧。
- **量化**：每帧 O(M) 复制 + 解析 `![...](...)` + 对每个候选做一次磁盘 `is_file`。
- **修复/验收**：借用正文；结果按 `(tab id, revision)` 缓存；只在 pending 动作需要图片时计算。验收：静止帧 0 次 stat。

### P2-6 `open_note` 打开大笔记：至少 3 份全文拷贝 + 2 次全篇计数

- **位置**：`src/state.rs:3412-3440`（读盘 `3425`、`split_frontmatter` `3426`、`Tab::new` `3433`），`1441-1472`（`full_text` 格式化、`count_words`/`char_count`、`recount`），`src/vault.rs:374-403`（`split_frontmatter` 返回两个 owned String）。
- **触发路径**：点击侧栏/链接/快速打开一篇尚未打开的笔记。
- **量化**：`read_to_string`（1×M）→ frontmatter+body 两份（1×M）→ `Tab::new` 里字数/字符数两次全篇扫描 → `load_editor_for_active` 的 `TextEdit::new(&tab.draft)`（再 1×M）。1 MB 笔记≈瞬时 3 MB+ 与 3 次扫描，均在 UI 线程。
- **修复/验收**：`split_frontmatter` 增加借用版本（frontmatter 长度 + `&str` body），只对 body 做一次计数（可合并 word/char 一趟），TextEdit 直接接管 body。验收：打开 1 MB 笔记的分配字节降到 ~1×M，行为不变。

### P2-7 每次切换笔记都重写整个 `config.json`

- **位置**：`src/state.rs:3524-3532`（`remember_last_note` → `persist_config`），`829-833`（`serde_json::to_string_pretty` + 写盘）。
- **触发路径**：打开/切换/关闭笔记。
- **量化**：每次 O(config 大小) 的 pretty 序列化 + 同步原子写；配置含 AI key/同步 key 等，文件不小。
- **修复/验收**：`last_note` 去抖/退出时统一写（窗口关闭已有 `persist_config`）；或只对 last_note 做小文件追加。验收：切笔记不再产生磁盘写。

### P2-8 窗口获得焦点后的同步突发：全库指纹 + 插件/技能/布局重载

- **位置**：`src/main.rs:404-415`，`src/state.rs:5178-5200`（`check_external_changes` → `scan_signature`），`4655-4665`（`reload_plugins`），`4773-4804`（`reload_mcp_skills_if_changed`），`6857-6874`（`reload_layout_config`）。
- **触发路径**：每次从其它窗口切回来（alt-tab）。
- **量化**：`scan_signature` 对 8256 个文件 `read_dir + metadata`、构造 `Vec<(String,u64,u64)>`、排序、哈希（B1 同量级≈50 ms release 热缓存，冷盘更慢）；随后插件目录扫描 + 每个 manifest 读配置 + skills 目录 walk + layouts.json 解析，全部在 UI 线程、焦点事件之后 200 ms 执行。
- **修复/验收**：指纹放到后台线程或复用扫描结果；插件/技能只在文件签名变化时才重载（技能已有签名，插件没有）；用 `notify` 文件监听替代焦点轮询。验收：8k 库 alt-tab 后无 >16 ms 的同步工作。

### P2-9 `EmbedIndex` 打开/保存的全量复制与重复字符串；`entry()` 线性查找

- **位置**：`src/embed.rs:208-300`（`load_from_disk`），`281-283`（每个向量 `to_vec()`），`367-395`（`save` 克隆 `rel/sha256` 并 pretty 序列化 manifest），`431-434`（`entry` 线性扫描）。
- **触发路径**：首次进入链接页 `ensure_embed_index`（`on_mount`）、embedding 构建结束后 `poll_embedding_index` 重载（`state.rs:7356`）、每次 `entry(rel)`。
- **量化**：8k×768 的向量≈24 MB 通过 per-entry `to_vec` 复制；`updated: HashMap<String,u64>` 与 `EmbedEntry.rel`、manifest 各存一份 rel 字符串（约 2-3×）；save 再克隆全部 rel+sha256。加载/保存在 UI 线程。
- **修复/验收**：`entries` 与 `updated` 合并成一个结构；`entry` 用 HashMap；save 的 manifest 直接从 entries 序列化（不中间克隆）。验收：打开链接页一次加载的分配≈1×向量数据。

### P2-10 `ApplyPreview` 同时持有 original/new_text/diff 三份文本

- **位置**：`src/ai_confirm.rs:367-425`（`new()` 存 `original.to_string()`、`new_text`、每行 owned 的 `diff`），`src/state.rs:6317-6325`（`apply_target` 再克隆一份原文）、`6348-6360`（消息整条克隆）。
- **触发路径**：点「追加到笔记/替换选区/转为链接」生成预览时。
- **量化**：1 MB 笔记≈原文 1× + 新文 1× + diff 行文本≈1×，再加消息克隆；B4 测得 1 MiB 预览峰值 live 5.8-7.2 MB。
- **修复/验收**：diff 行用 `(kind, range)` 引用 new_text，不复制行文本；`apply_to` 需要快照时只存原文哈希 + 长度。验收：峰值 live 降到≈2×M。

### P2-11 发送前 prompt 被整体复制 3–4 次

- **位置**：`src/state.rs:6133`（`pending.action.prompt.clone()`）、`6144`（`req.prompt.trim().to_string()`）、`6196`（再 `trim().to_string()`）、`6238-6239`（`AiMessage::user(prompt.clone())` + `last_prompt = Some(prompt.clone())`）、`6260`（history `to_vec()`）。
- **触发路径**：确认发送一个 AI 动作。
- **量化**：1 MB prompt≈4 MB 额外复制 + 完整历史克隆（B4 P2-2 已测 4 MB 历史 16.3 MB 分配）。
- **修复/验收**：`PendingAction` 直接 `take` prompt；`trim` 只切片不重建；`last_prompt`/消息共用 `Arc<str>`。验收：发送 1 MB prompt 的分配 ≤ 2×prompt。

### P2-12 pending 摘要每帧全量展平 + 两条脱敏全量扫描

- **位置**：`src/ai_confirm.rs:136-196`（`summary_lines`，每行 `redact_secrets`）、`216-230`（`preview_text` 先 `chars().map(...).collect()` 全文展平再截 80）、`247-267`（`mask_sk_tokens`/`mask_bearer_tokens` 无条件 `String::with_capacity(text.len())` 并复制全文）；每帧调用 `src/view/right_panel.rs:596`。
- **触发路径**：pending 卡片显示期间每一帧。
- **量化**：B4 测得 1 MiB prompt 摘要 3.76 ms/次、2.1 MB 分配；每行还要 2 次全量脱敏复制。pending 卡片在基线之上多 ~4.6 ms/帧几乎全在这里。
- **修复/验收**：摘要只在 `ai_pending` 变化时生成一次并缓存；`preview_text` 只迭代前 limit 个字符；脱敏先 `if !text.contains("sk-") && !text.contains("Bearer ") { return text }` 走零分配快路径。验收：pending 静止帧 0 次摘要重建。

### P2-13 SSE 每一行被 JSON 解析两次

- **位置**：`src/ai.rs:723`（`extract_usage(&line)`）与 `726`（`parse_sse_line(&line)`），分别定义在 `510-517` 与 `458-508`。
- **触发路径**：AI 流式响应的每一行 `data: {...}`。
- **量化**：每个 chunk 两次 `serde_json::from_str::<Value>`；一次长回复数千 chunk → 双倍 JSON 解析与 Value 分配（usage 通常只在最后一行出现）。
- **修复/验收**：解析一次 Value，同时取 delta/reasoning/finish/usage；或用轻量 `str::contains("\"usage\"")` 预筛 usage。验收：流式解析的 JSON 次数减半，行为不变。

### P2-14 链接层的小分配：匹配每字符两次哈希、`finish` 每节点一次 Vec、`index_of` 每次两个 String

- **位置**：`src/links.rs:1140-1143`（`contains_key` 后又 `get` 同一字符）、`1113-1118`（BFS 每个节点 `Vec<(char,usize)>`）、`561-565`（`replace + to_lowercase` 两次分配）。
- **触发路径**：链接图构建（前者）、每次查询 `links_for_current` / `related_for_current` / `keyword_related`（后者）、每帧链接面板。
- **量化**：8k 库 90 MB 正文逐字符匹配，双哈希≈每字符多一次；366k 节点对应 366k 次 Vec 分配（B2 已测建图 4.04 s，本条是其中的可优化点）；`index_of` 每帧被调多次。
- **修复/验收**：`match children.get(&ch)` 一次完成；`finish` 用索引循环 + 复用缓冲/或先 `mem::take(children)` 再遍历；`index_of` 对不含 `\` 的 rel 直接借用并只做一次 lowercase（或预存小写索引）。验收：建图时间与每帧查询有小幅但可复现的下降，测试全绿。

---

## 5. 本轮未覆盖 / 需动态测

1. **AI 流式期间的帧节奏**：`poll` 在 `s.ai.streaming` 分支里只克隆 delta，没有 `tx.wake_after`（全文件只有扫描/焦点/embedding/链接/窗口保存五处主动续帧，`src/app.rs:100,410,413,465,532,539`）。若没有其它动画/光标闪烁驱动，流式内容可能只在零星帧更新。需动态确认（有 GPU 的机器上测流式 UI 的更新频率与掉帧），再决定是否加 60-120 ms 的续帧。
2. **`Markdown` 内部缓存的真实命中**：预览因为装了 link handler 无法 memo（`state.rs:2167` 注释），AI 气泡每帧都重建。是否能用稳定的 key/stream_key 让 rune 内部缓存命中，需要读 rune 版本行为并实测。
3. **GPU 渲染下的帧预算**：B1/B2/B4 全部是 CPU 软件渲染（本机无 Vulkan），每帧 ms 数在有 GPU 的 macmini/P16 上会不同，P1/P2 的排序可能变化（B8 覆盖）。
4. **embedding 索引相关**：真实库目前没有构建 embedding 索引，`search_top_k`、`entry`、`EmbedIndex::open` 的实际耗时未测（需在临时 app_dir 用假 embedding 或真实免费模型跑一次）。
5. **真实大笔记**：max 455 KB、p99 69 KB；1 MB/5 MB 笔记的编辑器、查找、预览数字来自 B3/B4 的合成数据，需在真实 p99/max 上复核。
6. **AI 历史很大时的 `flush_ai_chat`/`save_ai_chats`**：B4 已测 4 MB 历史 10.9 ms；本 lane 只确认了克隆路径，未测真实用户的 `.runenote/ai-chats.json` 体量。
7. **macOS/Windows**：`scan_signature`、路径 `replace('\\', "/")`、`is_file` 等在主平台之外的行为未验证（B8）。
8. **本 lane 没有动态测量**：所有量化都是从代码结构 + 其它 lane 的实测推出来的；Phase 2 修复后应以 B1/B2/B3/B4/B5 的同一基准复跑验收。

## 6. 与其它 lane 的关系（避免重复）

- 已由 B1 报告、这里不复述：启动时 scan 后又 `scan_signature` 的重复遍历；GUI 启动地板；CLI 启动成本。
- 已由 B2 报告、这里不复述：`invalidate_links` 不取消线程；`ensure_links` 同步兜底；链接面板每帧 11-12 ms；AC 节点 366k 的内存；建图时正文两次复制；`request_links_build` 克隆 NoteMeta。本文件只补充 B2 没给到的代码细节（P2-14）。
- 已由 B4 报告、这里不复述：流式 delta 的 O(n²) 克隆与锁竞争；AI 消息每帧 Markdown 重建；`flush_ai_chat` 全量重写；vision 在 UI 线程构建请求体；diff LCS 上限。本文件补充的是同一条路径上 B4 没展开的复制点（P2-3/P2-10/P2-11/P2-12）和 SSE 双解析（P2-13）。
- B5 的侧栏过滤/布局/设置数字在这里被当作 P1-12/P2-2 的实测依据。
