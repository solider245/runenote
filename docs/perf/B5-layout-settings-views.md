# Phase1 性能测试报告：B5-layout-settings-views（布局 / 虚拟视图 / 设置）

> Lane `B5-layout-settings-views`，2026-12-21。基线 v0.4.2（代码 `38fec09`；HEAD
> `79e9230` 只多了 docs/plan）。本文件**完全重写**：旧版里的
> `layout --perf-check --cycles` / `view --sidebar-load` 在 0.4.2 中不存在
> （`layout` CLI 实际只有 `--list` / `--use` / `--json`，见 `src/main.rs:189`），
> 旧表不可用，已全部丢弃。
>
> 红线遵守：主工作树 `src/` 未改；只新增本文件与 `scripts/perf/B5-*`；
> 未 commit / push；真实 vault（`~/notes/Obsidian`）只读（AppState 场景用
> `/tmp/perf-b5-vault` → `~/AlmaProjects/perf-b5-vault` 的可写副本）；所有 app dir
> 都是临时 `RUNENOTE_APP_DIR`；未联网、未用付费模型。

## 结果摘要

- **CLI `layout` 很便宜**：release 0.4.2 二进制、临时 app dir，`--list` / `--json`
  冷/热各 12 次，P50 **4.5–5.3 ms**、P95 ≤ 5.8 ms；`--use` 切换并写盘
  P50 **5.4 ms**、P95 5.6 ms。进程启动占绝大部分，布局文件本身是亚毫秒级
  （探针：正常文件 0.017 ms，150 个 custom 0.63 ms，2000 个 custom 8.0 ms）。
- **坏配置全部安全回退**：坏 JSON、未知 `active`、宽度越界、`layouts.json` 是目录、
  空文件均 exit 0（`--use` 未知布局 exit 1、缺名字 exit 2），有说明文字、无 panic；
  越界值被 clamp（left 9999→560、right −40→160、readingWidth 10→480、
  splitRatio 2.0→0.8）。
- **布局切换没有全量扫描 / 链接重建 / 缓存 flush**：`set_layout` 只同步宽度、
  写 `layouts.json`、toast、日志、更新签名（`src/state.rs:6835`）。实测 100 次切换
  `body_cache` 0→0、preview cache 长度不变、`link_graph_sig` None→None。
  release 每次 **0.30 ms**（P95 0.76、max 1.36）；150 个 custom 的大配置
  **1.08 ms**。`reload_layout_config` 空操作 0.002 ms，外部改动后 0.083 ms。
- **真正的问题是虚拟视图过滤**：8126 篇 / 90.3 MB 正文，带关键词的视图在 release
  下每次 `apply_view` **约 1.06–1.20 s**（罕见词也 1.20 s，两个词 1.10 s，
  无命中 1.14 s），只在标题/路径匹配时 16 ms。`AppState` 里首次打开视图
  **6.48 s**（冷读正文 ~4.2 s + 过滤 ~1.1 s + 克隆正文），之后非活动视图重算
  **1.17 s**。原因：`query_matches` 对每篇正文做 `to_lowercase()`
  （`src/views.rs:319`），`compute_view_results` 每次经 `cached_bodies()` 克隆
  全部正文并 stat 全部 8126 个文件（`src/state.rs:3225/3262/7415`）。
- **侧栏一次显示 200 条视图结果，没有分页/虚拟化**（`src/view/sidebar.rs:315`）：
  release 每帧 **2.53 ms**（max 22.8 ms）；文件树本身有 500 行分页。
- **设置页**：保存/重置每次 0.2–0.25 ms（release），分区切换帧 1.5–2.2 ms；
  首次打开有一次性的 **268 ms** 预热。AI/同步/通知等分区是每帧重建 El，但没有持续性卡顿。
- **分级**：P0 无；**P1** 视图过滤在 UI 线程全库全文字节（暖 1.1 s、首次 6.5 s）；
  **P2** 侧栏结果行不分页（2.5 ms/帧、尖峰 22.8 ms）、2000 个视图加载 16.7 ms
  （O(n²) id 解析）、设置首开 268 ms、`apply_view` 先克隆排序再截断。

## 1. 环境与方法

| 项 | 值 |
|---|---|
| 主机 | `omarchy`，Linux 7.2.15-1-omarchy x86_64 |
| CPU / 内存 | Intel Xeon E5-2698B v3 @ 2.00 GHz，8 核 / 11 GiB |
| GPU | 无；帧测量均为 headless CPU 软件渲染 |
| 仓库 | `/home/solider245/AlmaProjects/runenote` |
| 代码基线 | v0.4.2，`38fec09`（HEAD `79e9230` 仅 docs） |
| 真实 vault | `~/notes/Obsidian`：**8126** 个 `.md`，正文 **90,303,355 B**（只读） |
| 可写 vault 副本 | `~/AlmaProjects/perf-b5-vault`（`cp -a`，8126 篇；AppState 会碰 `.runenote`/陈旧 tmp 文件，所以不用真库） |
| CLI 二进制 | `dist-final-0.4.2/runenote-0.4.2-linux-x64`（`--version` → `RuneNote 0.4.2`），复制到 `/tmp/perf-b5-bin/runenote` 后 `chmod +x` |
| 探针构建 | `git archive HEAD` 到 `/tmp/perf-b5-repo`，注入 `src/perf_b5_tests.rs` + `#[cfg(test)] mod perf_b5_tests;`，`CARGO_TARGET_DIR=/tmp/perf-b5-target`（符号链接到 `~/AlmaProjects/perf-b5-target`，因为 `/tmp` 只有几 GB） |
| 探针 profile | **release**（主表）与 debug（对照）；`RUSTFLAGS=-C debuginfo=0`、`CARGO_INCREMENTAL=0` |

**统计口径**：每个采样阶段给 n、P50、P95、max；n=3 时 P95≈max，不能当真实尾分布。
时间用 `Instant` 计时，每行原始数据以 `B5MEASURE` 开头（日志 `/tmp/perf-b5-out/*.log`）。

**冷/热（限制）**：本机无 root，不能 `drop_caches`。「冷」只是新进程第一次读
（页缓存可能已被系统其他活动预热），「热」是同进程重复读。CLI 每次都是新进程，
所以「冷/热」在这里实际是「layouts.json 不存在 / 已存在」两种输入，进程启动成本相同。

**debug 对照（同一探针，未优化）**：关键词视图 1108 ms（release 1060 ms，几乎相同，
说明是内存带宽/分配主导）；tags 187 ms（release 47.7）；侧栏 200 行帧 237 ms
（release 2.53）；设置 AI 分区帧 69.3 ms（release 2.19）；设置首次打开 4627 ms
（release 268）；`set_layout` 0.49 ms（release 0.30）。

## 2. CLI：`layout`（release 0.4.2 二进制，临时 app dir）

命令模板：

```bash
RUNENOTE_APP_DIR=/tmp/perf-b5-cli/app-... \
  /tmp/perf-b5-bin/runenote layout --list [--json]
RUNENOTE_APP_DIR=... /tmp/perf-b5-bin/runenote layout --use reading
```

| 场景 | n | exit | P50 (ms) | P95 (ms) | max (ms) |
|---|---:|---:|---:|---:|---:|
| `--list`，layouts.json 不存在（每次全新目录） | 12 | 0 | 5.144 | 5.559 | 5.576 |
| `--list --json`，不存在 | 12 | 0 | 5.000 | 5.269 | 5.678 |
| `--list`，已有 layouts.json | 12 | 0 | 5.257 | 5.496 | 5.569 |
| `--list --json`，已有 | 12 | 0 | 5.105 | 5.293 | 5.757 |
| `--use X` 交替 reading/studio/workbench（每次都写盘） | 12 | 0 | 5.445 | 5.616 | 5.686 |
| `--use nope`（未知布局） | 5 | **1** | 4.735 | 5.439 | 5.439 |
| `--use`（缺名字） | 5 | **2** | 5.501 | 6.795 | 6.795 |
| `--list`，坏 JSON | 10 | 0 | 4.534 | 5.712 | 5.712 |
| `--list --json`，坏 JSON | 10 | 0 | 4.892 | 5.567 | 5.567 |
| `--list`，未知 active | 10 | 0 | 4.633 | 5.190 | 5.190 |
| `--list --json`，未知 active | 10 | 0 | 5.165 | 6.005 | 6.005 |
| `--list --json`，宽度越界 | 10 | 0 | 4.577 | 5.430 | 5.430 |
| `--list`，空文件 | 5 | 0 | 5.020 | 5.340 | 5.340 |
| `--list`，layouts.json 是目录 | 5 | 0 | 4.634 | 5.096 | 5.096 |
| `--list`，150 个 custom（91,109 B） | 5 | 0 | 6.515 | 7.043 | 7.043 |
| `--list --json`，150 个 custom | 5 | 0 | 6.518 | 6.741 | 6.741 |
| `--use custom-0`，150 个 custom | 5 | 0 | 9.916 | 102.463 | 102.463 |

备注：

- `--list` / `--json` **不创建 layouts.json**（空 app dir 跑完仍为空）。
  `--use` 写出的文件是 **0600、1571 B**，内容是归一化后的完整配置。
- 坏 JSON：`! …/layouts.json 不是有效的布局 JSON（key must be a string at line 1 column 3），使用内置默认布局`，
  `--json` 的 `notes` 同样带说明，`active=workbench`。
- 未知 active：`! active="does-not-exist" 不存在，回退到 workbench`。
- 越界：`left.width=560`、`right.width=160`、`reading_width=480`、
  `split_ratio=0.800000011920929`（f32 表示），无报错。
- 目录：`! 读取 …/layouts.json 失败（Is a directory (os error 21)），使用内置默认布局`。
- 150 个 custom 的 `--use` 有一次 102 ms 离群值（其余 6–14 ms）；写入 91 KB 的方式是
  临时文件 + rename，离群更像调度/磁盘抖动，不是稳定成本。

## 3. 布局配置加载、保存与运行期切换（探针，release）

### 3.1 `LayoutConfig::load` / `save`

| 场景 | n | P50 (ms) | P95 (ms) | max (ms) |
|---|---:|---:|---:|---:|
| 文件不存在（内置默认） | 200 | 0.003 | 0.003 | 0.109 |
| 正常文件（1571 B） | 200 | 0.017 | 0.037 | 0.110 |
| 150 个 custom（91,109 B，153 presets） | 50 | 0.626 | 1.016 | 1.297 |
| 2000 个 custom（1,218,527 B，2003 presets） | 20 | 8.016 | 9.927 | 11.005 |
| 坏 JSON（1,000,013 B，截断） | 50 | 0.268 | 0.399 | 0.479 |
| 合法但含 990 KB 被忽略字段 | 50 | 2.744 | 3.754 | 7.609 |
| 空文件（空白） | 100 | 0.011 | 0.099 | 0.135 |
| `save` 2000 个 custom（1,220,022 B 输出） | 10 | 9.238 | 12.252 | 12.252 |

`effective_preset()` 是 10 万次平均 < 0.001 ms（查 BTreeMap + 引用返回），可忽略。
内存：整个测试进程 RSS 22.2 MB / HWM 26.7 MB（加载过 2000 custom 后）。

### 3.2 `AppState::set_layout` / `reload_layout_config`

| 场景 | n | P50 (ms) | P95 (ms) | max (ms) |
|---|---:|---:|---:|---:|
| `set_layout` 在 3 个内置布局间循环（含每次写盘） | 100 | 0.302 | 0.764 | 1.359 |
| `set_layout("does-not-exist")`（拒绝） | 1 | 0.010 | — | — |
| `reload_layout_config` 文件未变（空操作） | 1000 | 0.002 | 0.003 | 0.045 |
| 外部改动后 `reload_layout_config` | 100 | 0.083 | 0.167 | 0.318 |
| 150 个 custom 配置下 `set_layout`（每次重写 91 KB） | 50 | 1.084 | 1.516 | 2.256 |

100 次切换后的状态：`active=reading left=220 right=360 file_bytes=1569`，
`body_cache=0`、`preview_cache=0`、`link_graph_sig=None` 前后一致。进程 RSS 14.0 MB。

### 3.3 切换布局的副作用（源码 + 实测）

`src/state.rs:6835` 的 `set_layout` 只做五件事：

1. `layout_config.set_active`（不存在则 toast 并返回 false）；
2. `sync_layout_widths()`（`src/state.rs:6826`，把 preset 的左右宽度写进 `left_width/right_width`）；
3. `layout_config.save(&app_dir)`（同步原子写）；
4. toast + `ui_log`；
5. `layout_sig = Some(file_signature(path))`。

没有扫描、没有 `invalidate_links`、没有 `preview_cache.clear()`、没有
`body_cache` 清理。实测 `link_graph_sig` None→None、`body_cache` 0→0、
preview cache 长度不变。唯一的重绘来源是宽度变化：`PreviewKey` 含
`preview_width`（`src/view/editor.rs:114`，宽度由 `effective_layout()` 的左右栏、
ribbon、readingWidth/splitRatio 算出，`src/view/editor.rs:90`），所以切换布局后
预览会以新 key 重渲染一次（release 帧：reading 2.4–2.8 ms、studio 2.8–2.9 ms、
workbench 1.9–2.0 ms；切换后首帧 1.9–10.3 ms），这是预期行为，不是缓存失效 bug。

外部编辑只在窗口 focus 时重载（`src/main.rs:413`），空操作 0.002 ms。

## 4. 虚拟视图

### 4.1 `views::apply_view`（真实 8126 篇 / 90.3 MB 正文，release）

先 `vault::scan`（61.2 ms），再读全部正文（本次 release 运行 4169.5 ms；debug 2543 ms，
差异是页缓存状态，见 §8）。库里最常见的 frontmatter tag 是 `clippings`（4416 次），
示例文件夹 `01-AI`。

| 视图 | bodies | limit | 结果数 | P50 (ms) | P95 (ms) | max (ms) |
|---|---|---:|---:|---:|---:|---:|
| 内置「全部笔记」 | 否 | 0 | 8126 | 2.747 | 3.881 | 3.881 |
| 内置「最近」200 | 否 | 0 | 200 | 2.731 | 2.826 | 2.826 |
| 内置「未归档」 | 否 | 0 | 4 | 0.151 | 0.226 | 0.226 |
| 空查询（用户视图） | 是 | 200 | 200 | 6.875 | 7.650 | 7.650 |
| 空查询，无 limit | 是 | 0 | 8126 | 5.706 | 5.723 | 5.723 |
| 关键词「的」（常见） | 是 | 200 | 200 | **1059.513** | 1187.443 | 1187.443 |
| 关键词「的」，无正文（只匹配标题/路径） | 否 | 200 | 200 | 16.084 | 16.417 | 16.417 |
| 关键词「紫水晶」（罕见） | 是 | 200 | 2 | **1199.421** | 1245.343 | 1245.343 |
| 两个词「链接 笔记」 | 是 | 200 | 200 | **1104.866** | 1188.829 | 1188.829 |
| 文件夹 `01-AI` | 是 | 200 | 200 | 3.130 | 4.508 | 4.508 |
| 标签 `clippings` | 是 | 200 | 200 | 47.690 | 49.789 | 49.789 |
| 无命中 `zzzz-not-found` | 是 | 200 | 0 | **1135.139** | 1140.370 | 1140.370 |

进程 RSS 105.1 MB / HWM 105.1 MB（含 90.3 MB 正文）。

要点：

- 成本几乎全是**正文小写化**，不是匹配结果数：罕见词（2 条）和无命中（0 条）
  与常见词一样约 1.1–1.2 s。`query_matches` 对每篇都执行
  `body.to_lowercase()`（`src/views.rs:319`）。
- 文件夹条件先判断（不匹配的直接跳过，不做正文小写），所以 3 ms；标签要解析
  每篇 frontmatter（`tags_match` → `frontmatter_tags`，`src/views.rs:333`），47.7 ms。
- `apply_view` 先为全部笔记建 `body_by_rel` HashMap，再把所有命中项 clone 成
  `(mtime, String)`、全量排序，最后才 `truncate(limit)`（`src/views.rs:247`）。
  空查询 limit=200 仍要克隆/排序 8126 篇（6.9 ms）。

### 4.2 `ViewsStore::load`

| 场景 | n | 视图数 | P50 (ms) | P95 (ms) | max (ms) |
|---|---:|---:|---:|---:|---:|
| 文件不存在 | 100 | 0 | 0.002 | 0.002 | 0.030 |
| 空文件 | 100 | 0 | 0.005 | 0.007 | 0.061 |
| 坏 JSON | 100 | 0 | 0.006 | 0.007 | 0.028 |
| 200 个视图（24,805 B） | 100 | 200 | 0.394 | 0.497 | 0.890 |
| 2000 个视图（252,975 B） | 30 | 2000 | 16.714 | 22.199 | 52.442 |

坏 JSON 回退为空集合、无 panic。2000 个视图的 16.7 ms 来自
`normalize_views` 对每个视图调用 `resolve_id`，而 `resolve_id` 线性扫已收下的
`out`（O(n²)，`src/views.rs:371/413`）。

### 4.3 `AppState` 视图路径（8126 篇临时副本）

| 动作 | 耗时 (ms) | 结果数 | 备注 |
|---|---:|---:|---|
| `load_views_for_vault`（4 个视图） | 0.049 | 4 | 只读+解析视图文件 |
| 打开 `kw`（query=链接，正文缓存冷） | **6483.009** | 200 | 首次：读 8126 篇正文 + 过滤 + 克隆 |
| 打开 `folder` | 0.949 | 200 | 文件夹短路，正文已缓存 |
| 打开 `tags`（tags=["工作"]） | 141.776 | 0 | 结果 0，但仍解析全部 frontmatter |
| 打开 `empty`（空 query） | 3.235 | 200 | 不需要正文 |
| `view_results` 命中缓存 | 0.012 | 200 | 活动视图缓存 |
| 非活动视图 `view_results("kw")` | **1172.203**（P95 1975.058） | 200 | 每次调用都重算，无缓存 |

打开后 RSS 192.7 MB / HWM 192.7 MB，`body_cache` 8126 条。首次打开 =
`ensure_body_cache`（`src/state.rs:3225`：逐篇 `fs::metadata` + 必要时读盘）
+ `cached_bodies` 克隆全部正文（`src/state.rs:3262`）
+ `apply_view`（约 1.06 s）。暖重算 1.17 s ≈ 克隆/stat ~0.11 s + 过滤 1.06 s。

侧栏帧（headless 1280×800，release）：

| 场景 | n | P50 (ms) | P95 (ms) | max (ms) |
|---|---:|---:|---:|---:|
| 侧栏无活动视图 | 3 | 0.025 | 0.032 | 0.032 |
| 侧栏 + 活动视图 200 行结果 | 3 | 2.534 | 22.825 | 22.825 |

无视图的基线帧接近 0，说明 rune 对无状态变化的帧可能直接复用；有意义的是
有视图结果时的 2.53 ms（尖峰 22.8 ms）。结果行在 `views_section` 里逐条生成，
没有分页（`src/view/sidebar.rs:315`），而文件树有 500 行分页
（`src/view/sidebar.rs:405`）。

## 5. 设置页

### 5.1 状态层：保存 / 重置（release）

| 场景 | n | P50 (ms) | P95 (ms) | max (ms) |
|---|---:|---:|---:|---:|
| `SettingsEdits::from_config` | 1000 | 0.010 | — | — |
| `apply_ai_settings_from_edits`（含写 config.json） | 100 | 0.230 | 0.278 | 0.396 |
| `view::settings::apply_settings` | 100 | 0.198 | 0.267 | 0.364 |
| `persist_config` | 100 | 0.225 | 0.374 | 0.409 |
| `reset_settings_section(Ai)` | 100 | 0.246 | 0.307 | 0.366 |

config.json 1589 B；进程 RSS 12.5 MB。每次文本变化都会 `apply_settings` →
`apply_ai_settings_from_edits` → `persist_config`（同步原子写），例如
`src/view/settings.rs:247/757/764/770/812/818/1029`。0.2 ms/键可接受，
但它是同步磁盘写，不是批量/去抖的。

### 5.2 渲染（headless 1280×800，release）

| 场景 | n | P50 (ms) | P95 (ms) | max (ms) |
|---|---:|---:|---:|---:|
| 首次打开设置（General） | 1 | **268.348** | — | — |
| 通用 | 3 | 0.014 | 0.066 | 0.066 |
| AI | 3 | 2.193 | 2.330 | 2.330 |
| 同步 | 3 | 1.967 | 2.030 | 2.030 |
| 通知 (Telegram) | 3 | 1.909 | 2.121 | 2.121 |
| Git | 3 | 1.599 | 1.810 | 1.810 |
| 插件 | 3 | 1.612 | 1.818 | 1.818 |
| 关于 | 3 | 1.527 | 1.827 | 1.827 |
| 关闭设置后的 shell 帧 | 3 | 1.447 | 1.526 | 1.526 |

`build_dialog` 每帧都为当前分区重建整棵 El（`src/view/settings.rs:8`），分区切换
只是改 `settings_section` 字段、下一帧重建；release 1.5–2.2 ms，不构成持续卡顿。
首次打开 268 ms 是一次性的字体/文本 shaping/布局预热（debug 4627 ms，同比例），
本报告没有进一步分解。

### 5.3 布局控件

设置里的布局卡片/开关走 `mutate_active_layout` → `persist_layout`
（`src/view/settings.rs:277/292`）：**每次点击**都 `save` + `reload_layout_config`
+ 再次同步宽度 + toast。实测单次成本与 §3.2 同量级（正常配置 0.3 ms，
150 custom 约 1 ms），可接受；只是每次 +/- 都重写整个 layouts.json。

## 6. 问题分级与证据

**P0：无**（没有崩溃、死锁、无限冻结；所有坏输入都有回退）。

| 级别 | 问题 | 实测 / 证据 | 建议 |
|---|---|---|---|
| **P1-1** | **视图过滤在 UI 线程对全库正文做小写化 + 克隆**：点一个保存的视图会同步读/stat 8126 篇、克隆 90 MB、逐篇 `to_lowercase` | release：首次打开 **6483 ms**；暖重算 **1172 ms**；纯 `apply_view` 关键词 **1059–1199 ms**（罕见词/无命中同样）；侧栏 200 行帧 2.5–22.8 ms。源码：`src/views.rs:319`（每篇 `body.to_lowercase()`）、`src/state.rs:3225`（全库 stat）、`src/state.rs:3262`（克隆全部正文）、`src/state.rs:7415`（同步计算）、调用点 `src/view/sidebar.rs:283` / `src/view/settings.rs:648` | 建后台小写/倒排索引或复用搜索索引；按 vault 签名缓存结果；正文用借用而不是 owned clone；在 worker 线程算并显示进度 |
| **P2-1** | 侧栏一次渲染全部视图结果行（最多 200），文件树却有分页 | release 2.534 ms/帧，max 22.825；`src/view/sidebar.rs:315`（无分页）对比 `:405`（树 500 行分页） | 复用树的分页/虚拟滚动 |
| **P2-2** | `ViewsStore::load` 的 id 解析 O(n²) | 2000 个视图 **16.7 ms**（200 个 0.39 ms）；`src/views.rs:371/413` | 用 HashSet 记录已用 id |
| **P2-3** | 设置页首次打开一次性 268 ms（release）；每个分区每帧重建 El | §5.2；`src/view/settings.rs:8` | 预热/懒加载分区内容；当前不紧急 |
| **P2-4** | `apply_view` 先克隆并排序全部命中再截断到 limit | 空查询 limit=200 仍处理 8126 篇（6.9 ms）；`src/views.rs:247` | 用 top-k 选择或先按 limit 截断（注意排序语义） |

## 7. 未测 / 限制

1. **没有真正的冷启动**：无 root，不能丢页缓存；release 的「读全部正文」在两次运行间
   从 2.5 s 到 4.2 s 波动，AppState 首次打开的 6.48 s 含冷读部分，暖机后会低一些。
2. **帧数据是 headless 软件渲染、无 GPU、1280×800**；真实窗口/不同 DPI 可能不同。
   「无视图基线帧 0.025 ms」说明 rune 可能跳过无变化帧，不能当作完整重绘成本。
3. **只在 omarchy 测**，没有 macmini / P16。
4. n=3 的阶段 P95≈max，不是真实尾延迟；CLI 的 n=12 也主要反映进程启动抖动。
5. 设置首开 268 ms 没有分解到字体 / shaping / 布局哪一部分。
6. 没有真人点击；`set_layout`、`open_saved_view`、`apply_settings` 都是直接调用状态层。
7. 没有测 2000 个视图时的设置页/侧栏渲染（只测了加载）。
8. Windows/macOS 的路径与文件系统成本未测；`/tmp` 是 tmpfs，真实磁盘的写盘成本可能更高。

## 8. 复现

CLI（release 0.4.2，任意临时 app dir）：

```bash
mkdir -p /tmp/perf-b5-cli/app
cp dist-final-0.4.2/runenote-0.4.2-linux-x64 /tmp/perf-b5-bin/runenote
chmod +x /tmp/perf-b5-bin/runenote

RUNENOTE_APP_DIR=/tmp/perf-b5-cli/app /tmp/perf-b5-bin/runenote layout --list
RUNENOTE_APP_DIR=/tmp/perf-b5-cli/app /tmp/perf-b5-bin/runenote layout --list --json
RUNENOTE_APP_DIR=/tmp/perf-b5-cli/app /tmp/perf-b5-bin/runenote layout --use reading
printf '{ this is not json' > /tmp/perf-b5-cli/app/layouts.json
RUNENOTE_APP_DIR=/tmp/perf-b5-cli/app /tmp/perf-b5-bin/runenote layout --list
```

探针（临时 checkout + 注入模块，主工作树不动）：

```bash
# release 全套（约 2–3 分钟，首次要编译依赖）
scripts/perf/B5-layout-settings-views.sh release all

# 单项：layoutcfg | switch | views | viewsstore | viewsstate | settings | settingsrender | frameeffects
scripts/perf/B5-layout-settings-views.sh release views

# 跑完清理
CLEAN=1 scripts/perf/B5-layout-settings-views.sh release layoutcfg
rm -rf /tmp/perf-b5-* ~/AlmaProjects/perf-b5-target ~/AlmaProjects/perf-b5-vault
```

脚本做的事：`git archive HEAD src Cargo.toml Cargo.lock rust-toolchain.toml` →
`/tmp/perf-b5-repo`；把 `scripts/perf/B5-layout-settings-views-probe.rs` 放到
`src/perf_b5_tests.rs`；`CARGO_TARGET_DIR=/tmp/perf-b5-target`（符号链接到大盘）；
真实 vault 只读，AppState 用可写副本；`cargo test --offline [--release] --bin runenote`。
