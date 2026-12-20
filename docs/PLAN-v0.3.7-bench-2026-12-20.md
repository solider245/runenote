# v0.3.7 小批：真实语料 bench + 软链接安全 + 粘贴反馈（2026-12-20）

> 基线：`main@032d1fc`（v0.3.6 热修复已发布，P16 已装 0.3.6；omarchy/mac/Hub 仍 0.3.5）。
> 用户 2026-12-20 确认：建测试文件夹；可测本地网关但**必须免费模型**；不想投入太多精力，达到日常随手用的程度（类似 quiet.md）即可。

## 目标

1. 修 `sync.rs` walker 的软链接越界（与 `vault.rs` 扫描规则对齐），避免 bench/软链接把 vault 外文件同步出去。
2. 建独立真实语料 bench 文件夹并实测：`~/AlmaProjects/runenote-bench/`（`vault` 硬链接自 `~/notes` 8,314 篇 / 119MB，独立 `app`、临时本地 Hub），绝不碰真实 `RuneVault` 和生产 Hub 8787。
3. 轻量优化图片粘贴反馈（编辑模式插 Markdown 后 toast 提示预览 + 焦点/光标），不过度设计。

## 并行 lane（文件所有权互斥）

| Lane | 模型 | 任务 | 文件所有权 |
|---|---|---|---|
| L1 `sync-symlink` | SubQ | `sync::walk_syncable` 用 `symlink_metadata`；根 canonical；外部/坏软链接跳过，内部软链接按 vault 扫描规则跟随且目录 visited 去重防环；`sync.ignore` 仍生效；加测试（外部目录/文件软链接不上传、内部软链接、循环、坏链接、正常/附件） | `src/sync.rs`, `docs/SYNC-DEPLOY.md` |
| L2 `real-bench` | SubQ | `scripts/bench-real-vault.py`：从 `~/notes` 镜像 `.md`（默认 `hardlink`，只读风险提示；失败回退 copy）到 `~/AlmaProjects/runenote-bench/vault`；独立 `app/config.json`（vault_path、AI base `http://127.0.0.1:3435/v1`、model 免费 `bj-magpie/usa-magpie/openrouter/prime-intellect/intellect-4:free`、api_key 默认 local 占位）；可选 `--bin`（默认当前安装 release 二进制）；本地临时 `runenote serve` 127.0.0.1 随机端口+临时 data 测首轮/无变更 sync；实测 home 冷/热、search scene、check-note --all、sync 耗时/RSS；AI 用本地 magpie 免费模型做一次 HTTP 冒烟并记耗时（不打印/不写真实 key）；写 `docs/BENCH-real-vault-2026-12-20.md` 与 bench README；清理临时 Hub/进程但保留 bench 文件夹+app 配置（sync 最终 enabled=false） | `scripts/bench-real-vault.py`, `docs/BENCH-real-vault-2026-12-20.md`（+ 创建 `~/AlmaProjects/runenote-bench/**`） |
| L3 `paste-feedback` | OpenRouter | 粘贴图片成功后 toast 更明确（含 `assets/pasted-…` + 切预览提示）；确保编辑器/草稿/磁盘三处都包含新链接、焦点/光标落到插入后；补测试（unfocused root + focused editor，editor.text/draft/disk 一致；toast 文本）；不改粘贴去重语义 | `src/state.rs`, `src/view/mod.rs` |

## 验证门槛

- L1：新增 symlink 越界/内部/循环/坏链测试；现有 sync/hub 测试全过；`cargo check` 0 warnings。
- L2：脚本真实跑完一次并把数字写进报告；确认硬链接数量/大小与 `~/notes` 一致（8314 md / 119M）；不修改 `~/notes`（只读测试）；不碰 RuneVault、生产 Hub 8787；bench 文件夹可复用；AI 响应真实返回或如实记录失败/耗时；清理临时进程。
- L3：新增/现有粘贴测试全过；无新增依赖/unsafe。
- 合并后 clean check + 全量 `cargo test` + `scripts/run-acceptance.sh`；视结果发 v0.3.7 并把三端 + Hub 从 0.3.5/0.3.6 统一到 0.3.7（P16 0.3.6 也升）；台账记录。

## 回退

- 回退点：`rollback/pre-v0.3.7-20261220`（`032d1fc`）；保留 v0.3.6 tag/Release/R2 与各机旧二进制（P16 previous=0.3.5；Hub/omarchy/mac 仍旧 0.3.5）。


## 执行结果（2026-12-20 13:5x）

- 3 条 lane 全部合并；`cargo check` 0 warnings；`cargo test --bin runenote` **682 passed / 4 ignored**（+10 新测试）；`scripts/run-acceptance.sh` 全绿（235 秒）。
- L1 sync symlink：外部/坏链接跳过、内部链接单次/防环，9 新测试全过，docs/SYNC-DEPLOY §7.1。
- L2 real bench：`~/AlmaProjects/runenote-bench/{vault,app,README.md}` 保留；报告 `docs/BENCH-real-vault-2026-12-20.md`；源 `~/notes` 0 变化；本地临时 Hub/hub-tmp 已清；免费模型 AI 200 9.57s。
- L3 paste feedback：toast + 三处同步 + 焦点/光标；预览模式不切编辑；paste 相关测试全过。


## 发布结果

- v0.3.7 tag `5c1e86e`；Release run `50588943489` success；R2 latest sha `f492aeb9…`；assets Linux `2388919d…` / mac `f66924bf…` / Windows `2b4f2c9c…`。
- Hub + omarchy/mac/P16 全部 0.3.7（omarchy/mac previous=0.3.5、P16 previous=0.3.6）；mac/P16 sync seq28 skipped17，omarchy seq28 skipped15；新备份 `140922` 上传 R2 sha `3a0d3140…` 一致。
- 遗留：omarchy 本地缺 `templates/daily.md`、`空.md`（Hub 有、manifest 记录 17）；本批未重跑更新点击 E2E（直接换二进制 + 指针 + sync 验证）。


## 追加修复（2026-12-20 14:3x，main 未发版）

- omarchy 缺失的两篇经确认是本地缺失（Hub 默认 `hub_delete=false` 不自动补回，属既有语义）；已从 Hub 原样手工补回，三端 17 文件一致，无源码改动。
- bench config 完整 schema 修复（`scripts/bench-real-vault.py`；omarchy/P16 bench app 更新）。
- P16 实际数据只读测试：`check-note --all` 11.0s、GUI 窗口 527ms、侧栏扫描 8314 条 445ms；截图 `out/gui/v0.3.7-real-p16/`。
