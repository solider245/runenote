# v23 search-index lane（2026-12-22）

持久派生搜索索引。对应总计划 `docs/PLAN-2026-12-22-performance-100x.md` 的 lane 1。

## 目标

- 正文搜索与虚拟视图过滤命中走持久索引，不再每次都线性扫描整个 vault。
- 语义与现有线性扫描（`src/search.rs::search_body` / `src/views.rs`）完全一致：CJK、大小写、无命中、片段、行号、`max_hits`、AND→OR 回退。
- 索引是派生缓存：放 `app_dir/search-index/<vault-key>/index.sqlite`，**绝不写 vault**，可随时删除并从 Markdown 重建。

## 设计

### 存储

`rusqlite`（`bundled`，SQLite 自带 FTS5）+ 每 vault 一个 SQLite 文件：

- `notes(id, rel UNIQUE, mtime_ns, len)`：一篇笔记一行，`mtime_ns`/`len` 用于增量同步，`len` 是正文字节数（保留 `MAX_BODY_SEARCH_BYTES` 语义）。
- `lines(id, note_id, line_no, text, lower)`：一行一行存原文 + `line.to_lowercase()`。`line_no` 与 `str::lines()` 的 1-based 行号一致。
- `lines_fts`：FTS5 外部内容表，`content='lines'`、`content_rowid='id'`、`tokenize='trigram case_sensitive 1'`，只索引 `lower`。触发器保持同步。
- `PRAGMA user_version` 存 schema 版本。

### 匹配（为什么和线性扫描等价）

FTS5 trigram 只做**候选过滤**（长度 ≥ 3 的 term），最终判定永远是对存储的 `lower` 做精确子串检查：

- 长度 < 3 的 term 没有 trigram，用 `instr(lower, term) > 0` 精确扫描。
- 文本和查询都用 Rust 的 `to_lowercase()` 预先/lowercase，和 `search.rs` 的逐行 lowercase 等价（唯一上下文相关的希腊 sigma 在整行 `to_lowercase` 下同样成立）。
- AND 阶段：同一行包含全部 term，按 `(rel, line)` 取前 `max_hits`。vault 的 notes 本身按 rel 排序，所以线性扫描的“先到先得”与此完全一致，最后再按 `(rel, line)` 排序结果相同。
- AND 零命中且 term > 1：OR 回退，逐行按 `命中词数*100 + 标题命中*50 + min(出现次数,20)` 排序后截断，和 `search_body_any` 一致。
- 片段 / 标题 / 行号：片段用原始行文本 + 查询第一个 term（AND）或第一个命中 term（OR），标题优先用扫描到的 `NoteMeta.title`，否则 `NoteMeta::from_rel`。

### 增量更新 / 损坏重建

- `sync(notes)`：对每篇扫描到的笔记比较 `(mtime, len)`；相同即跳过，不同才 `stat` + 读盘重建该篇的行。已从 vault 消失的笔记整篇删除。
- `sync_or_rebuild(notes)`：同步失败（FTS 影子表失步等）时 `rebuild()` 清空所有表、重建 schema，再同步一次。
- `SearchIndex::open`：`PRAGMA quick_check` 失败或 `user_version` 不兼容 → 删除整个索引目录，重建空库。
- 全程只读 vault；索引目录由调用方传入（见 `state::search_index_dir`）。

### 接入点

- `src/state.rs`：`AppState::ensure_search_index`（按 vault key 懒打开 + 增量同步）、`refresh_search` 优先走索引、`compute_view_results` 用索引把视图候选缩到（title/path 命中 ∪ 正文命中）的交集后仍交给原 `apply_view_borrowed` 判定。索引不可用时全部回退到原逻辑。
- `src/main.rs`：`mod search_index;`。
- `src/search.rs`：`query_terms` / `make_snippet` 提升为 `pub(crate)` 供索引复用。

## 文件

- 新增 `src/search_index.rs`（实现 + 单测 + 微基准）。
- 改 `src/search.rs`、`src/state.rs`、`src/main.rs`、`Cargo.toml`/`Cargo.lock`、`THIRD_PARTY_LICENSES.md`、`CHANGELOG.md`。
- 本文档。

## 验证

- 差分测试：同一语料上索引结果与 `search::search_body` 在多查询 × 多 `max_hits` 下逐条相等（含 CJK、大小写、İ/Σ、超 1MB、空查询、OR 回退）。
- 增量、删除、损坏重建、不写 vault、allowed 集合收窄各有单测。
- 既有 `state.rs` 的 `body_search_matches_old_clone_based_helper` 差分测试在索引路径下继续通过。
- 微基准（ignored，手动跑）：

  ```
  cargo test --release bench_index_vs_linear -- --ignored --nocapture
  ```

  结果见下方「基准」。

## 基准

2k 合成笔记（每篇约 25 行），同一进程内 20 次取总时间，`max_hits=100`。release 构建：

| 查询 | 线性扫描 | 索引 | 加速比 |
|---|---|---|---|
| `token42`（选择性） | 60.6 ms | 14.5 ms | 4.2x |
| `rara token1999`（两词 AND） | 56.5 ms | 29.5 ms | 1.9x |
| `common`（几乎每篇都命中） | 7.0 ms | 101.7 ms | 0.14x |

debug 构建同口径分别是 7.6x / 4.1x / 0.4x（噪声较大）。

解读：命中很密的常见词，线性扫描凑满 `max_hits` 就提前停了，本来就快（亚毫秒到毫秒级），索引反而多一层 SQL 排序；
索引的收益在选择性查询（数倍），以及**冷启动**：正文搜索不再需要把整个 vault 的正文读进内存/从 SMB 拉一遍。
以上只是匹配耗时，不是端到端、也不含首次建索引；`bench_index_vs_linear` 保留在测试里可随时复跑。
