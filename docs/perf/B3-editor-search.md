# Phase1 性能测试报告：B3-editor-search（搜索 / 编辑器 / 预览 / 保存）

> Lane `B3-editor-search`，2026-12-21。基线 v0.4.2（`HEAD=79e9230`，代码基线 `38fec09`）。
> 本文件为**实测重写**：所有数字都来自真实运行的 `B3MEASURE` 输出，没有模拟、估算或补写的命令；
> 测不了的项在 §8 写明未测与原因。
> 红线遵守：只在临时副本 `/tmp/perf-b3-repo` 里注入探针并编译，主工作树 `src/` 未改；
> 真实库 `~/notes/Obsidian` 只读；写入测试全部在 `cp -a` 复制出的 `/tmp/perf-b3-vault`（非硬链接）；
> app dir 为 `/tmp/perf-b3-app`；未 commit / push；未联网调用付费模型。
> 产物：本文件 + `scripts/perf/B3-probe.{rs,sh}`。

## 结果摘要

- **搜索（8126 篇 / 88.0 MB 正文）**：标题模糊搜索 **26–66 ms/次**；正文搜索在命中 100 条上限时
  提前结束（**7–18 ms**），但稀有词/无命中必须扫完全库：**0.89–1.06 s**（纯函数，低负载测量），
  `body_cache` 热路径同一量级；冷缓存首次填充 + 搜索 **1.24 s**（load≈4）到 **1.91 s**（load≈15）。
  **正文搜索没有索引，每次都是全库线性扫描**，这是本 lane 最大的性能问题（P1-1）。
- **编辑器/标签**：打开 455 KB 真实最大笔记 **3.1 ms**，打开 100 篇 **1.5 ms/篇**，100 标签切换
  **1.45 ms/次**，关闭干净的非活动标签 **0.003 ms/次**；打开生成的 1 MB / 5 MB 笔记 **6.6 / 35.3 ms**。
- **预览**：普通笔记 headless 帧 **12–13 ms**；455 KB 笔记 **12–15 ms**；1 MB **38–44 ms**；
  5 MB **60–70 ms**（其中仅 `preview_source_hash` 对完整草稿做哈希就占 **12.1 ms/帧**）。
  从预览切回编辑 455 KB 笔记的一帧高达 **799 ms**（P1-2）。
- **编辑/保存**：1 MB 笔记单字符插入 **0.135 ms**、每次 poll 全量草稿克隆 **0.12 ms**、保存 **4.3 ms**；
  5 MB 笔记分别为 **0.73 / 0.52 / 18.8 ms**；粘贴图片并保存 1 MB / 5 MB 笔记 **8.9 / 33.0 ms**。
- **问题分级**：**P0：无**；P1 3 项（正文搜索全库扫描、大笔记编辑帧 800 ms、5 MB 预览帧 70 ms），
  其余 P2 见 §7。

## 1. 环境

| 项 | 值 |
|---|---|
| 主机 | `omarchy`，Omarchy Linux，kernel `7.2.15-1-omarchy` x86_64 |
| CPU / 内存 | Intel Xeon E5-2698B v3 @ 2.00 GHz，8 核 / 11 GiB |
| GPU | 未使用；所有 UI 测量都是 headless **CPU 软件渲染** |
| 构建 | `release`（用户实际运行档），rustc/cargo **1.99.1** |
| 仓库 | `/home/solider245/AlmaProjects/runenote`，`HEAD=79e9230`（v0.4.2，代码 `38fec09` + docs） |
| 真实库 | `~/notes/Obsidian`：8126 个 `.md`、157 个目录；`.md` 共 90,303,355 B，去 frontmatter 后正文 **88,044,806 B** |
| 临时库 | `/tmp/perf-b3-vault`（`cp -a` 全量复制，8126 篇，非硬链接） |
| App dir | `/tmp/perf-b3-app` |
| 临时源码 | `/tmp/perf-b3-repo`（`git archive HEAD` + 注入探针） |
| Target | 复用 `/home/solider245/AlmaProjects/runenote/target`（`CARGO_TARGET_DIR`，只增加构建产物，不改 `src/`） |
| 负载 | 机器同时跑了其他 perf lane：`search-state` 最终表在 load≈4.2 时重跑，其他场景采样时 load 最高约 15（8 核）；绝对值受 CPU 争用影响，见 §8 |

## 2. 方法

1. `git archive HEAD | tar -x -C /tmp/perf-b3-repo`；
2. 把 `scripts/perf/B3-probe.rs` 放到 `src/perf_b3_tests.rs`，在 `main.rs` 的 `mod smoke_tests;`
   后加一行 `#[cfg(test)] mod perf_b3_tests;`；
3. `CARGO_TARGET_DIR=<repo>/target cargo test --offline --release --no-run`；
4. 每个场景单独一个进程：`cargo test --offline --release perf_b3_<name> -- --nocapture --test-threads=1`。

探针只调用 `pub` API：`search::filter_notes`、`search::search_body`、`AppState::refresh_search`、
`AppState::{open_note,switch_tab,close_tab,save_tab_if_dirty,save_active,set_mode,flush_editor_to_tab,
paste_image_bytes,quick_open_matches,persist_config}`、公开字段 `body_cache` / `preview_cache` /
`editor` / `search` / `tabs`，以及 headless `rune::Runtime` 的 `frame()`。

**统计口径**：每个采样阶段记录全部分钟值，`P50/P95/max` 用最近秩法
`idx = round((n-1) * q)`（n=5 时 P95 通常等于 max）。表中同时给出每次的值（括号内）。
n=100/200 的阶段只给 P50/P95/max 和 n，完整逐次值在原始输出里。

**冷/热口径**：

- 搜索「冷」= `body_cache` 为空（应用层冷），每次测量前 `clear()`；本机没有 root，不能
  `drop_caches`，所以 **OS 页缓存无法真正冷掉**，磁盘读取可能已被系统预热。
- 搜索「热」= 同进程、缓存已填满；每次查询仍会对 8126 个文件做一遍 `metadata` 校验。
- 预览「冷」= `PreviewCache` 清空后强制重建一帧（`Runtime::update` 标记脏，`frame()` 才会真正重跑视图）；
  「热」= 不改任何预览输入、只标记脏后重绘，命中 `PreviewCache`。
- 编辑器打开/切换「热」指 OS 页缓存已热的重复操作。

**RSS** 来自 `/proc/self/status` 的 `VmRSS` / `VmHWM`（每个测试进程结束时）。

## 3. 搜索

### 3.1 纯函数：真实库只读（8126 篇）

`vault::scan` **174.5 ms**，一次读完全部正文（去 frontmatter）**318.5 ms / 88,044,806 B，0 个错误**。
以下每行 5 次。

标题搜索 `search::filter_notes`：

| 关键词 | 命中 | P50 | P95 | max | 每次 (ms) |
|---|---:|---:|---:|---:|---|
| `项目` | 261 | 30.58 | 32.96 | 32.96 | 32.96, 30.58, 30.41, 30.45, 31.74 |
| `AI` | 4479 | 30.78 | 33.39 | 33.39 | 33.39, 30.78, 30.07, 30.89, 29.48 |
| `数据库` | 117 | 28.39 | 31.43 | 31.43 | 31.37, 31.43, 28.39, 27.81, 27.24 |
| `zzzznotfound` | 2 | 30.76 | 31.34 | 31.34 | 30.57, 30.76, 31.09, 30.64, 31.34 |
| 长无命中词（中文+英文 50+ 字符） | 0 | 66.11 | 81.63 | 81.63 | 81.63, 76.49, 63.28, 65.13, 66.11 |

> 标题搜索是**子序列模糊匹配**：`zzzznotfound` 仍能在 2 篇标题里按顺序找到这些字母；
> 只有超长查询才是真正的 0 命中。每次调用都要对 8126 个标题和路径分别 `to_lowercase`
> 并收集成 `Vec<char>`（`src/search.rs:14-26`），长查询更贵。

正文搜索 `search::search_body(max_hits=100)`：

| 关键词 | 命中 | P50 | P95 | max | 每次 (ms) |
|---|---:|---:|---:|---:|---|
| `项目` | 100（封顶） | 6.61 | 8.08 | 8.08 | 8.08, 6.87, 6.55, 6.52, 6.61 |
| `cache` | 100（封顶） | 16.92 | 18.21 | 18.21 | 16.66, 16.83, 16.92, 16.97, 18.21 |
| `紫水晶` | 2 | 892.95 | 1295.22 | 1295.22 | 994.13, 844.01, 1295.22, 892.95, 865.94 |
| `zzzznotfound` | 0 | 955.75 | 992.30 | 992.30 | 827.89, 955.75, 982.44, 942.88, 992.30 |
| 长无命中词 | 0 | 1060.17 | 1139.93 | 1139.93 | 1109.88, 994.48, 1033.44, 1139.93, 1060.17 |
| `数据库 备份`（AND） | 100（封顶） | 609.26 | 648.05 | 648.05 | 580.83, 609.26, 578.01, 648.05, 643.04 |

> 关键区别：常见词在 100 条上限处**提前结束**，所以只有几毫秒；稀有词/无命中/多词 AND
> 必须扫完 88 MB，**约 0.6–1.1 s**。每行都要 `line.to_lowercase()` 分配一个新 `String`
> （`src/search.rs:123`），这是扫描成本的主要来源。
> 另外，超过 1 MiB 的正文会被正文搜索直接跳过（`MAX_BODY_SEARCH_BYTES`，`src/search.rs:73-81`），
> 所以 5 MB 那种大笔记只能在标题搜索里找到，正文搜索永远看不到它。

进程 RSS **101,200 KB** / VmHWM 101,264 KB（88 MB 正文 + 8126 个 NoteMeta）。

### 3.2 走 `AppState` 的真实路径：`body_cache` 冷/热

`refresh_search()`（`src/state.rs:3125`）先 `ensure_body_cache()`，再用借用视图调用
`search_body`。临时库 8126 篇，app dir `/tmp/perf-b3-app`。

| 场景 | P50 | P95 | max | 每次 (ms) |
|---|---:|---:|---:|---|
| 冷缓存（每次前清空，无命中词） | 1235.01 | 1377.99 | 1377.99 | 1377.99, 1259.28, 1235.01, 1132.36, 1095.40 |
| 热 `项目` | 35.51 | 36.36 | 36.36 | 36.36, 36.36, 35.51, 34.29, 34.63 |
| 热 `cache` | 44.39 | 51.55 | 51.55 | 49.68, 51.55, 44.39, 40.91, 43.27 |
| 热 `紫水晶` | 959.11 | 1022.44 | 1022.44 | 941.08, 999.28, 1022.44, 900.40, 959.11 |
| 热 `zzzznotfound` | 919.19 | 971.38 | 971.38 | 919.19, 891.77, 907.31, 967.75, 971.38 |
| 热 长无命中词 | 1077.90 | 1174.48 | 1174.48 | 1174.48, 1077.90, 1056.80, 1114.41, 982.38 |
| 热 `数据库 备份` | 651.52 | 665.82 | 665.82 | 640.93, 651.52, 664.34, 665.82, 571.67 |
| 外部改动 1 篇后（无命中词） | 972.29 | 1018.35 | 1018.35 | 996.96, 940.65, 1018.35, 963.77, 972.29 |
| 保存 1 篇后（无命中词，cache=8125） | 974.60 | 1077.99 | 1077.99 | 1077.99, 930.73, 974.60, 974.62, 955.43 |

要点：

- **冷缓存 ~1.24 s**：读 8126 个文件、切 frontmatter、填 88 MB 缓存，再扫一遍搜索。
  本表是 load average ≈4 时重跑的结果；同一探针在其他 lane 满载（load ≈15）时 P50 是
  **1.91 s**（max 2.97 s），差异来自 CPU 争用，量级一致。
- **热缓存并不便宜**：稀有/无命中词仍要 ~0.92–1.08 s。纯函数同机测量是 0.96–1.06 s，
  说明主要成本是**全库正文扫描**；`ensure_body_cache` 的 8126 次 `metadata`
  也每次都在做（`src/state.rs:3233`），但相对扫描是小头。
- 一次外部改动或一次保存只会让**一篇**重新读盘，但下一次搜索依旧要扫全库，所以仍是 ~1.2 s。
- 进程 RSS **105,268 KB** / VmHWM 105,268 KB（≈88 MB body_cache + 元数据）。

### 3.3 快速打开（`quick_open_matches`）

| 查询 | 返回 | P50 | P95 | max | 每次 (ms) |
|---|---:|---:|---:|---:|---|
| `项目`（全库模糊 + clone 全部命中） | 261 | 31.33 | 36.89 | 36.89 | 31.33, 28.62, 36.89, 31.38, 25.99 |
| 空查询（建 8126 项 BTreeSet + 最近笔记） | 1 | 2.52 | 26.41 | 26.41 | 26.41, 2.52, 5.31, 1.72, 1.89 |

空查询首次 26 ms 是冷分配/缺页造成的离群值，后续 1.7–5.3 ms。

## 4. 编辑器 / 标签页

临时库副本，`AppState` 驱动，release。

| 场景 | n | P50 | P95 | max | 说明 |
|---|---:|---:|---:|---:|---|
| 打开真实最大笔记（455,192 B） | 5 | 3.11 | 5.62 | 5.62 | 每次值 5.62, 3.20, 3.10, 3.11, 3.09；打开后关闭 |
| 打开 100 篇笔记 | 100 | 1.52 | 1.92 | 2.51 | 每篇新建 Tab + TextEdit |
| 在 100 个标签间切换（5 轮） | 500 | 1.45 | 1.75 | 2.85 | 含 `load_editor_for_active` + `remember_last_note` |
| 关闭 100 个干净的非活动标签 | 100 | 0.003 | 0.003 | 0.008 | 活动笔记不变，无保存、无配置写入 |
| `persist_config` 单次 | 5 | 0.042 | 0.108 | 0.108 | 每次 open/switch 都可能触发 |
| 打开生成的 1 MB 笔记 | 5 | 6.57 | 8.20 | 8.20 | 8.20, 6.33, 6.52, 6.90, 6.57 |
| 打开生成的 5 MB 笔记 | 5 | 35.27 | 35.63 | 35.63 | 33.25, 35.59, 35.25, 35.27, 35.63 |

进程 RSS **19,492 KB** / VmHWM 34,532 KB（未加载 body_cache / 链接图）。

说明：打开成本随正文线性增长（`open_note` 读整篇 + `split_frontmatter` + `Tab::new` 统计词/字 +
`TextEdit::new`，`src/state.rs:3412-3440`、`1426-1470`）。切换 100 个小笔记 1.45 ms/次很轻；
若标签里是 5 MB 笔记，切换时同样会整篇复制（未单独测量，见 §8）。

## 5. 预览（headless 帧，软件渲染）

`Runtime::new(state, view, (1280×800), Env::new(true, 1.0))`；每次测量前用
`Runtime::update` 标记脏，保证 `frame()` 真正重跑视图。**这是整窗 headless 软件渲染的一帧，
不是 GPU GUI 帧**，也不含真实显示器合成。

| 场景 | P50 | P95 | max | 说明 |
|---|---:|---:|---:|---|
| 普通笔记（15.9 KB）预览 miss | 13.28 | 16.46 | 16.46 | 基线整窗一帧 |
| 普通笔记预览 hit | 11.78 | 12.75 | 12.75 | |
| 真实最大笔记（455 KB）预览 miss | 13.45 | 13.76 | 13.76 | 预览只取前 200 KB |
| 真实最大笔记预览 hit | 12.41 | 12.93 | 12.93 | |
| 1 MB 笔记预览 miss | 44.36 | 46.00 | 46.00 | 45.48, 46.00, 43.96, 44.36, 43.04 |
| 1 MB 笔记预览 hit | 38.38 | 39.14 | 39.14 | 39.14, 38.38, 36.65, 36.83, 38.84 |
| 5 MB 笔记预览 miss | 60.39 | 62.52 | 62.52 | 58.04, 57.24, 60.39, 62.52, 62.09 |
| 5 MB 笔记预览 hit | 70.33 | 80.13 | 80.13 | 62.89, 60.85, 70.33, 73.13, 80.13 |
| 切到编辑模式（455 KB）一帧 | **799.49** | 854.42 | 854.42 | 799.49, 775.97, 854.42, 807.42, 795.72 |
| 切回预览模式一帧（缓存命中） | 21.96 | 23.77 | 23.77 | 21.31, 22.85, 23.77, 18.93, 21.96 |
| `preview_source_hash` 455 KB | 1.17 | 1.64 | 1.64 | 每帧都会算 |
| `preview_source_hash` 1 MB | 2.19 | 3.16 | 3.16 | |
| `preview_source_hash` 5 MB | 12.13 | 13.88 | 13.88 | 13.88, 12.13, 13.05, 11.00, 10.97 |

`preview_cache` 计数：hits=30，misses=30（本测试内 60 次真实查询）。

要点：

- 预览源码上限是 200 KB（`PREVIEW_MAX_BYTES`，`src/view/editor.rs:16`、`47-60`），
  所以 455 KB 笔记的 miss 帧与普通笔记差不多；但 **cache key 对完整 `tab.draft` 做哈希**
  （`src/view/editor.rs:114-126` → `src/state.rs:2146-2152`），1 MB/5 MB 笔记即使命中缓存，
  每帧仍要付 2.2 / 12.1 ms 的哈希，实测 hit 帧 38 / 70 ms。
- **切到编辑模式是最贵的一帧**：455 KB 笔记 799 ms（TextArea 布局/绘制 455 KB 文本，
  `src/view/editor.rs:305-330`）。这是 CPU 软件渲染下的数字，但布局本身在 UI 线程。
- 5 MB 的 hit（70 ms）比 miss（60 ms）还高是运行顺序/缓存噪声，报告保留原始值，不强行解释。

## 6. 编辑 / 保存 / 粘贴

| 场景 | n | P50 | P95 | max | 说明 |
|---|---:|---:|---:|---:|---|
| 普通笔记 单字符插入（末尾） | 200 | 0.003 | 0.004 | 0.056 | `TextEdit::insert` |
| 普通笔记 插入后 flush | 200 | 0.001 | 0.001 | 0.031 | 整段草稿克隆 |
| 1 MB 笔记 单字符插入 | 100 | 0.135 | 0.165 | 0.306 | 随正文增长 |
| 1 MB 笔记 插入后 flush | 100 | 0.123 | 0.159 | 0.770 | 每次 poll 克隆 1 MB |
| 1 MB `save_tab_if_dirty` | 5 | 4.26 | 4.80 | 4.80 | 4.39, 4.80, 4.18, 4.26, 3.97 |
| 1 MB `save_active` | 5 | 4.15 | 4.33 | 4.33 | flush + save |
| 1 MB 粘贴 192 KB 文本 | 5 | 0.31 | 0.48 | 0.48 | `TextEdit::insert` |
| 1 MB 粘贴图片（真实 API） | 5 | 8.86 | 11.02 | 11.02 | 写 assets + 保存整篇 |
| 5 MB 笔记 单字符插入 | 30 | 0.728 | 0.945 | 1.763 | |
| 5 MB 笔记 插入后 flush | 30 | 0.519 | 0.581 | 0.612 | 每次 poll 克隆 5 MB |
| 5 MB `save_tab_if_dirty` | 5 | 18.79 | 19.27 | 19.27 | 19.13, 18.46, 18.23, 18.79, 19.27 |
| 5 MB `save_active` | 5 | 19.47 | 19.62 | 19.62 | |
| 5 MB 粘贴 192 KB 文本 | 5 | 1.08 | 5.01 | 5.01 | |
| 5 MB 粘贴图片（真实 API） | 5 | 32.95 | 38.28 | 38.28 | 写 assets + 保存整篇 |

进程 RSS **54,672 KB** / VmHWM 57,112 KB。

**Autosave**：真实逻辑在 `src/app.rs:434-446`：编辑后 `last_edit_time` 记时，2 s 防抖，
到期调用 `save_tab_if_dirty(active)`。本测试没有构造 `Tx` 去驱动 `app::poll` 的定时器
（见 §8），而是直接测了它最终执行的保存动作（上表 `save_tab_if_dirty` / `save_active`）。

## 7. 问题分级

**P0：无**。没有崩溃、死锁或无限期卡死；最坏的单次阻塞是搜索的全库扫描（约 1–3 s，
有上限、可恢复）和大笔记编辑帧（455 KB 约 0.8 s）。

| 级别 | 问题 | 证据（实测） | 代码位置 | 建议 |
|---|---|---|---|---|
| **P1-1** | 正文搜索每次都全库线性扫描；每行还分配一个 lowercase String | 稀有/无命中 0.89–1.06 s（纯函数）；热缓存 0.9–1.9 s；冷缓存 1.2–1.9 s | `src/search.rs:94-131`（`123` 为逐行 `to_lowercase`）；触发链 `src/state.rs:3125-3139`、`src/app.rs:448-455` | 建 lowercase 正文索引/倒排或 trigram；至少先做 ASCII 快速路径、避免逐行分配；搜索移到后台线程 |
| **P1-2** | 455 KB 笔记切到编辑模式一帧 799 ms | `switch-to-edit-frame` P50 799 ms | `src/view/editor.rs:305-330`（每帧 `TextArea::new(&s.editor)` + 全量布局） | 大文本虚拟化/分页、限制可见行、避免每帧重建 TextArea |
| **P1-3** | 预览 cache key 每帧哈希完整草稿；5 MB 笔记 hit 帧 70 ms | hash 5 MB = 12.1 ms/帧；hit 帧 38 ms（1 MB）/70 ms（5 MB）| `src/view/editor.rs:114-126`；`src/state.rs:2146-2152` | 只对实际参与预览的 ≤200 KB 源码做哈希；或缓存哈希、编辑时增量更新 |
| **P2-1** | `ensure_body_cache` 每次正文搜索都 `metadata` 全部 8126 个文件 | 热搜索仍 ~1 s，其中含全量 stat（`src/state.rs:3233`） | `src/state.rs:3225-3259` | 用扫描已有的 mtime/size（`NoteMeta.mtime`）或 watcher 失效，避免每次全量 stat |
| **P2-2** | `body_cache` 常驻 ~88 MB 正文 | 搜索进程 RSS 105 MB | `src/state.rs:2480`、`3225-3259` | 已有上限/清理规则；若要降内存可存压缩/共享 `Arc<str>` |
| **P2-3** | 标题搜索/快速打开全库扫描，每个标题和路径都 lowercase 成 `Vec<char>`，并排序全部命中 | 26–66 ms/次；`AI` 命中 4479 条 | `src/search.rs:14-68`；`src/state.rs:3468-3486`（再 clone 全部命中） | 预计算 lowercase 标题；按分数取 top-k 而不是全排序；`Arc<[NoteMeta]>` 避免 clone |
| **P2-4** | 编辑时每次 poll 把完整 editor 文本克隆进 tab draft | 1 MB 0.12 ms / 5 MB 0.52 ms 每次 poll | `src/app.rs:417-427`；`src/state.rs:3273-3281` | 只在保存/切换时同步，或用 `Arc<str>`/增量 diff |
| **P2-5** | `TextEdit::insert` 单字符成本随文档线性增长 | 1 MB 0.135 ms；5 MB 0.728 ms（末尾插入） | 依赖 `rune-edit`（仓库外） | 关注上游；本地可减少每次插入后的 flush/渲染 |
| **P2-6** | 保存 5 MB 笔记 18.8 ms（原子写 + 重新统计词/字 + 失效缓存） | `5mb-save-tab-if-dirty` P50 18.79 ms | `src/state.rs:3646-3682`；`1469-1473` | 大文件延迟统计/后台写；autosave 2 s 内可能叠加 |
| **P2-7** | 打开/切换标签整篇复制并统计词/字 | 打开 5 MB 35 ms；打开 455 KB 3.1 ms | `src/state.rs:3412-3440`、`3360-3385`、`1426-1470` | 延迟计数；大文件用 mmap/共享缓冲 |
| **P2-8** | 每次打开/切换都 `persist_config` 写 config.json | 单次 0.042 ms（P95 0.108） | `src/state.rs:3506-3531`（`remember_last_note`→`2873`） | 去抖或退出时统一写 |
| **P2-9** | 每次打开/切换都重建 8126 项 `BTreeSet` 做最近笔记校验 | 切换总成本 1.45 ms/次 | `src/state.rs:3452-3466` | 用 `HashSet` 或在 vault 变更时维护 |
| **P2-10** | 预览缓存容量只有 8 | `src/state.rs:2176`；切第 9 篇就淘汰 | `src/state.rs:2167-2240` | 按内存预算调容量或保留最近 N 篇 |
| **P2-11** | 粘贴图片要写 asset 并整篇保存 | 1 MB 8.9 ms；5 MB 33.0 ms | `src/state.rs:3779-3860` | 图片 asset 写盘与笔记保存解耦 |

## 8. 未测 / 限制

1. **不是 GUI 帧测量**：所有「帧」都是 headless `Runtime` + CPU 软件渲染，没有 GPU、没有窗口合成、
   没有真实输入法/事件循环。不能据此声称真实显示器上的 FPS。
2. **无法真正冷盘**：没有 root，不能丢 OS 页缓存；「冷」只是应用层缓存冷。真实冷盘会更慢。
3. **只测了 release**，没有 debug；只测了 omarchy 这一台机器，没有 macmini/P16 对比。
4. **机器是共享的**：采样期间其他 perf lane 在跑（load average 最高约 15 / 8 核；
   搜索最终表在 load≈4.2 时重跑），绝对值会被放大；同一探针在不同负载下可差 2–3 倍
   （search-state 冷缓存 P50：1.24 s → 1.91 s）。量级和相对结论稳定，精确值不可跨轮比较。
5. **未单独测 5 MB 标签之间的切换/关闭**：100 标签测试用的是前 100 篇真实小笔记；
   5 MB 的切换成本只能从「打开 5 MB 35 ms」间接推断。
6. **autosave 定时器未驱动**：`app::poll` 需要 `Tx`，探针没有构造；只测了它最终调用的保存动作。
7. **OS 剪贴板粘贴未测**：文本粘贴用 `TextEdit::insert(192 KB)` 作为等价代理；
   图片粘贴走的是真实 `paste_image_bytes` API。
8. **AI / vision / 链接面板 / 布局**不在本 lane 范围（分别属于 B4/B2/B5）。
9. **5 MB 笔记是生成的**，真实库最大只有 455 KB；生成内容重复度高，Markdown 解析可能比真实复杂笔记便宜。
10. **未运行 `scripts/bench-vault.py`**：本 lane 用真实 8126 篇库 + 自有探针满足了同一测量目标，
    没有再生成 8000 篇合成库。
11. 每个场景只在一个进程里跑一遍；P95 基于 n=5 时等于 max，不是真正的尾延迟分布。

## 9. 复现

```bash
# 全部场景（release，约 3–5 分钟 + 首次编译）
scripts/perf/B3-probe.sh release all

# 单个场景：build | search-pure | search-state | editor-tabs | preview | edit-save
scripts/perf/B3-probe.sh release search-pure
scripts/perf/B3-probe.sh release search-state
scripts/perf/B3-probe.sh release editor-tabs
scripts/perf/B3-probe.sh release preview
scripts/perf/B3-probe.sh release edit-save

# 环境覆盖：VAULT=真实库 WORK=临时源码 TARGET=cargo target
VAULT=$HOME/notes/Obsidian scripts/perf/B3-probe.sh release search-pure

# 清理
rm -rf /tmp/perf-b3-repo /tmp/perf-b3-vault /tmp/perf-b3-app
```

脚本行为：`git archive HEAD` 到 `/tmp/perf-b3-repo`（已存在则复用），注入
`src/perf_b3_tests.rs` 与 `#[cfg(test)] mod perf_b3_tests;`，使用
`CARGO_TARGET_DIR`（默认复用仓库 `target`），每个写场景前重新 `cp -a` 真实库到
`/tmp/perf-b3-vault`，app dir 固定 `/tmp/perf-b3-app`。主工作树 `src/` 永远不动。
