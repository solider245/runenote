# v0.3.5 性能 / 规模收口 + 插件运维（2026-12-20）

> 基线：`main@1f0dc42`（v0.3.4 已发布；三端 + 生产 Hub 0.3.4；`609 passed / 3 ignored`；Hub notes15/seq24；benchmark `docs/BENCH-v0.3.4.md`）。
> 用户 2026-12-20 确认按 v0.3.5 方向执行，明确要求「加大测试力度」。

## 目标

吃掉 v0.3.4 benchmark 暴露的最明显瓶颈（搜索内存、Hub 大 vault 写放大、sync 全量重哈希），补插件生命周期、快捷记录剪贴板模式与冲突清单工具；不新增真源/数据库、不改同步协议语义，不做 UI 大改。

## 并行 lane（文件所有权互斥）

| Lane | 模型 | 任务 | 文件所有权 |
|---|---|---|---|
| L1 `search-memory` | SubQ | 优化 8k 篇搜索内存/耗时：避免 `refresh_search` 把所有 body 克隆进临时 map/缓存；保留搜索语义与 body_cache 清理策略；实测前后对比（8k bench search 首帧/RSS） | `src/state.rs`, `src/search.rs`, `docs/PERF-v0.3.5-search.md` |
| L2 `hub-scaling` | SubQ | 优化 Hub 500+ 篇写入：`state.json` 每 PUT 全量重写导致超线性；要求保留 seq/history/崩溃恢复/旧客户端兼容；实测 500/2,000 篇首推耗时；加压力/重启/状态损坏测试 | `src/hub.rs`, `docs/PERF-v0.3.5-hub.md` |
| L3 `sync-incremental` | SubQ | sync 增量哈希：利用 manifest 的 size/mtime（+ sha 缓存）跳过未变文件；保守处理改动/同大小改动/删除/冲突/损坏 manifest 回退；实测小/大 vault 无变更 + 变更同步 | `src/sync.rs`, `docs/PERF-v0.3.5-sync.md` |
| L4 `plugin-lifecycle` | OpenRouter | `runenote plugins remove <id> [--dry-run] [--purge-data] [--json]`：安全删除插件文件并停用，默认保留 `plugin-data/<id>`，`--purge-data` 才删数据；不触碰主 `main.rs`（help 在 plugins.rs；主线补总帮助）；测试覆盖 | `src/plugins.rs`, `docs/PLUGIN-FRAMEWORK-PLAN-2026-12-19.md` |
| L5 `capture-conflicts` | SubQ | 1) `capture --clipboard`（mac pbpaste / Linux wl-paste|xclip|xsel / Windows PowerShell，支持 `RUNENOTE_CLIPBOARD_CMD` 测试注入；空/失败/超时安全报错；不抢 GUI）；2) 新 `src/conflicts.rs` + CLI `runenote conflicts [--vault] [--json]` 只读列出 `.conflict-*` 文件（不删）；3) 文档 `docs/QUICK-CAPTURE.md` | `src/capture.rs`, `src/conflicts.rs`(新), `src/main.rs`(仅接 conflicts/help), `docs/QUICK-CAPTURE.md` |

## 测试门槛（本批加严）

- 每 lane 新增针对性单测，必须覆盖正常/边界/失败/回退路径；不能只测 happy path。
- L1：搜索语义回归（中文、多词、空查询、max_hits、大小写？按现有语义）、body_cache 清理/刷新、8k bench **前后同命令对比数字**写入报告；不能牺牲正确性。
- L2：500 篇与 2,000 篇首推实测；Hub 重启后 seq/notes/history 正确；state/history 损坏或不一致时安全恢复/报错策略测试；并发/串行写入至少 100 篇压力；不丢协议字段。
- L3：未变更重跑、修改内容（含同大小）、删除、冲突、重命名、损坏/缺失 manifest 回退、`.bak` 恢复、远端变化/下载；不允许漏同步；对比无变更 scan/hash 次数或耗时。
- L4：remove dry-run 不删、正常删除停用保留 data、`--purge-data` 只删对应数据、非法 id/不存在/符号链接安全、JSON 输出；现有 plugins 测试全过。
- L5：capture `--clipboard` 注入命令成功/空/失败/超时、`--json` 与默认交互兼容；conflicts 列表空/嵌套/中文/非冲突忽略/`--json` 可解析；不删文件；现有 capture 测试全过。
- 合并后：`cargo clean -p runenote`、`cargo check` 0 warnings、全量 `cargo test`、`scripts/run-acceptance.sh`、secret scan；跑 `scripts/bench-vault.py` 关键项前后对比并记录。
- 通过后：生产 Hub/三端升级 0.3.5、更新 E2E（mac/P16）、备份/异地/恢复演练回归、发布 v0.3.5、台账。

## 回退

- 回退点：`rollback/pre-v0.3.5-20261220`（`1f0dc42`）；保留 v0.3.4 tag/Release/R2 与 Hub 旧二进制备份。


---

## 执行结果（2026-12-20 11:4x）

- 5 条 lane 全部合并；修了 1 个 test 构建 warning（sync.rs 测试 `mut`）；`cargo check` 0 warnings；`cargo test --bin runenote` **670 passed / 4 ignored**（+61 新测试）；`scripts/run-acceptance.sh` **全绿，228 秒**；secret scan 通过。
- L1 搜索内存：8,000 篇 search 峰值 RSS **361MB → 281MB（−22%）**，时间在噪声内未宣称加速（`docs/PERF-v0.3.5-search.md`）。
- L2 Hub 写入：500 篇首推 **31.6s → 6.5–7.0s**；2,000 篇 **200.8s → 24.7–30.9s**；journal + 周期快照，崩溃/重启/损坏/并发测试通过（`docs/PERF-v0.3.5-hub.md`）。
- L3 sync 增量哈希：500 篇无变更轮 **1.8–2.4s → 58–95ms（−96–97%）**；15 新测试（`docs/PERF-v0.3.5-sync.md`）。
- L4 plugins remove：新增 14 测试，plugins 61 passed；CLI 实测 dry-run 不删、真实删保留 plugin-data、`--purge-data` 才删。
- L5 capture/conflicts：capture --clipboard（注入/超时/空/失败）与 conflicts JSON 实测通过；新增 15 测试。
- 发布与落机：tag `v0.3.5`（`e4433eb`）；Release run `50577630858`；R2 latest sha `7f5dca90…`；Hub/三端均 0.3.5（Hub 旧备份 `bin/runenote.bak-20261220-115635`）；mac/P16 `0.3.4→0.3.5` 更新 E2E PASS；三端 sync seq24/0 conflicts；最新备份 `115756` 上传 R2 sha `b935e924…`；恢复演练 66 文件 sha 一致、/health notes15/seq24/version0.3.5。
