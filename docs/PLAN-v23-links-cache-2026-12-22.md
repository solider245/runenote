# links-cache lane · 链接图持久增量缓存（2026-12-22）

总计划：`docs/PLAN-2026-12-22-performance-100x.md`（lane 2）。
分支/worktree：`feat/v23-links-cache` · `runenote-wt-v23-links`。

## 目标

启动/打开链接面板时不再重读重算整个 vault：

1. 每篇笔记的出链、反链贡献、未链接提及贡献持久化到 `app_dir`；
2. 启动优先加载缓存（不读任何笔记正文）；
3. 只重算 mtime 变化的笔记；
4. 缓存损坏 / 旧版本 / 删除笔记 / 切换 vault 时安全回退全量构建；
5. 任何情况下输出与 `LinkGraph::build(notes, bodies)` 逐一等价。

vault 的 Markdown 仍是唯一真源；缓存是派生数据，可随时删除重建，不写入 vault、不参与同步。

## 落盘布局（0600 原子写）

```
<app_dir>/link-cache/<vault-key>/
  manifest.json                         # version / vault_sig / trie_hash / entries
  <sha16(rel.lower)>-<content-hash>.json # 每篇一份 NoteLinkEntry
```

- `vault-key` 复用 `state::vault_index_key`（vault 规范化路径的 16 位 sha256，不泄露路径）→ 不同 vault 天然隔离。
- 条目文件名含 rel 摘要 + 正文内容 hash；`manifest.json` 记录每篇当前的 `(mtime, content_hash, file)`。
- 写入：同目录 `*.tmp-<pid>` → `rename`，Unix 上强制 0600（manifest 与条目一致）。
- 删除/失效的旧条目文件在下次保存时清理。

`NoteLinkEntry` 字段：`version, rel, title, aliases, mtime, content_hash, outgoing[], backlinks[{target,line,snippet}], mentions[{target,line,snippet,matched}]`。

## 构建流程（`links::links_cache::build_with_cache`）

1. 读 manifest + 当前 vault 的 entries；`rel` 已不存在的条目直接判废。
2. 逐条校验：`entry.mtime == note.mtime`、版本一致、`content_hash` 与 manifest 一致。不匹配的笔记标记为待重算。
3. 只对「新 / 变化 / 无条目」的笔记调 `read_body`（state 里优先复用 body cache）。
4. 用「缓存 aliases + 新读正文的 aliases」重建名字表，计算 `trie_hash`。
5. `trie_hash == manifest.trie_hash` → 热身路径：未变笔记直接由条目还原 `NoteScan`，变化笔记现场 scan，然后统一 `assemble`。
6. 否则全量：读全部正文，`LinkGraph::build` 同款扫描，重写全部条目。

`assemble` 与全量构建共用：出链拼接；反链按 `(target, source)` 首次出现去重；未链接提及按来源顺序应用 `MAX_MENTIONS` 上限；最后排序/截断。扫描阶段不再提前 cap，重放顺序与旧实现一致，所以结果逐字节等价。

## 失效矩阵（都回退全量，不会给出错误结果）

| 情况 | 处理 |
|---|---|
| manifest/条目 JSON 损坏、版本不符 | 丢弃条目（或整目录重写），全量 |
| 单篇 mtime 变化 | 只重算该篇（热身） |
| 标题 / alias 改动（名字表变） | `trie_hash` 不等 → 全量 |
| 新增笔记 | 无条目 → 读出后名字表变 → 全量 |
| 删除笔记 | 条目 rel 不在 vault → 全量并清旧文件 |
| 切换 vault | 不同 `<vault-key>` 目录，互不读取 |
| 笔记不可读 | 与全量构建一样跳过该篇正文 |

## 启动预载

`step_vault_scan` 安装 vault 后调用 `preload_links_cache()`：只有「每篇都有有效条目 + trie_hash 匹配 + vault_sig 匹配」时才直接从缓存组装 `LinkGraph`（0 次正文读取）；否则什么都不做，等 `ensure_links()` 走增量/全量。

刚保存的笔记 mtime 可能是上次扫描的旧值，因此校验前对「最近 30 秒内修改 / mtime 未知」的笔记重新 `stat`（与 body cache 的 `BODY_CACHE_RECENT_NS` 规则一致）。

## 基准（`bench_full_vs_warm_vs_single_change`，debug，2000 篇小笔记）

```
B2LINKS cache bench: notes=2000 full=1.108s warm=298.9ms single=271.6ms
```

- 全量 1.108s → 热身 0.299s（约 3.7×）→ 单篇变化 0.272s（约 4.1×）。
- 热身时间主要花在读取/反序列化 2000 个条目文件；正文更大、走 SMB 时全量优势更明显。
- 运行：`cargo test --release --bin runenote links::links_cache::tests::bench -- --ignored --nocapture`。

## 测试

- links_cache：首次全量 → 二次热身零读取；单篇变化只读 1 篇且与全量等价；损坏条目、版本变化、删除、新增、alias 变化、双 vault 隔离、0600 权限、预载不读正文、不可读笔记、基准。
- links 原有 16 条测试（+1 ignored 性能探针）全部保持通过；全量测试套件：`1074 passed / 8 ignored`（2026-12-22，本 worktree）。

## 文件所有权 / 合并点

- 改动：`src/links.rs`（抽出 `ScanContext`/`NoteScan`/`assemble`，新增 `#[path = "links_cache.rs"] pub mod links_cache;`，`OutgoingLink`/`LinkKind` 加 serde derive）、新增 `src/links_cache.rs`、`src/state.rs`（`link_cache_dir`、`ensure_links`、`request_links_build`、`preload_links_cache`、`LinkBuildOutcome.cache`、测试）、本文件、`CHANGELOG.md`。
- 未改 `vault.rs` / `app.rs` / `main.rs` / `Cargo.toml`（无新依赖）。
- `src/state.rs` 的合并点：links 区段（`ensure_links` / `request_links_build` / `poll_link_build` / `step_vault_scan` 的 preload 调用）。
- 不 commit、不推远端。
