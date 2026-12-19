# v0.3.2 稳定收口批（2026-12-20 通宵执行）

> 基线：`main@8248ed7`（v0.3.1 已发布，生产 NAS Hub + 三端同步/安装已落机）。
> 用户确认：旁注走普通 Markdown 零新增；图片走 `vault/assets/` + 标准相对引用 + Hub/S3 附件同步；R2/S3 只做可选镜像，不改 Markdown 链接；全部验证通过后直接发 v0.3.2。

## 一句话目标

在“本地优先纯 Markdown、核心最小、插件即扩展、可验证可回退”的总路线下，补齐 AI 写回/选区、图片粘贴与附件同步、竞品分析/模型追踪 recipe、AI-first 检查协议、产品对比与文档对齐，完成运维恢复演练后发布 v0.3.2。

## 三面红旗（本批不可破）

1. **数据真源不锁死**：vault 是纯 `.md`（+ `assets/` 普通图片文件）；无 SQLite、无私有格式；图片引用是标准 Markdown 相对路径；不自动改写链接；无外挂服务。
2. **核心小、插件长**：竞品分析/模型追踪是 recipe 插件；旁注不新增实体/同步类型；core 只加通用能力（AI 写回、选区动作、图片粘贴/预览、附件同步、check-note）。
3. **可验证可回退**：每项有单测/干跑/验收；vault 备份、Hub 备份恢复演练、发布校验、三端更新 E2E、EdgeEver 台账。

## 并行 lane

| Lane | 模型 | 任务 | 文件所有权 |
|---|---|---|---|
| L1 `ai-writeback-selection` | SubQ | AI 回答追加到当前笔记；选区右键/菜单「问 AI」「插入旁注块」等通用选区动作（不新增旁注数据模型） | `src/ai.rs`, `src/state.rs`, `src/view/right_panel.rs`, `src/view/editor.rs`, `src/app.rs`, `src/view/mod.rs` |
| L2 `image-paste-preview` | SubQ | 剪贴板图片 → `vault/assets/pasted-YYYYMMDD-HHMMSS.png`（原子写、≤8MiB、PNG）→ 插入相对 Markdown → 预览渲染本地图片；路径安全 helper | `src/assets.rs`(新), `src/app.rs`, `src/state.rs`, `src/view/editor.rs`, `src/view/mod.rs`, `src/vault.rs` |
| L3 `attachment-sync` | SubQ | Hub + S3 同步支持 `assets/**` 图片附件白名单（png/jpg/jpeg/gif/webp，≤8MiB）；Hub 默认 `.md` 兼容、`include_assets=1` 新客户端；安全路径/冲突/删除保守；mock 测试 | `src/sync.rs`, `src/hub.rs`, `docs/serve-hub.md` |
| L4 `recipes-and-roadmap` | OpenRouter | `examples/plugins/competitor-analysis`、`examples/plugins/model-tracking` recipe 插件；`docs/recipes/marginalia.md` 旁注约定；`docs/ROADMAP.md` 固化总路线/三面红旗/非目标 | `examples/plugins/competitor-analysis/**`, `examples/plugins/model-tracking/**`, `docs/recipes/marginalia.md`, `docs/ROADMAP.md` |
| L5 `docs-comparison-remote` | OpenRouter | `docs/PRODUCT-COMPARISON.md`、`docs/ASSETS-REMOTE.md`；更新 `docs/INSTALL.md`/`README.md` 中的过时限制说明（安装器/图片/只读 AI 等）；不改精确测试计数（主线最终统一更新） | `docs/PRODUCT-COMPARISON.md`, `docs/ASSETS-REMOTE.md`, `docs/INSTALL.md`, `README.md` |
| L6 `check-note-protocol` | SubQ | 新增无窗口 `runenote check-note`：按 frontmatter kind 输出提示（证据/回滚/未勾选项等，只提示不阻止），`--json`，`--all`，测试与帮助 | `src/check.rs`(新), `src/main.rs`, `docs/AI-FIRST-PROTOCOL.md`(可选新), `tests` 中自有文件 |

## 关键契约

### 图片
- 目录：`<vault>/assets/`；文件名：`pasted-YYYYMMDD-HHMMSS.png`，冲突追加 `-2`、`-3`…；PNG 签名校验；单文件 ≤ 8 MiB；原子写（短临时名）。
- 笔记内引用：标准 Markdown `![pasted image](相对路径)`，相对当前笔记所在目录（根目录 `assets/<file>`；子目录 `../assets/<file>`）；不使用 `file://`、base64、私有协议。
- 预览：只解析 vault 内本地相对图片（png/jpg/jpeg/gif/webp），拒绝绝对路径、越界 `../`、http/file/data URL；找不到显示默认 missing glyph；不联网。
- 附件同步：Hub/S3 白名单仅 `assets/**` 下上述后缀；拒绝隐藏目录、`..`、`.conflict-*`、反斜杠、绝对路径；单文件 ≤ 8 MiB；Hub 默认 `GET /api/notes` 仍只返回 `.md`，带 `include_assets=1` 才包含附件（旧客户端兼容）；冲突副本不进远端；`hub_delete` 仍默认 false。
- R2/S3 外挂：只做镜像（保持相对路径，不改 Markdown 链接）；文档写清 `rclone`/wrangler/dry-run/恢复，不在本批实现独立 R2 上传命令、不写真实凭据。

### 旁注
- 同篇：块引用 `> 原文` + 空行 + `旁注：...`；跨篇：普通 `.md` + `source: "[[原文]]"` frontmatter + 块引用 + 旁注；用现有 wikilink/反链。
- 核心不新增旁注存储/同步类型；L1 只加通用选区动作（问 AI / 插入旁注块），生成普通 Markdown。

### AI 写回 / 选区
- AI 面板助手消息可「追加到当前笔记」（写回当前 tab draft，标 dirty，触发保存，toast；无当前笔记/空回答安全处理）。
- 编辑器选区上下文菜单尽量接 Rune `TextArea.field_menu`/选区 API：选中文本 → 问 AI（发送选区上下文）；插入旁注块（普通 Markdown 引用块）；若框架 API 限制，至少落一项并测试、在交付说明里写清。

### check-note
- 用法：`runenote check-note [--vault <dir>] [--json] [--all | <rel>...]`；无窗口、不抢单实例锁；`--help` 可发现。
- 规则只提示不阻止；未知 kind 当 note 不提示；按 kind 检查标题/字段（report 结论+证据、ledger 机器/回滚、daily 结论/遗留、decision 决定、checklist 未勾选项提示、handoff 目标/验收/红线、runbook 步骤、lesson 现象/根因/修法、glossary 术语/定义）。
- 文件缺失/参数错 → 非 0；正常（即使有 hints）→ 0；`--json` 输出结构化 hints。

## 验收 / 发布

- 每 lane 自测 + 主线合并后 `cargo clean -p runenote`、`cargo check --bin runenote` 0 warnings、`cargo test --bin runenote` 全过、`scripts/run-acceptance.sh` 全绿、secret scan 通过。
- 生产 Hub 备份恢复演练（恢复到一个临时目录比对 sha，不动线上）；本批机器改动记 EdgeEver 台账。
- bump `0.3.1 → 0.3.2`，CHANGELOG/RELEASE_NOTES/THIRD_PARTY_LICENSES，tag、GitHub Release、R2 镜像、三端更新 E2E（mac/P16 用新脚本，Linux 补跑点击更新或如实记录）、三端配置/同步回归。
- 回退点：`rollback/pre-v0.3.2-stabilize-20261220`（`8248ed7`）。


---

## 执行结果（2026-12-20 通宵批）

- 6 条 lane 全部合并：L1 AI 写回/选区、L2 图片粘贴/预览、L3 附件同步（Hub+S3）、L4 recipe/路线文档、L5 产品对比/远程图片文档、L6 check-note；合并后 `cargo clean -p runenote` 再验。
- 权威验证：`cargo check --bin runenote` **0 warnings**；`cargo test --bin runenote` **591 passed / 3 ignored**；`scripts/run-acceptance.sh` **全绿（263 秒）**；CLI 冒烟 `runenote check-note --json`、`runenote capture --json`、`plugins validate competitor-analysis/model-tracking` 均通过。
- 运维演练：NAS 生产 Hub 最新备份恢复演练通过（临时目录 54 个文件 sha256 与线上逐一匹配；恢复数据在 127.0.0.1:8799 起临时 Hub `/health` 正常，不动 8787）；备份副本上传 R2 `notes-backup/runenote-hub/` 并回读 sha 一致。
- 安装器补丁：mac/Linux 启动器与 Linux sync service 改为每次读 `bin/current`，自动更新后无需重装也启动当前版本；Windows VBS 原已动态。
- 发布：bump `0.3.2`，重新生成 `THIRD_PARTY_LICENSES.md`；后续发布/三端更新与附件实测记录见 `CHANGELOG.md` / `docs/SYNC-DEPLOY.md` / `docs/gui-smoke-2026-12-19.md`。


## 追加：v0.3.3 图片粘贴修复（2026-12-20 04:0x）

- 真实系统剪贴板测试发现同一图片被重复投递（3 秒后第二次），造成双文件和嵌套 Markdown；修复：编辑器聚焦时 root on_paste_content 跳过图片，`paste_image_bytes` 对相同 sha256 6 秒内幂等（新增单测）。
- mac 本机 release 构建实测：单次粘贴只生成 1 个 `assets/pasted-20261220-035813.png`，笔记为完整 `![pasted image](assets/...)`。
- 同时修了更新 E2E 工具两个实测 bug：macos-update-e2e.sh 阈值 >50MiB→>20MiB；p16-update-e2e.ps1 helper 的 `$error`→`$helperError`（PowerShell 只读自动变量冲突）。
- v0.3.3 验证：cargo check 0 warnings；cargo test 592 passed / 3 ignored；acceptance 全绿。


## 最终发布与三端状态（2026-12-20 04:1x）

- v0.3.2 发布（run `50529193195`，R2 `latest.json` sha `eb1e7ad7…`）后，真实剪贴板测试在 mac 发现重复粘贴 bug；追加修复后发布 **v0.3.3**（tag `81fdfac`，run `50533462580`，R2 `latest.json` sha `fbb2e846…`，`check_release_assets.sh 0.3.3` 全过）。
- 生产 Hub 升到 0.3.3（备份 `bin/runenote.bak-20261220-032747` / `041040`），omarchy/mac/P16 均在 0.3.3（current，previous=0.3.2）；mac/P16 更新 E2E PASS；三端同步收敛 seq=24、0 conflicts。
- 真实附件 `assets/sync-check-20261220.png` 三端 sha `64c296a2…`；mac 官方 0.3.3 真实剪贴板 PNG 粘贴单文件/单链接（`out/gui/v0.3.3-paste-mac/`）。
- Hub 恢复演练（54 文件 sha 一致）+ R2 异地备份（`notes-backup/runenote-hub/runenote-hub-20261220-041319.tar.gz` sha `e9195dfa…`）完成。
