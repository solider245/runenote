# Lane 3 · vault-cache：元数据扫描持久缓存 + 启动 stale-while-revalidate（2026-12-22）

主线计划：`docs/PLAN-2026-12-22-performance-100x.md`。本 lane 只改契约列出的文件：

- `src/vault.rs`：`ScanSession` 顺带收集 size；`scan_with_sizes` / `finish_with_sizes`。
- `src/vault_cache.rs`（新增）：快照格式、读写校验、diff、后台重扫。
- `src/state.rs`：启动 / vault 安装 / refresh / switch 区域 + 测试。
- `src/app.rs`：后台 rescan 的 poll hook。
- `src/main.rs`：`mod vault_cache;`。
- 本文档 + `CHANGELOG.md` 一行。

## 目标

大库（尤其 SMB 挂载，如 wow 的 8126 篇）启动时不再让 UI 等完整目录遍历：先秒开上次的元数据快照，后台重扫再合并变化。vault 目录里的 Markdown 仍是唯一真源，缓存只是可删可重建的派生数据。

## 设计

### 快照（`src/vault_cache.rs`）

```jsonc
{
  "version": 1,            // CACHE_VERSION：格式/扫描规则变了就丢旧缓存
  "vault_key": "…",        // state::vault_index_key(root) 的 16 位 sha256 前缀
  "saved_at": 1766…,       // unix 秒，仅诊断
  "signature": 1234…,      // 与 state::scan_signature 完全相同的指纹
  "notes": [{ "rel": "a/b.md", "mtime": 1766…, "size": 42 }],
  "dirs": ["a", "a/b"]
}
```

- 路径：`app_dir/vault-cache/<vault_key>.json`，永远在 vault 之外，不参与同步。
- 写入：`vault::write_file_atomic` 原子写，Unix 下 0600。
- `signature` 的算法与 `state::scan_signature` 一致（`(rel, mtime_nanos as u64, size)` 排序后 `DefaultHasher`），并有测试断言两者相等。因此热启动可以直接拿它当 `vault_sig`，不必为了外部修改检测再走一遍目录。
- 读取校验：文件大小上限 256MB → JSON 解析 → `version` → `vault_key` 与当前 vault 匹配 → 条目结构（相对路径、无 `..`、有序无重复）→ 重算签名与记录值一致。任一失败返回 `CacheLoad::Invalid(原因)` 并回退全扫，日志只写原因。
- vault 绑定：文件名与内容都用同一 `vault_key`，所以 A 库的缓存永远不可能被装进 B 库。

### 启动流程（stale-while-revalidate）

`app.rs` 的首帧后 vault 加载改为 `AppState::begin_vault_load`：

1. 有有效缓存 → 立即 `install_scanned_vault`（notes/dirs、`vault_sig`、搜索结果、视图、embedding、welcome/上次笔记 tab）+ 记录 `last_scan` 耗时（毫秒级），再 `spawn_rescan` 在独立线程完整走一遍。
2. 无缓存 / 缓存无效 → 走原有按帧预算的 `ScanSession` 全扫（UI 仍可显示进度）。

后台线程用 `vault::scan_with_sizes`，结果经 channel 交给 `poll_vault_rescan`：

- 任务携带创建时的 `vault_generation`；切换 vault / 手动 refresh / 再次安装都会让代次前进，旧结果直接丢弃（不串库）。
- `vault_cache::diff` 对比已装内容与新扫描：新增 / 删除 / 修改（mtime 变）/ 目录增删。重命名表现为一删一增。
- 无变化：只更新 `vault_sig` 和快照时间，不刷新 UI。
- 有变化：保留仍存在笔记的 body cache、清预览缓存、`set_contents`（顺带丢弃 tree_index）、代次 +1、刷新搜索 / git / 链接图失效 / 反链、记录扫描摘要，并把新快照写回缓存。
- `app.rs` 在重扫期间以 100ms 的 wake 轮询（不强制重绘），扫描本身仍在自己的线程。

### 缓存写入点

- 首次/回退全扫完成（`step_vault_scan`）。
- 启动后台重扫完成（合并后）。
- `refresh_vault`（外部修改刷新）也改用一次 `scan_with_sizes` 同时得到指纹与快照，省掉原来第二次目录遍历。
- 无头场景渲染（`--scene` / `--snap`）不读也不写缓存，快照输出保持确定性。

## 基准（本机，debug 构建，本地磁盘）

`vault_cache::tests::warm_cache_read_is_fast_and_beats_a_cold_scan`（2000 篇合成库，17×5 层目录）：

```
vault-cache bench: cold scan 37.030779ms vs warm load 15.870247ms (2000 notes)
vault-cache bench: cold scan 34.221304ms vs warm load 22.440455ms (2000 notes)   // 复跑
```

（两次运行：冷扫 34–37ms，热启动 16–22ms，debug 构建、本地盘。）

- 冷扫 = 完整目录遍历 + 每篇 stat；热启动 = 读一个约 200KB 的 JSON + 校验签名。
- 本地盘上两者都很快；在 SMB 上冷扫的成本是每个条目的网络往返（8k 篇是秒到分钟级），热启动仍是一次小文件读取，与库大小基本线性于解析而非 IO。
- 测试同时断言：`warm < 200ms`（验收目标）、`warm < cold`、且恢复出的 notes 与扫描结果逐一相等。

## 测试

- `src/vault_cache.rs`：快照往返 + 签名与 `scan_signature` 一致；缓存只属于一个 vault；损坏 / 旧版本 / 签名不符回退；diff 计数；冷扫 vs 热启动基准。
- `src/state.rs`：
  - `warm_vault_cache_installs_immediately_then_rescan_merges_changes`：预热后第二次启动无 scan session、先出旧列表，后台重扫合并增删。
  - `corrupt_vault_cache_falls_back_to_the_full_scan`。
  - `vault_switch_discards_the_old_vaults_rescan_and_its_cache`：切换后旧重扫被丢弃，新库不串入旧笔记。
- 全量：`cargo check --bin runenote --tests` 0 warnings；全量测试 **1078 passed / 8 ignored / 0 failed**。

## 遗留与合并点

- 启动时缓存命中后，`last_note` 若已在外部被删，会先尝试打开失败一次（toast），重扫后消失；未特殊处理。
- `flush_pending_vault`（无头场景 / 测试用）仍是同步全扫，不走缓存，以保持确定性。
- 与链接 lane（`state.rs` 的 links 区段）无函数重叠：本 lane 只在启动 / vault 安装 / refresh / switch 区域改动，`CHANGELOG.md` 一行由主线合并。
- 不 commit、不推远端。
