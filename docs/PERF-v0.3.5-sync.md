# L3 sync-incremental — v0.3.5 增量同步哈希报告（2026-12-20）

> Lane L3 · 基线 `main@1f0dc42`（v0.3.4）· 只改 `src/sync.rs`（+ 本文档）。
> 不加依赖、不用 `unsafe`、不改同步协议语义、不碰真实 vault / 生产 Hub / 8790。
> 环境：Omarchy Linux（KVM），Xeon E5-2698B v3 8 vCPU，约 12.4 GB RAM，
> `RUSTUP_TOOLCHAIN=1.99.1`，debug 构建，页面缓存热。

## 0. 结论（TL;DR）

- 旧行为：每轮 sync 都由 `local_files_with()` 读取并 sha256 整个 vault；Hub 模式一轮还会扫描
  两次（`apply_changes()` 与推送阶段各一次 `local_map()`）。500 篇 / 5.5 MB 的无变更轮即
  **1.8–2.4 s**。
- 新行为：`sync-state.json` 额外记录每个本地文件的 `sha256 + size + mtime_ns`。仅当
  manifest 干净、三者也与当前文件完全一致时复用 sha，否则一律回退到完整读取 + 哈希。
- 500 篇 / 5.5 MB 无变更轮：**1,817–2,376 ms → 58–95 ms**（约 **96–97%** 减少，25–31×）。
  同一棵树、只切换 `sync.rs` 的两个二进制对比，详见 §4。
- 正确性：`cargo test sync::` **60 passed**（原有 45 + 新增 15），覆盖未变命中、同大小改动、
  保留 mtime 的 size 改动、mtime 回退、新建/删除/重命名、附件、损坏 manifest、`.bak`、
  旧 manifest、S3 mock 与本地临时 Hub 的两轮/三轮同步、远端变更下载与冲突副本。

## 1. 数据结构与旧流程（优化前）

`SyncManifest`（`sync-state.json`）：

```json
{
  "last_sync": 1766...,
  "hub_seq": 501,
  "files": { "Inbox/a.md": { "sha256": "…", "last_synced_mtime": 1766... } }
}
```

`SyncFile.last_synced_mtime` 只有**秒级** mtime，且没有 size；它既不能安全地判断「文件没变」，
也没有保存读取时对应的 stat。于是每轮：

1. `sync_vault_with()`（S3）→ `local_files_with()`：walk 全 vault，对每个文件
   `fs::read` + `sha256_hex`。
2. `sync_hub_vault()`（Hub）→ `apply_changes()` 先 `local_map()`，推送阶段再
   `local_map()`；`local_map()` 同样落到 `local_files_with()`，所以一轮**两次**全量读取/哈希。
3. 哈希结果只用于本轮比较；下一轮从 manifest 拿不到可复用的依据，只能重来。

`local_files_with()` 同时服务 S3 与 Hub，是唯一的本地扫描入口；`hub.rs` 只通过它读本地文件。

## 2. 实现（只改 `src/sync.rs`）

### 2.1 manifest 新字段

```json
"local_cache": {
  "Inbox/a.md": { "sha256": "…", "size": 1234, "mtime_ns": 1766...000000000 }
}
```

- `CachedFileMeta { sha256, size, mtime_ns }`，`#[serde(default)]`；旧 manifest 没有该字段时
  解析为空表，行为与原来完全一致。
- `mtime_ns` 为 UNIX 纪元起的**纳秒**有符号整数；`0`、负数、缺失、读取失败都不算命中。
- 条目随 `files` 一起被 `prune_manifest()` 清理，不会比文件条目活得更久。

### 2.2 命中条件（全部满足才复用 sha）

1. manifest 里有同名 `files` 条目，且 `files[rel].sha256 == local_cache[rel].sha256`
   （`LocalShaCacheGuard::install` 安装时过滤；不一致直接丢弃）；
2. `local_cache[rel].sha256` 非空；
3. 当前 `metadata.len() == local_cache[rel].size`；
4. 当前 `mtime_ns == local_cache[rel].mtime_ns`（精确相等，不比较「更新/更旧」）；
5. metadata 可读、mtime 为正数。

任何一条不满足 → 走原来的完整 `fs::read` + `sha256_hex`，并把结果写回本轮缓存。

### 2.3 保守处理

- **改动 / 同大小改动 / mtime 回退 / size 变化 / 新建 / 重命名**：stat 不相等 → 重新哈希。
- **删除**：文件不在扫描结果里；旧条目在 `prune_manifest()` / `refresh_local_cache()` 中删除。
- **冲突**：冲突副本本来就不是 syncable；原文件条目只在最终 manifest sha 与磁盘 stat 都一致时保留。
- **附件**：`assets/**` 走同一个扫描器，规则相同（含 8 MiB 上限判断）。
- **下载 / 远端变更**：Hub 拉取写入后 manifest sha 变成远端 sha，旧缓存条目因 sha 不一致被丢弃；
  下一轮最多多哈希一次。S3 路径在写盘后重新 stat，若稳定则直接缓存新内容。
- **S3 上传前**：始终重新读取字节；若命中的缓存 sha 与远端 sha 不同，先重读本地再决定
  Upload/Download/Conflict，避免把过期 sha 记进 manifest 或上传错字节。
- **损坏 / 缺失 manifest**：`load_manifest()` 仍回退 `SyncManifest::default()`（空缓存）。
- **`.bak`**：`save_manifest()` 的备份行为未变；`.bak` 可被 `load_manifest()` 手动读取，
  但同步不会自动切换到旧 `.bak`（旧 `hub_seq` 可能回退，保持现有语义更安全）。
- **写回策略**：`refresh_local_cache()` 只保留同时满足「sha == 最终 manifest sha」且
  「当前 size+mtime_ns == 记录值」的条目；本轮验证过的 stat 优先，否则才考虑旧条目。
- **Hub 衔接**：`hub.rs` 不在本 lane 的修改范围，因此 `sync_hub_cached()` 在调用
  `hub::sync_hub_vault()` 前后安装/移除一个线程局部缓存；Hub 引擎同步运行在同一线程，
  其两次 `local_map()` 都能命中。缓存只在 `run_sync_cli()` 与 `spawn_sync()` 的 Hub 分支启用。

### 2.4 统计字段

`SyncReport` 新增（不进入 `SyncCliOutput`，`--json` 字段与协议不变）：

| 字段 | 含义 |
|---|---|
| `hashed` | 本轮真正重新计算 sha 的唯一文件数 |
| `skipped_hash` | 复用缓存 sha、从未哈希的唯一文件数（Hub 一轮扫描两次也只计一次） |
| `hashed_bytes` | 上述 `hashed` 文件读取的字节数 |

## 3. 测试

命令：

```bash
RUSTUP_TOOLCHAIN=1.99.1 CARGO_TARGET_DIR=/home/solider245/AlmaProjects/runenote/target \
  cargo test sync::
```

结果：**60 passed, 602 filtered out**（原有 45 个全过）。

新增 15 个测试：

| 测试 | 覆盖 |
|---|---|
| `manifest_roundtrip_preserves_local_cache` | 新字段 save/load 往返 |
| `old_manifest_without_cache_fields_loads_with_empty_cache` | 旧 manifest 无新字段 → 空缓存 |
| `corrupt_manifest_falls_back_to_default_and_bak_is_a_manual_fallback` | 损坏 JSON → 默认；`.bak` 可用；`.bak` 也损坏 → 默认 |
| `cache_reuses_unchanged_file_hash_without_reading` | 未变文件命中，缺条目文件仍哈希 |
| `cache_misses_on_same_size_content_change_with_new_mtime` | 同大小、mtime 更新 → 哈希 |
| `cache_misses_when_mtime_is_preserved_but_size_changes` | 保留 mtime、size 变化 → 哈希 |
| `cache_misses_when_mtime_rolls_back_after_rewrite` | 重写后 mtime 回退 → 哈希 |
| `cache_ignores_entries_that_disagree_with_the_manifest_sha` | 缓存 sha 与 manifest sha 不一致 → 不命中 |
| `cache_never_matches_empty_or_zero_fields` | 空 sha / 0 mtime → 不命中 |
| `cache_handles_new_deleted_and_renamed_files` | 新建/删除/重命名 + 缓存随 manifest 清理 |
| `cache_covers_image_attachments` | `assets/**` 图片命中/失效 |
| `s3_mock_second_round_reuses_cache_and_still_uploads_changes` | S3 mock：第二轮 stat-only；同大小修改仍上传 |
| `hub_rounds_reuse_persisted_cache_and_keep_content_in_sync` | 本地 Hub：manifest 落盘重载后第二轮 cached；改 1 篇上传；另一 vault 拉取内容一致 |
| `hub_remote_change_is_applied_even_with_a_cached_local_sha` | 本地缓存命中时远端变更仍被下载 |
| `hub_conflict_with_a_locally_changed_file_keeps_the_local_copy` | 双方修改 → 冲突副本，本地内容不被覆盖 |

## 4. 实测（500 篇临时 vault + 本地临时 Hub）

### 4.1 环境与数据

| 项 | 值 |
|---|---|
| 二进制 | `target/debug/runenote`（debug，未 strip） |
| vault | 500 篇 + 根 `欢迎.md` = **501 个文件**，5,546,393 B（5.3 MiB），确定性生成（seed `20261220`），每篇 1–20 KB 中文内容 |
| Hub | 同版本 `runenote serve --bind 127.0.0.1:<临时端口> --data <临时目录> --token-file <临时文件>`，一次性数据目录 |
| app dir | 一次性目录，`config.json` 只含 `vault_path` 与 `sync.hub_url/hub_token` |
| 命令 | `runenote sync --vault <vault> --json`，读取 `duration_ms` |
| 轮次 | 第 1 轮全量上传；第 2 轮无变更；第 3 轮修改 5 篇后 |

**隔离方法**：本仓库同时有其他 lane 在改代码，直接比较「上午的旧 binary」会被 `hub.rs` 等并发
改动污染。因此先保存本 lane 的 `src/sync.rs`，临时换回 `HEAD` 版本构建一个 binary，再恢复并
构建第二个；两个 binary 除 `sync.rs` 外来自同一棵树。每个 binary 跑两轮独立基准（每次重新
生成 vault/Hub）。

### 4.2 结果

| 轮次 | 旧 `sync.rs`（ms） | 新 `sync.rs`（ms） | 说明 |
|---|---:|---:|---|
| 第 1 轮（501 上传） | 22,163 / 25,097 | 21,758 / 23,050 | 上传受 Hub 写放大影响，不是本 lane 指标 |
| **第 2 轮（无变更）** | **2,376 / 1,817** | **95 / 58** | **约 96–97% 减少（25–31×）** |
| 第 3 轮（改 5 篇） | 2,212 / 2,728 | 2,202 / 208 | 被 5 次 Hub PUT 主导，波动大，不作缓存指标 |

- 两轮无变更基准都 `uploaded=0, downloaded=0, skipped=501, conflicts=0, errors=[]`。
- 第 3 轮都 `uploaded=5, skipped=501`；内容由 §3 的单元/端到端测试校验，不靠耗时判断。
- 优化后 `sync-state.json` 的 `local_cache` 有 501 条；旧 manifest 为 0 条。
- manifest 体积：82,012 B → 174,283 B（pretty JSON，约 +184 B/文件；8k 篇约 +1.5 MB）。

### 4.3 如何测 cached 次数

1. 单元/端到端测试里读 `SyncReport.hashed` / `skipped_hash`（本 lane 的测试已断言，例如
   Hub 无变更轮 `hashed == 0`、修改 1 篇后 `hashed == 1`）。
2. 看 `sync-state.json` 的 `local_cache` 条目数（命中的前提，不等于本轮命中数）。
3. 对比连续两次 `runenote sync --json` 的 `duration_ms`：第二轮应显著低于第一轮的全量哈希成本。
4. `--json` 未新增字段，避免改变现有输出协议；需要计数时用测试或日志/调试器读 `SyncReport`。

复现要点（无需本 lane 的临时脚本）：

```bash
# 1. 临时 vault：生成 500 篇 1–20 KB 的中文笔记
# 2. 临时 Hub
target/debug/runenote serve --bind 127.0.0.1:18999 --data /tmp/rn-hub --token-file /tmp/rn-hub.token
# 3. app dir 的 config.json：vault_path + sync.hub_url/hub_token
RUNENOTE_APP_DIR=/tmp/rn-app target/debug/runenote sync --vault /tmp/rn-vault --json  # 第一轮
RUNENOTE_APP_DIR=/tmp/rn-app target/debug/runenote sync --vault /tmp/rn-vault --json  # 第二轮 cached
# 4. 改 5 篇后再跑第三轮
```

## 5. 限制与已知取舍

- **经典 mtime 取舍**：若文件内容改变但 size 与 nanosecond mtime 都被精确恢复（例如
  `touch -r`/备份工具保留时间戳），stat 无法与未变文件区分，可能漏一次同步。正常写入、
  `cp`、编辑器保存都会更新 mtime；同大小但 mtime 更新的改动已验证会同步。要彻底消除该风险
  只能每轮读取内容。
- 粗粒度 mtime 的文件系统（某些网络盘/FAT）会降低保护强度；Linux ext4 等为纳秒。
- Hub 远端下载后该路径的缓存会失效一次（`hub.rs` 写盘时无法回调本 lane 的缓存），下一轮多哈希一次。
- 只对 `run_sync_cli()` / `spawn_sync()` 的 Hub 路径启用；直接调用 `hub::sync_hub_vault()`
  的代码（部分测试）不经过缓存，行为与旧版一致。
- 统计字段不进入 `--json`；`SyncReport` 的既有字段与 `SyncCliOutput` 协议未变。
- 单机、热缓存、debug 构建；release 与冷盘数字会不同。共享 KVM 上波动可达 20–40%，
  因此 §4 给出两次测量而不是平均值。
