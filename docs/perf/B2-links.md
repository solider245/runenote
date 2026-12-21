# Phase1 性能测试报告：B2-links（链接图）

> Lane `B2-links`，2026-12-21。基线 v0.4.2（代码 `38fec09`；`79e9230` 之后只加了 docs）。
> 红线遵守：只在临时副本 `/tmp/perf-b2-repo` 里加探针并编译，主工作树 `src/` 未改；
> 真实库只读（前后指纹一致），app dir 全在 `/tmp/perf-b2-*`；未 commit / push。
> 产物：本文件 + `scripts/perf/B2-links-probe.{rs,sh}`。

## 结果摘要

- **v0.4.2 的后台构建是有效的**：8126 篇 / 90.3 MB 正文，release 建图 **4.04 s**
  （P50，3 次），debug 37.9 s；`request_links_build` 在 UI 线程只花 **2.5 ms**
  （debug 3.7 ms），不再同步建图。
- 读盘（暖页缓存）release **0.31 s**，冷进程首次读 **4.4 s**；建图本身占完整链路的 ~95%。
- **主要风险不在「首次建图卡 UI」，而在三个周边路径**：
  1. **P1 重复后台构建**：`invalidate_links()` 只丢句柄、不取消线程。保存一次再请求，
     同一份库会被建两遍：release CPU **8.88 s vs 单次 4.30 s（2.06×）**。
  2. **P1 同步兜底**：`current_links` / `related_notes_current` 内部调 `ensure_links`。
     图一失效，它们会在 UI 线程同步建图：实测首次调用 **4.20 s**（release）/ 38 s（debug）。
     目前没有生产 UI 调用者，属潜在陷阱。
  3. **P2 链接面板每帧 ~11–12 ms**（release，headless 软件渲染）：AI 页签 ~1.0 ms，
     大纲 ~1.4 ms。图数据组装本身只有 ~0.05 ms，耗时在 widget/布局/渲染。
- **内存**：90 MB 正文 + 链接图进程 RSS 149 MB / VmHWM 175 MB（release）；
  其中链接图约 45–50 MB，**366,277 个 Aho–Corasick 节点是最大头**。
  带 `body_cache` 的完整会话 HWM 约 500–630 MB。
- 真实库链接很稀疏：124 条出链（14 条解析成功、110 条目标缺失）、13 条反链、
  2814 条未链接提及（**40 篇达到 50 条上限**）、0 个别名、82 个重名标题。
  所以本库的建图成本几乎全在「提及扫描」，而不是链接解析。

## 1. 环境与方法

| 项 | 值 |
|---|---|
| 主机 | `omarchy`，Linux 7.2.15-1-omarchy x86_64 |
| CPU / 内存 | Intel Xeon E5-2698B v3 @ 2.00 GHz，8 核 / 11 GiB |
| GPU | 无（无 Vulkan），UI 测量均为 CPU 软件渲染 |
| 仓库 | `/home/solider245/AlmaProjects/runenote`，代码基线 `38fec09`（v0.4.2） |
| 真实库 | `~/notes/Obsidian`：8126 个 `.md`，157 个目录，正文 **90,303,355 B**，全库 **96,678,611 B** |
| 库指纹（前后） | `45d767d9fdc2bea9 / 8413 entries / 96678611 B` → 跑完不变（debug、release 各验证一次） |

**探针**：`git archive HEAD` 到 `/tmp/perf-b2-repo`，加入
`src/perf_b2_tests.rs`（即 `scripts/perf/B2-links-probe.rs`）和
`#[cfg(test)] mod perf_b2_tests;`，`CARGO_TARGET_DIR` 指到工作树外的
`~/AlmaProjects/perf-b2-target`。主工作树没有改动。

**两种构建**：`debug`（与 `docs/QA-REAL-v0.4.0` 的既有口径一致）和 `release`
（用户实际运行的优化档）。两者同一份源码。

**冷/热口径（限制）**：本机无 root，不能 `drop_caches`，所以
「冷」= 新进程里的第一次读取（OS 页缓存可能已被系统其他活动预热），
「热」= 同进程重复读取。表中同时给出每次运行值，差异可自行判断。

**统计**：每个采样阶段 3 次（内存类单次），P50/P95/max；n=3 时 P95≈max。
每行 `B2MEASURE ...` 都在原始日志里，命令见 §7。

## 2. 真实 8126 篇库：完整链路

### 2.1 总表（毫秒）

| 阶段 | debug P50 / P95 / max | release P50 / P95 / max |
|---|---:|---:|
| `vault::scan`（8126 篇） | 107.0 / 113.6 / 113.6 | 51.9 / 53.6 / 53.6 |
| 全库读盘（新进程首次） | 3866.5 | 4444.8（另一次暖缓存 305.3） |
| 全库读盘（暖缓存） | 378.9 / 3866.5 | 305.3 / 333.2 |
| `LinkGraph::build`（纯逻辑，90.3 MB） | **37914.0** / 46164.9 / 46164.9 | **4043.2** / 4283.8 / 4283.8 |
| `LinkGraph::build`（无正文，仅索引/trie） | 984.6 | 251.1 |
| `parse_aliases` 全库 | 147.9 | 30.6 |
| `split_frontmatter` 全库（复制 90.3 MB） | 38.5 | 19.0–21.1 |
| `request_links_build` 返回（UI 线程） | 3.7 / 6.1 / 6.1 | 2.5 / 2.7 / 2.7 |
| 请求 → poll 收到结果 | 38143.8 / 51687.6 | 4231.2 / 4541.7 |
| worker 自报 `link_graph_ms` | 38143 / 51686 | 4230 / 4540 |
| `ensure_links`（同步兜底） | 38050.9 / 36853.8（2 次） | 4250.7 / 4083.4（2 次） |
| `links_for_current`（25 篇采样） | 0.015 / 0.038 / 0.066 | 0.003 / 0.013 / 0.055 |
| `keyword_related`（25 篇采样） | 1.045 / 1.325 / 2.279 | 0.040 / 0.073 / 0.086 |
| `related_for_current`（25 篇采样） | 1.072 / 1.176 / 1.712 | 0.041 / 0.074 / 0.083 |
| `related_notes_current`（5 篇） | 1.22 / 3.06 | 0.056 / **4195.0**（首次调用，见 §3.2） |

要点：

- 完整链路 = 读盘 + 建图 + 线程/poll 开销。release 4231 ms 中建图 4043 ms、
  读盘暖缓存 ~0.3 s；**建图占 ~95%**。
- debug 比 release 慢约 9–10 倍（37.9 s vs 4.04 s），符合未优化构建的预期；
  报告里所有绝对 UI 数字都要带这个折扣看。
- `request_links_build` 的 UI 线程成本 = 克隆 8126 个 `NoteMeta` + 起线程，
  release 2.5 ms、debug 3.7 ms，可接受（克隆本身见 §5 P2-5）。
- 轮询次数：我们以 1 ms 间隔 poll，一次构建约 3800–4070 次；真实 `app::poll`
  是 200 ms 唤醒，约 20 次，不构成负担。

### 2.2 建图时间去哪了（release）

| 分解 | release | debug |
|---|---:|---:|
| 仅索引/trie（无正文） | 0.25 s | 0.98 s |
| Aho 自动机逐行扫描（标题改成永不匹配，仍走完全部行） | 1.72 s（含 0.25 s 基础） | 19.66 s（含 0.98 s） |
| 匹配记账 / 边界检查 / 去重 / snippet / 入队 | ≈ 2.3 s（4.06 − 1.72） | ≈ 17.7 s（37.4 − 19.7） |

说明：`no_match` 变体的自动机更小（8k 个唯一标题 vs 真实 366k 前缀节点），
所以只能作**方向性**分解：自动机扫描与匹配记账大致各占一半，二者都随正文总量线性增长。
真实库只有 124 条显式链接，链接解析在总时间里可忽略。

### 2.3 内存（RSS / VmHWM，KB→MB）

| 进程 / 场景 | RSS | VmHWM |
|---|---:|---:|
| release pipeline（3×后台构建 + 2×ensure + 查询，干净版） | 479 MB | 505 MB |
| release pipeline（带额外保活的 clone/图） | 569 MB | 594 MB |
| release structure（90 MB 正文 + 图，无 body_cache） | 149 MB | 175 MB |
| release frame（Runtime + 图 + UI） | 236 MB | 256 MB |
| debug pipeline（干净版） | 513 MB | 538 MB |
| debug structure | 179 MB | 204 MB |

进程启动时 RSS 约 10–30 MB。`body_cache` 一项就是 ~90 MB 正文 + 8126 个 HashMap 条目；
链接图约 45–50 MB（推导见 §4）。分配器不归还内存，所以「掉图后 RSS」不代表图还活着。

## 3. 小库同步 / 大库后台 / 保存后失效 / 面板渲染

### 3.1 分支边界（`notes.len() <= 64` 同步，否则后台）

| 库规模 | debug 请求返回 / 立即有图 / poll 完成 | release 请求返回 / 立即有图 / poll 完成 |
|---|---|---:|
| 5 篇（fixtures） | 1.64 ms / 是 / — | 0.43 ms / 是 / — |
| 64 篇 | **7.60 ms** / 是 / — | **1.40 ms** / 是 / — |
| 65 篇 | **0.34 ms** / 否 / 10.3 ms | **0.19 ms** / 否 / 3.4 ms |
| 80 篇 | 0.32 ms / 否 / 10.2 ms | 0.14 ms / 否 / 3.5 ms |

边界行为与文档一致：64 篇同步（UI 线程内完成），65 篇起后台。
64 篇时 1.4–7.6 ms 的同步成本可接受；若单篇正文很大，同步分支的上限只是篇数、不是字节数。

### 3.2 保存后失效 → 旧图保留 → 后台刷新

release（8126 篇）实测：

- `invalidate_links()` 后：`link_graph` 仍是 `Some`，`links_stale()=true`（面板显示「待更新」，不空白）。
- `request_links_refresh()`：**2.2 ms** 返回，`old_graph_visible_while_building=true`，后台重建 **4.38 s** 后 poll 收口。
- 小库（5 篇）：失效/刷新 0.15 ms；模拟保存后 `stale=true`、旧图保留，刷新 0.20 ms。

**注意（P2-6，UX）**：保存后没有任何自动重建。面板若一直开着，会停在「待更新」，
必须用户点「刷新」（或重新挂载页签）才触发后台重建。这是产品选择，但用户可能以为会自动更新。

**同步兜底（P1-2）**：`related_notes_current` / `current_links` 内部先 `ensure_links()`。
在「刚失效」状态下调用一次，实测 release **4.20 s**、debug 约 38 s 都发生在调用线程（UI 线程）。
上面总表里的 `related_notes_current max=4195 ms` 就是这个首次调用，不是噪声。
目前只有测试调用它们，生产 UI 走的是 `links_panel` 的只读路径，所以是**潜在**问题，不是现网卡顿。

### 3.3 重复后台构建（P1）

`invalidate_links()`（state.rs:6877）只是 `link_task=None; link_building=false`，
已经跑起来的 worker 继续持着自己的 `Arc` 建图。紧接着再 `request_links_build()` 会起第二个线程：

| 场景 | release wall / CPU | debug wall / CPU |
|---|---:|---:|
| 单次后台构建 | 4280.6 ms / **4300 ms** | 44144.2 ms / **40860 ms** |
| 构建 20 ms 后 invalidate + 再请求 | 4972.8 ms / **8880 ms（2.06×）** | 45801.3 ms / **73170 ms（1.79×）** |

wall 时间因为 8 核并行几乎不变，但 CPU 与峰值内存翻倍。真实触发条件很常见：
后台建图期间用户保存一次笔记（保存会 `invalidate_links`）。连续保存 N 次就有 N 个孤儿构建。

### 3.4 链接面板渲染（headless 软件渲染，无 GPU）

release：

| 场景 | P50 / P95 / max |
|---|---:|
| 基线 AI 页签（启动笔记） | 0.029 / 0.044 / 0.044 ms |
| 首次打开链接页签（挂载 + 启动后台构建） | **44.2 ms**（单次） |
| 建图中第二帧（只有占位文案） | 13.1 ms（单次） |
| 四段完整面板 | 11.95 / 14.76 / 14.76 ms |
| 提及最多的笔记（50 条） | 13.47 / 14.92 / 14.92 ms |
| 安静笔记（0 提及 / 0 反链） | 13.50 / 13.94 / 13.94 ms |
| 同一笔记轮流切页签（3 轮） | AI 1.0–1.07；大纲 1.40–1.42；链接 **11.43–12.16** |
| 3 篇小库（3 轮） | AI 0.08；大纲 0.87–0.97；链接 **2.16–2.35** |

debug（同口径）：首次打开 **518 ms**；建图中第二帧 260 ms；完整面板 283 ms；
提及最多 364–392 ms；同一笔记 3 轮 AI 200–220、大纲 181–192、链接 268–334；
小库链接 52–56 ms（AI 0.84、大纲 37–45）。

结论：链接页签比 AI 页签贵一个量级，release 约 **11–12 ms/帧**，已接近 60 fps 的
16.6 ms 预算（且这里是软件渲染）。数据组装（`links_for_current` + `keyword_related` +
`related_for_current`）release 只有 ~0.05 ms，debug ~1.1 ms，**不是主因**；
主因是面板 widget/滚动容器/布局。首次打开还有一次 ~44 ms（release）的挂载尖峰。

## 4. 全库链接图结构与上限（真实 8126 篇）

原始行（release 与 debug 结构一致，数值来自 `B2STRUCT`）：

```
notes=8126 bodies=8126 body_bytes=90303355 read_errors=0
outgoing=124 resolved=14 missing=110
backlinks=13 backlinks_max=1 backlinks_at_cap=0
mentions=2814 mentions_max=50 mentions_at_cap=40
aliases=0 notes_with_aliases=0 duplicate_titles=82
name_chars=421881 trie_prefix_nodes=366276 structural_bytes_est=2902903
```

解释与内存估算（估算，不是实测）：

- **名称/trie**：8126 个标题（本库无别名），去重后共 421,881 个字符、
  **366,276 个唯一前缀 + 根 = 366,277 个节点**（节点与前缀一一对应）。
  每节点 `CharMap`（≈88 B）+ 每条边表项（≈18 B）≈ **40 MB**；这是图内存的大头。
- `notes` 克隆、`by_rel` / `by_title`、每篇的 `aliases`/`outgoing`/`backlinks`/`mentions`
  Vec 头、以及已存条目（`structural_bytes_est` ≈ 2.9 MB，只算每篇结果条目，不含 trie/映射）
  合计约 5–10 MB。
- 因此整图约 **45–50 MB**，与「结构进程 RSS 149 MB − 90 MB 正文」吻合。
- **上限行为**：`MAX_MENTIONS=50`（每篇目标），40 篇已顶满，所以 2814 是**下限**，
  真实匹配数更多；`MAX_BACKLINKS=200` 本库最多 1 条，未触发；`MAX_RELATED=10` 由 UI 截断。
  上限只限制保存，不减少扫描成本（匹配仍然全部计算）。
- **数据质量观察**：124 条出链里 110 条（89%）目标不存在（UI 标「未找到」且不自动建笔记，符合设计）；
  82 个重名标题在 `by_title` 里只保留第一个，`[[同名]]` 只会解析到其中一篇。

## 5. 问题分级与证据

**P0：无**（没有崩溃、死锁或必现的 UI 冻结）。

| 级别 | 问题 | 证据 | 建议 |
|---|---|---|---|
| **P1-1** | `invalidate_links` 不取消运行中的构建，保存会叠加孤儿 worker | CPU 2.06×（release 8880 vs 4300 ms）；内存里同时存在多份正文+图 | generation/取消标志；poll 只认最新一代 |
| **P1-2** | `current_links` / `related_notes_current` 在 UI 线程同步 `ensure_links` | 失效后首次调用 release 4195 ms，debug ~38 s | 改为 `request_links_build` + 返回旧图/占位；或只在后台调用 |
| **P2-1** | 链接面板每帧 11–12 ms（release，软件渲染），首次打开 44 ms | §3.4；数据组装仅 0.05 ms | 面板行虚拟化/缓存 El 或减少每帧重建 |
| **P2-2** | 8k 库链接内存 ~45–50 MB，其中 trie ~40 MB；完整会话 HWM 500–630 MB | §2.3、§4 | 若需降内存：trie 压缩（DAWG/双数组）、只对标题建自动机 |
| **P2-3** | 保存后刷新重新读盘 8126 个文件，不复用 `body_cache`（worker 直接 `vault::read_note`） | worker 4.23 s vs 纯建图 4.04 s（暖缓存）；冷盘读 4.4 s 会更明显 | worker 接收 body_cache 快照或增量失效集合 |
| **P2-4** | `split_frontmatter` 返回 owned String，建图时每篇正文被完整复制两次（别名解析 + 主循环），共 ~180 MB | 单次全库复制 release 19–21 ms；峰值内存相应增加 | 增加借用的 `frontmatter_len()` / `split_frontmatter_ref` |
| **P2-5** | `request_links_build` 在 UI 线程克隆全部 `NoteMeta` | release 2.4–3.2 ms（克隆部分） | 用 `Arc<[NoteMeta]>` 共享 |
| **P2-6** | 保存后面板停在「待更新」，不自动重建 | §3.2 | 失效后自动 `request_links_build`（去抖） |
| **P2-7** | 每帧 `keyword_related` 扫全库出链（O(N×outgoing)） | release 40 µs、debug 1 ms；当前可忽略 | 若出链变多再建邻接索引 |
| **P2-8** | 40 篇顶满提及上限、82 个重名标题、110 个缺失链接目标 | §4 | 产品/数据问题，非性能 |

## 6. 未测 / 限制

1. **无法真正冷启动读盘**：没有 root，不能丢页缓存；「冷」只是新进程首次读，
   OS 缓存可能已热。真实冷盘数字应更接近首次的 4.4 s，而不是暖的 0.31 s。
2. **真实库链接极稀疏**（124 条出链），出链/反链代码几乎没被压到；一个链接密集的 8k 库
   可能表现不同。现有 8000 篇合成测试（小正文）debug 0.80 s 只说明「篇数本身不贵」，
   成本主要随正文字节增长。
3. **只测了 omarchy**，没有 macmini/P16。
4. **没有真人点击**：只有 headless `Runtime` 渲染与状态探针；无 GPU，所有帧时间是
   CPU 软件渲染。
5. **释放版帧时间只在本机 release 构建上测**；跨机器/不同 CPU 需重测。
6. **内存是 RSS/VmHWM + 结构估算**，不是精确分配器统计；分配器保留会让「掉图后」RSS 偏高。
7. 每个场景 3 次采样，P95 与 max 相同，不能当作真正的尾延迟分布。
8. `ensure-links-sync` 的一次早期 release 运行出现 12.7/14.3 s，后续独立进程稳定在 4.1–4.3 s；
   报告采用可重复的值，并保留此方差说明（可能受当时机器负载影响）。

## 7. 复现

```bash
# 默认：debug，四个场景依次跑（约 10 分钟）
scripts/perf/B2-links-probe.sh debug all

# release（用户实际运行档）
scripts/perf/B2-links-probe.sh release all

# 单项：pipeline | structure | small | frame
scripts/perf/B2-links-probe.sh release pipeline
```

脚本做的事（全部在临时目录，主工作树不动）：

1. `git archive HEAD` → `/tmp/perf-b2-repo`；
2. 把 `scripts/perf/B2-links-probe.rs` 放到 `src/perf_b2_tests.rs`，在 `main.rs` 加
   `#[cfg(test)] mod perf_b2_tests;`；
3. `CARGO_TARGET_DIR=~/AlmaProjects/perf-b2-target cargo test [--release] --offline`;
4. 每个场景单独一个进程、`--test-threads=1`，`PERF_B2_VAULT` 指向只读真实库，
   `AppState::setup` 的 app dir 在 `/tmp/perf-b2-*`。

清理：`rm -rf /tmp/perf-b2-repo ~/AlmaProjects/perf-b2-target /tmp/perf-b2-*`。
