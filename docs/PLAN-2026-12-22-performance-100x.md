# RuneNote 100x 性能计划（2026-12-22）

基线：`main@4e75060`（v0.5.1）· 目标：搜索/链接/启动/打开笔记主路径量级提速（缓存命中 100–1000x，视觉首帧接近即时）+ 完整测试与 acceptance。

## 四条并行 lane（独立 worktree；lane 不 commit/不推远端）

| Lane | worktree / branch | 文件所有权（只改这些） | 交付与验收 |
|---|---|---|---|
| 1 `search-index` | `runenote-wt-v23-search` / `feat/v23-search-index` | `src/search.rs`、新增 `src/search_index.rs`、`src/main.rs`（仅模块注册/必要 CLI）、`Cargo.toml`/`Cargo.lock`（仅本 lane 可加依赖）、`THIRD_PARTY_LICENSES.md`、`src/state.rs`（仅搜索/索引相关函数 + 测试）、新增 `docs/PLAN-v23-search-index-2026-12-22.md`、`CHANGELOG.md`（一行） | 持久派生搜索索引：新建 `app_dir/search-index/`（SQLite FTS5 用 rusqlite bundled，或纯 Rust 持久倒排，需能增量更新/损坏自动重建、绝不写 vault、可随 vault 重建）；正文搜索/虚拟视图过滤命中走索引，保持现有 API 语义（含 CJK/大小写/无命中/片段/行号/max_hits，OR 回退）；首次建索引后台/按需，不等 UI；微基准对比旧线性扫描（8k 级合成库或 2k fixture），给出加速比；全量测试 + check 0 warnings |
| 2 `links-cache` | `runenote-wt-v23-links` / `feat/v23-links-cache` | `src/links.rs`、`src/state.rs`（仅 links 图构建/缓存/invalidate 相关 + 测试）、新增 `docs/PLAN-v23-links-cache-2026-12-22.md`、`CHANGELOG.md`（一行）；如新增纯模块放 `src/links.rs` 内或新增 `src/links_cache.rs`（告知主线） | 链接图持久化增量缓存：按 vault + note rel + 内容 hash/mtime 存每篇 outlinks/backlinks 到 `app_dir`（0600 原子写）；启动优先读缓存，后台只重算变化笔记；缓存损坏/版本变化/删除笔记/ vault 切换安全回退全量构建；与 `build_link_graph` 输出逐一等价；基准测试（全量 build vs warm/cache 命中/单篇变化增量）并断言明显加速；全量测试 |
| 3 `vault-cache` | `runenote-wt-v23-vault` / `feat/v23-vault-cache` | `src/vault.rs`、新增 `src/vault_cache.rs`（或放 vault.rs）、`src/state.rs`（仅启动/vault 安装/refresh/switch 区域 + 测试）、`src/app.rs`（仅后台 rescan poll 必要 hook）、`src/main.rs`（仅模块注册）、新增 `docs/PLAN-v23-vault-cache-2026-12-22.md`、`CHANGELOG.md`（一行） | 元数据扫描持久缓存 + 启动 stale-while-revalidate：把 notes/dirs 快照（含 mtime/size/scan 签名）写 `app_dir`，下次启动先秒加载缓存（UI 不阻塞等 SMB 全扫），后台异步 rescan 合并变化（新增/删除/重命名）并刷新 UI 状态；缓存损坏/旧版本回退全扫；vault 切换不串库；bench 对比冷扫 vs 热启动（目标热启动扫描 <200ms/缓存读取）；全量测试；不改变 vault 是唯一真源 |
| 4 `open-fast` | `runenote-wt-v23-open` / `feat/v23-open-fast` | `src/state.rs`（仅 `open_note`/preview/body cache/预取相关 + 测试）、`src/view/editor.rs`、`src/view/mod.rs`（仅打开/预览必要处）、新增 `docs/PLAN-v23-open-fast-2026-12-22.md`、`CHANGELOG.md`（一行） | 打开笔记视觉加速：首帧先出标签/标题/缓存正文/预览骨架，不在 UI 线程同步等大笔记预览；对超大笔记（≥阈值，例如 256KB）延迟/降级预览渲染并标记加载态，避免 455KB 切换 0.8–3s 冻结；后台预取最近/可见笔记 body（限并发，不影响输入）；保留现有 preview cache 语义与测试；加首帧/大笔记回归测试与可复现基线；全量测试 |

## 主线

1. 启动四条 lane（Savant 免费模型）；等回报后逐条复核/合并（`src/state.rs` 各区段冲突由主线解决，`CHANGELOG.md` 冲突主线合并）。
2. 合入后跑 main 全量 check + test + acceptance + guardrails；更新文档/ROADMAP/CHANGELOG 与基准数字。
3. 不自动发版；验收后向用户报告并决定是否打 v0.6.0。

## 红线

- 派生缓存全部放 `app_dir`，可删除/重建，不写入 vault，不参与同步；vault Markdown 仍是唯一真源。
- 不改现有用户数据和真实 vault；测试用临时目录；不打印 key。
- 不引入网络请求；新增依赖仅 `search-index` lane 可改 `Cargo.toml`/`Cargo.lock`（需 `cargo check` 全平台友好，优先 `rusqlite` `bundled`）。
- 不 commit、不推远端；完成后回传：改了什么 / 基准或测试数字 / 遗留与合并点。
