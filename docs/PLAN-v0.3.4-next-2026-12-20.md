# v0.3.4 真实使用 + 规模 + 插件实战（2026-12-20）

> 基线：`main@4d1b08b`（v0.3.3 已发布；三端 + 生产 Hub 0.3.3；592 tests / 3 ignored；Hub notes=15 / seq=24）。
> 用户 2026-12-20 确认按推荐方案执行：EdgeEver 真实发布测试笔记、R2 镜像先只做脚本 + mock/dry-run、验收后直接发布 v0.3.4。

## 目标

不再铺大功能；补齐真实使用、规模和插件实战的收口：大 vault 基准、AI-first 协议真正进 AI 面板、插件安装 + 发布实战、R2/S3 图片镜像脚本、备份/恢复自动化，并补 P16/Linux 真机验证。

## 并行 lane

| Lane | 模型 | 任务 | 文件所有权 |
|---|---|---|---|
| L1 `vault-bench` | SubQ | 8k+ 篇规模基准（合成临时 vault，只读真实 vault 抽样可选）：scan / 搜索 / 预览 headless / sync 耗时内存；写出可重复脚本和 `docs/BENCH-v0.3.4.md`，发现明显瓶颈报告并提出最小修法（不改核心，除非绝对安全且只改 `src/vault.rs`） | `scripts/bench-vault.py`, `docs/BENCH-v0.3.4.md` |
| L2 `ai-first-closure` | SubQ | AI 面板按当前笔记 frontmatter `kind` 注入协议提示；「检查当前笔记」动作调用 `check-note` 规则并生成检查/补全提示；「导出对话到笔记」把当前 AI 对话写成普通 Markdown 笔记 `AI对话/<stem>.md`（可同步、可带走）；加测试 | `src/ai.rs`, `src/check.rs`, `src/state.rs`, `src/view/right_panel.rs`, `src/view/mod.rs`, `docs/AI-FIRST-PROTOCOL.md` |
| L3 `plugin-install-publish` | SubQ | `runenote plugins add <dir> [--dry-run] [--enable] [--force]`：校验 plugin.json、安全复制到 app_dir/plugins/<id>、拒绝覆盖/越界；`edgeever-publish` 插件文档/健壮性检查（不真实发网）；测试 + docs | `src/plugins.rs`, `src/main.rs`, `examples/plugins/edgeever-publish/**`, `docs/PLUGIN-FRAMEWORK-PLAN-2026-12-19.md` |
| L4 `r2-assets-mirror` | SubQ | 标准库 Python 脚本 `scripts/deploy/assets-mirror.py`：读 S3/R2 配置（config.json 或参数/env），`push/pull/dry-run`，只镜像 `<vault>/assets/` 同路径，sha/size 校验；不修改 Markdown；manifest 仅 app_dir/plugin-data；本地 mock/单元测试 + `docs/ASSETS-REMOTE.md` 更新 | `scripts/deploy/assets-mirror.py`, `scripts/deploy/test_assets_mirror.py`, `docs/ASSETS-REMOTE.md` |
| L5 `backup-ops-automation` | OpenRouter | `scripts/deploy/hub-offsite.sh`（从 fnos-02 取最新备份 → 上传 R2 `notes-backup/runenote-hub/` → 回读 sha；入库 dry-run + `--apply` + 可选 install-timer）；`scripts/deploy/hub-restore-drill.sh`（最新备份恢复到临时目录、sha 对比、临时端口 health、清理）；docs/SYNC-DEPLOY 更新；本地 dry-run/静态测试 | `scripts/deploy/hub-offsite.sh`, `scripts/deploy/hub-restore-drill.sh`, `docs/SYNC-DEPLOY.md` |

## 主线（完成后做）

- 合并后 `cargo clean -p runenote`、check 0 warnings、完整 test、acceptance、secret scan。
- EdgeEver 真实发布验证：用 `edgeever-publish` 发一篇明确命名「RuneNote 插件发布验证（2026-12-20）」的测试笔记到 `05-模型与网关`（留档，可后续删）。
- P16 真实系统剪贴板 PNG 粘贴验证；Linux GUI 更新 E2E 尝试或如实记录 blocked；P16 4 个冲突副本只做清单建议。
- 生产 Hub 备份/恢复自动化部署（R2 异地备份定时器）与三端最终回归。
- 发布 v0.3.4（bump、CHANGELOG/RELEASE_NOTES、THIRD_PARTY_LICENSES、tag、Release、R2、三端更新 E2E）；机器改动记 EdgeEver 台账。

## 验收 / 回退

- 每 lane 单测/干跑；主线最终测试与 acceptance 全绿；文档与数字对齐。
- 回退点：`rollback/pre-v0.3.4-20261220`（`4d1b08b`）；保留 v0.3.3 tag/release/R2 资产。


---

## 执行结果（2026-12-20 05:0x）

- 5 条 lane 全部合并；`cargo check` 0 warnings；`cargo test --bin runenote` **609 passed / 3 ignored**；`scripts/run-acceptance.sh` **全绿（336 秒）**。
- L1：`docs/BENCH-v0.3.4.md` 8,000 篇实测（headless home 7.6–9.4s，search 9.6–12.7s / RSS 361MB，check-note --all 6.36s，本地 Hub 500 篇首推 29.7–38.1s；8000 篇 sync skipped 外推 8–10min；瓶颈：搜索 body 克隆、Hub 每篇重写 state.json、增量全量重哈希）。
- L2：AI kind 提示 + 「检查笔记」+「导出对话到笔记」完成并测试。
- L3：`plugins add` + `edgeever-publish` 0.2.0 完成；真实发布验证成功：EdgeEver `05-模型与网关` memo `memo_74d5b521452746ada6051a5c49085e29`（标题「RuneNote 插件发布验证（2026-12-20）」），第二次同标题发布 skipped=true。
- L4：`assets-mirror.py` + 34 unittest 全过（mock S3，无真实 R2）；docs/ASSETS-REMOTE 更新。
- L5：`hub-offsite.sh --apply` 实测上传 `notes-backup/runenote-hub/runenote-hub-20261220-041319.tar.gz` 并回读 sha `e9195dfa…` 一致；`install-timer --apply` 安装 `runenote-hub-offsite.timer` 每日 03:40；`hub-restore-drill.sh --host fnos-02 --apply` 恢复 65 文件 sha 一致、临时端口 `/health` notes15/seq24/version0.3.3 与线上一致。修了 L5 的 3 个 bug（wrangler get `--remote --file`、is_uint 接受 0、restore-drill ssh `bash -s --` 参数与默认 hub-backup 路径、offsite dry-run cleanup/OFFSITE_OK）。
- 主线：P16 真实剪贴板自动注入 blocked（见 GUI-TESTING §3.7）；Linux GUI 更新 E2E 未重跑；P16 冲突副本 4 个保留未删。
- 发布：bump 0.3.4 + licenses；tag/Release/R2/三端更新 E2E 完成后另行记录。


## 发布结果

- v0.3.4 tag `9c457cc`；Release run `50538843423` success；R2 latest.json sha `a3d50bf4…`；三端资产 sha Linux `b76b744f…` / mac `dd957f6c…` / Windows `769485af…`。
- Hub/omarchy/mac/P16 全部升级 0.3.4；mac/P16 `0.3.3→0.3.4` 更新 E2E PASS（`out/gui/v0.3.4-update-mac/`、`out/gui/v0.3.4-update-p16/`）；三端 sync seq24 0 conflicts。
- 备份/异地自动化：`runenote-hub-offsite.timer` 03:40 已启用；`hub-offsite.sh --apply` 实测上传 `050614` 回读 sha 一致；恢复演练 65 文件 sha 一致。
