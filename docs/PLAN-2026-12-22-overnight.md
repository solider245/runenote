# RuneNote 夜间并行计划（2026-12-22 · 四件事 → 六条 lane）

日期：2026-12-22（用户睡前批准「四个，写入计划，开最大并行，记得加测试和验收」）
基线：`main@f40cb21`（v0.5.1 已通过验收，未发版）

## 四个目标

1. **v0.5.1 收口与发布**：修 `vault.rs` `tree_index` 缓存失效 bug → 复核 → 打 tag/Release/R2/三端+wow 落机。
2. **Hub 干净镜像 + 手机/外网入口**：从 NAS `/vol2/1000/notes/Obsidian`（8128 md）重建干净 Hub，替换旧的 8033 混合数据；提供 token 保护的手机/外网入口；可回滚。
3. **同步/备份失败告警与状态可见性**：同步失败在状态栏/设置可见、记录最后错误与连续失败、可选 Telegram 告警；Hub 备份/异地备份失败要有状态/告警。
4. **其余 backlog**：多笔记 P1 遗留（自动附带节流、检索关键词 AND 回退）、整库 embedding 索引可断点/限速工具、P2 虚拟视图新建/编辑表单。

## 并行 lane 划分（六条，独立 worktree；lane 不 commit/不推远端）

| Lane | 线程 | worktree / branch | 文件所有权（只改这些） | 交付 / 验收 |
|---|---|---|---|---|
| A `vault-index` | 见开线程记录 | `runenote-wt-v22-vault` / `feat/v22-vault-index` | `src/vault.rs`、`src/state.rs`（仅 `refresh_vault` 及其测试附近）、`docs/PLAN-v0.5.1-vault-index-fix-2026-12-22.md`、`CHANGELOG.md`（仅加一行） | 缓存随 notes/dirs 替换失效；回归测试：先读 `tree_index` → refresh 新增/删除笔记 → 索引反映新内容且不越界；check 0 warnings、全量测试、`git diff --check` |
| B `sync-status` | 见开线程记录 | `runenote-wt-v22-sync` / `feat/v22-sync-status` | `src/state.rs`（仅 SyncState / sync 状态函数与测试）、`src/sync.rs`（只读补充/测试）、`src/app.rs`（仅 sync 结果处理区域）、`src/view/mod.rs`（仅 status_bar）、`src/view/settings.rs`（仅同步中心区块）、`docs/PLAN-v22-sync-status-2026-12-22.md`、`CHANGELOG.md`（仅加一行） | 失败状态可区分（status_short/错误摘要/连续失败/最后成功时间）；状态栏 chip 显示失败态+tooltip；设置同步中心显示最后错误+重试；可选 Telegram 失败告警且不刷屏；成功清除错误；单测 + headless 渲染断言；全量测试 |
| C `hub-mirror` | 见开线程记录 | `runenote-wt-v22-hub` / `feat/v22-hub-mirror` | 新增 `scripts/deploy/hub-rebuild.sh`（或 `.py`）、`scripts/deploy/hub-backup.sh`（仅备份/告警必要处）、测试脚本、`docs/SYNC-DEPLOY.md`、`docs/PLAN-v22-hub-mirror-2026-12-22.md`、`CHANGELOG.md`（仅加一行）；NAS 上只动 Hub 数据/备份/服务 bind，不碰 `hub.token`/二进制/用户笔记 | dry-run + 测试；备份旧 hub；从 `/vol2/1000/notes/Obsidian` 重建干净数据并验证 `/health` notes≈8128、无旧混合测试笔记；token 保护下 LAN（手机）可达；外网入口按现状选最安全可行方案（有 cloudflared/隧道才接，否则写明未开放原因）；清三端旧 sync-state 前先备份；回滚路径明确；备份/异地备份失败可见/告警 |
| D `ai-leftovers` | 见开线程记录 | `runenote-wt-v22-ai` / `feat/v22-ai-leftovers` | `src/state.rs`（仅 AI 检索/自动附带/send_ai 相关函数与测试）、`src/search.rs`、`src/ai.rs`（仅测试必要时）、`docs/PLAN-v22-ai-leftovers-2026-12-22.md`、`CHANGELOG.md`（仅加一行） | 自动附相关笔记做节流/缓存（同一签名短时间内不重复全库校验，vault 变更后失效）；检索 AND 无命中时回退 OR 加权/标题加分（有命中保持原语义）；测试覆盖节流与回退；全量测试 |
| E `embed-cli` | 见开线程记录 | `runenote-wt-v22-embed` / `feat/v22-embed-cli` | 新增 `src/embed_cli.rs`、`src/embed.rs`（必要处）、`src/main.rs`（模块/help/dispatch 仅新增）、`docs/PLAN-v22-embed-cli-2026-12-22.md`、`CHANGELOG.md`（仅加一行） | `runenote embed-index` 子命令：`--status`/`--dry-run`/`--limit N`/`--batch N`（若接口支持）/`--json`，可断点续跑、显示已建/待建/请求数估算、key 不打印、默认不发真实请求除非显式 `--apply`（或按现有约定）；mock HTTP 单测；不实际烧 8128 次免费额度；全量测试 |
| F `views-ui` | 见开线程记录 | `runenote-wt-v22-views` / `feat/v22-views-ui` | `src/view/sidebar.rs`（视图区表单/按钮）、`src/state.rs`（仅 views 表单/编辑函数与测试）、`src/views.rs`（必要处）、`docs/PLAN-v22-views-ui-2026-12-22.md`、`CHANGELOG.md`（仅加一行） | 侧栏「视图」支持新建/编辑/删除（名称/查询/文件夹/标签），写 `.runenote/views.json`（0600 原子写），校验空名/重复；表单 key 稳定、可键盘操作；测试覆盖增改删/持久化/错误提示；全量测试 |

> 说明：B/D/F 都可能动 `src/state.rs`（不同区段），合并时若出现文本冲突由主线解决；禁止跨区改别人区域。`CHANGELOG.md` 每 lane 只追加一行，主线合并。

## 主线流程

1. 先启动六条 lane（A 尽快回报；C 涉及 NAS 需先备份再 apply）。
2. Lane A 回报后主线立刻复核、合入、跑全量测试+acceptance，然后走 v0.5.1 发布流程（tag → CI → `check_release_assets` → R2 → Hub/omarchy/mac/P16/wow；Hub 二进制升级等 C 完成其数据重建后再做，避免互相重启）。
3. B/C/D/E/F 回报后逐条主线复核/合并；每条合入后主线跑相关测试；全部合入后跑一次全量测试+acceptance+guardrails，更新 CHANGELOG/ROADMAP/台账。
4. 任何 lane 失败/阻塞：主线记录原因，不阻塞其他 lane；C 涉及生产数据失败则自动回滚到备份并报告。
5. 收尾：归档已完成线程、移除 worktree/分支、写 EdgeEver 台账（涉及 NAS/机器改动）。

## 测试与验收总纲

- 每条 lane：`RUSTUP_TOOLCHAIN=1.99.1 CARGO_TARGET_DIR=$PWD/target cargo check --bin runenote --tests`（0 warnings）+ 全量 `cargo test --bin runenote` + `git diff --check`（脚本 lane：dry-run + 测试脚本 + shellcheck 如可用）。
- 主线合并后在 main 复跑全量测试 + `scripts/run-acceptance.sh` + `scripts/guardrails.sh`。
- 所有输出/日志不得出现明文 key/token；不覆盖真实 vault 笔记；机器改动留备份与回滚命令。

## 回滚

- 代码 lane：独立 branch/worktree，未合入可丢弃；合入后主线 commit 可 revert。
- Hub：重建前 tar 备份到 `/vol2/1000/runenote-hub-backups/`，失败恢复旧 hub 目录并重启服务；旧备份保留不删。
- 三端 sync-state：清前复制为 `sync-state.json.bak-<timestamp>`。
- 发布：v0.5.1 tag/旧指针保留 previous=0.5.0；Hub 旧二进制按脚本备份。


## 执行结果（2026-12-22 05:1x）

- **六条 lane 全部完成合入并归档**：vault-index（`88b99f5`，经 `e317794` 合并）、sync-status（`ef8c31d`）、hub-mirror（`8cedda5`，经 `3688f01`）、ai-leftovers（`51c8017`）、embed-cli（`97e715b`，经 `8b0aa10`）、views-ui（`45ca748`）；worktree/分支/线程均已清理归档。主线修正 search OR 回退测试矛盾（`1139d96`）。
- **v0.5.1 已发布并落机**：tag `94283aa` / commit `7ceb100`；Release run `50896220920` success；assets sha Linux `ad623e84…` / mac `63693a7f…` / Windows `e833b693…`；`check_release_assets.sh 0.5.1` 全过；R2 latest sha `07ce5c6d…`。Hub 0.5.1（旧二进制 `runenote.bak-20261222-051612`；数据 8128 篇干净镜像、bind 0.0.0.0:8787）；omarchy/macmini/P16/wow 均 0.5.1（current=0.5.1 / previous=0.5.0）；wow 冒烟 5/5 PASS。
- **验收**：check 0 warnings；全量 **1070 passed / 8 ignored**；acceptance 全绿（495 秒）；guardrails OK；Hub 重建集成测试 4/4；go/no-go 全部通过。
- **遗留**：Hub 外网入口已补配（Tailscale 客户端同步 + hub.565600.xyz Cloudflare Tunnel+Access）；整库 embedding 索引未全量跑（CLI 就绪，避免烧免费额度）；布局自定义增强/旧副本清理等仍在 `docs/plans.md`。
