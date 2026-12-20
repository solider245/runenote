# PERF v0.3.5-search-memory（2026-12-20）

> Lane L1 `search-memory` · 基线 `main@1f0dc42`（v0.3.4）· 文件范围
> `src/state.rs`、`src/search.rs`、本报告 · 8000 篇合成 vault · debug 构建。

## 1. 结论（TL;DR）

- 8000 篇 vault 的 `search` 场景峰值 RSS：**361 MB → 281 MB**（−80 MB，约 −22%）。
  相对 `home` 基线的增量从 **约 166 MiB 降到约 87 MiB**，基本只剩一份正文缓存。
- 搜索语义不变：中文、多词（同行 AND）、空查询、`max_hits` 上限/0 值、超大 body 跳过、
  大小写不敏感、标题回退、删除/修改后的缓存刷新均与旧逻辑逐条对比通过。
- 耗时：同一场景的 wall / 首帧仍在机器噪声范围内，**本次没有可证明的加速**；
  不要引用为“搜索变快”。内存收益是确定的。
- 未新增依赖、未使用 `unsafe`、未引入 SQLite。

## 2. 瓶颈定位（改前）

基线 `docs/BENCH-v0.3.4.md` 已记录 `search` 首帧 9.6–12.7 s、峰值 RSS 361 MB
（`home` 192 MB）。读代码后可以精确对上这个差值：

- `src/state.rs:2532` `refresh_search()` → `src/state.rs:2559` `cached_bodies()`。
- `src/state.rs:2563` `std::mem::take(&mut self.body_cache)` 先把整个缓存取出来；
  命中时 `e.body.clone()`、未命中时 `cache.insert(..., body: body.clone())`
  （`src/state.rs:2581`）再返回一份 `String`。于是 8000 篇正文同时存在两份：
  一份在 `body_cache`，一份在临时的 `Vec<(String, String)>`。
- 8000 篇 vault 总大小 86,824,753 B（82.8 MiB）；v0.3.4 实测 `search` 比 `home`
  多约 166 MiB，正好是这个“双份正文 + 少量开销”。
- 附带的时间问题：`src/search.rs:91` `search_body()` 对每个 body 都
  `notes.iter().find(...)`（`src/search.rs:107-109`）找标题，notes × bodies
  是 O(n²) 的字符串比较。

## 3. 改动

- `src/state.rs`
  - 新增 `ensure_body_cache()`：**原地**刷新 `body_cache`（按 mtime+size 重读变化/新增笔记，
    `retain` 掉已不在 vault 的条目，保持 #70 的现有清理规则）。正文只由缓存持有一份。
  - `refresh_search()` 改为先刷新缓存，再把 `Vec<(&str, &str)>`（键/正文都借用自
    `vault.notes` 与 `body_cache`）交给 `search_body`；不再构造整库正文副本。
  - `cached_bodies()` 保留为“拥有所有权的 `Vec<(String, String)>`”形式，仅供仍需
    `&[(String, String)]` 的 `vault::backlinks` 使用；行为与旧实现一致。
- `src/search.rs`
  - `search_body` 对 body 对类型泛型化（`S: AsRef<str>, B: AsRef<str>`），既可接收旧的
    `(String, String)`，也可接收新的 `(&str, &str)` 借用视图。
  - 标题查找改为一次构建 `HashMap<&str, &str>`（重复 rel 保留第一个，与旧 `find` 一致），
    消除每个 body 一次的全量扫描。

## 4. 验证

工具链：`RUSTUP_TOOLCHAIN=1.99.1 CARGO_TARGET_DIR=/home/solider245/AlmaProjects/runenote/target`。

- `cargo check --bin runenote`：通过，0 warnings（本 lane 改动后）。
  共享工作区里同时有其它 lane 的未提交改动；之后全量 `cargo build` 的 2 条 warning
  来自 `src/hub.rs`（未使用的 `snapshot_count` 等），不属于 L1。
- 新增测试：
  - `src/search.rs`：`body_search_borrowed_and_owned_bodies_agree`（借用/拥有结果逐条相等）、
    `body_search_chinese_multi_term_requires_same_line`、
    `body_search_falls_back_to_rel_title_when_note_missing`。
  - `src/state.rs`：`body_search_matches_old_clone_based_helper`（独立复刻旧克隆逻辑，
    对中文、多词、空查询、`max_hits=1/0/100`、超大 body 逐项对比）、
    `body_search_cache_refreshes_changed_notes_and_keeps_unchanged`
    （同查询复用、切换查询保留缓存、文件改写后失效、旧正文不再命中）。
  - 既有回归继续覆盖：删除后 `refresh_vault` 剪枝、`clear_search`、`max_hits=0` 钳制、
    >1 MiB body 跳过但标题仍可搜、多词同行 AND。
- 过滤运行结果：`search` 24 passed、`body_cache` 1 passed、`backlinks` 2 passed。
  同一次全量 `cargo test --bin runenote`：641 passed / 2 failed / 3 ignored；
  2 个失败在 `plugins::tests::*`（另一 lane 正在改的 `src/plugins.rs`），与 L1 无关。

## 5. 8000 篇实测（改前 / 改后）

命令（两次完全相同，仅 `--bin` 不同）：

```bash
./scripts/bench-vault.py --notes 8000 --skip-sync --runs 1 --workdir /tmp/opencode \
  --bin /tmp/opencode/runenote-v034-before --out /tmp/opencode/bench-before.json
# 改后二进制：cargo build --bin runenote 后复制到 /tmp/opencode/runenote-after
./scripts/bench-vault.py --notes 8000 --skip-sync --runs 1 --workdir /tmp/opencode \
  --bin /tmp/opencode/runenote-after  --out /tmp/opencode/bench-after.json
```

- 改前二进制：现有 `target/debug/runenote`，`RuneNote 0.3.4`（831 MiB debug）。
- 改后二进制：本工作区构建，版本号仍是 `0.3.4`（本 lane 未改 `Cargo.toml`）。
- vault：脚本 seed `20261220` 生成，8000 篇、86,824,753 B，单篇
  min/avg/max = 1,025 / 10,853 / 20,477 B。两次运行各自重新生成，内容分布相同。
- 峰值 RSS 来自 `os.wait4` 的 `ru_maxrss`；首帧来自 stderr 的 `first frame N ms`。
- 整轮耗时：改前 100.8 s，改后 96.9 s。

### 5.1 search 场景（关键项）

| 轮次 | 版本 | 整进程 wall | 首帧 | CPU user+sys | 峰值 RSS |
|---|---|---:|---:|---:|---:|
| 第 1 次 | 改前 v0.3.4 | 21.52 s | 13.38 s | 16.39 + 3.48 s | **361,476 KB（353.0 MiB）** |
| 第 1 次 | 改后 | 23.78 s | 12.12 s | 17.16 + 3.11 s | **281,156 KB（274.6 MiB）** |
| 第 2 次 | 改前 v0.3.4 | 18.75 s | 10.05 s | 16.00 + 1.41 s | **360,996 KB（352.5 MiB）** |
| 第 2 次 | 改后 | 20.44 s | 9.57 s | 15.99 + 2.46 s | **281,008 KB（274.4 MiB）** |

- RSS：两次分别 −80,320 KB / −79,988 KB（约 −78 MiB，−22%）。
- wall 与首帧互有高低，差值不超过同一台机器上 `home` 场景自身的波动；CPU 时间基本相同。
  因此不宣称耗时改善。

### 5.2 home 基线

| 场景 | 版本 | 整进程 wall | 首帧 | 峰值 RSS |
|---|---|---:|---:|---:|
| 空 vault · home | 改前 | 11.23 s | 5.94 s | 180,312 KB |
| 空 vault · home | 改后 | 14.26 s | 4.97 s | 180,552 KB |
| home 第 1 次 | 改前 | 19.23 s | 9.35 s | 191,612 KB |
| home 第 1 次 | 改后 | 14.57 s | 8.40 s | 192,044 KB |
| home 第 2 次 | 改前 | 20.12 s | 10.96 s | 192,364 KB |
| home 第 2 次 | 改后 | 14.42 s | 8.27 s | 192,648 KB |

`home` 的峰值 RSS 两次几乎相同（约 188 MiB），说明改后二进制的基线内存未变；
`search` 与 `home` 的 RSS 差值由约 166 MiB 降到约 87 MiB，约为原来的一半。

## 6. 限制

- 单机、共享 KVM、热页面缓存、debug 构建、无 GPU；同一场景两次可差 20–40%
  （本次 `home` wall 从 19–20 s 到 14 s 就是实例），耗时数字只能看量级。
- `--runs 1`：CLI 项只跑一次；场景本身仍各跑两次（第 1/2 次）。
- 改后二进制是在同一共享工作区构建的，包含其它 lane 未提交的改动（其它模块）；
  search 路径只涉及 `state.rs` / `search.rs`，但二进制并非“纯 L1”版本。
- 峰值 RSS 是进程级 `ru_maxrss`，没有做堆分配剖析；改后剩余约 87 MiB 增量就是
  按现有保留策略必须留存的 `body_cache` 正文。要再降需要 LRU/上限等策略变更，
  会改变现有缓存行为，本 lane 未做。
- 执行完 benchmark 后脚本已自行删除临时 vault/app dir；本次额外复制的两个 831 MiB 调试二进制
  和 JSON 结果在报告写完后删除。
