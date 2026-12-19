# v0.3.0 收尾批 + RC 发布任务书（2026-12-19）

> 用户已确认按 2026-12-19 的「清尾巴 → 剩余 UI/性能项 → v0.3.0 RC → 正式发布」路线执行。
> 基线：`main@2224289`（Forgejo `origin` 与 GitHub 已同步；430 passed / 3 ignored；acceptance 全绿）。
> 回退点：`rollback/pre-v0.3.0-rc-20261219`（指向 `2224289`）。

## 0. 目标

1. 补齐上一轮明确列出的遗留：Hub 模式 `sync.ignore` 对齐；mac GUI 前台键盘补测；P16 Windows GUI 补测；`#42 #61 #63 #65 #68 #69 #73 #74 #77 #78 #86 #88`；`search.max_hits` 设置输入（可选，有余力做）。
2. 给 release workflow 增加仅构建、不发布 GitHub Release 的 `publish=false` 路径，用于 v0.3.0 RC 真机验证。
3. 之后主线：bump `0.3.0`、重生成 THIRD_PARTY_LICENSES、完整测试/acceptance、RC 构建 → mac/P16 GUI → 正式 tag/Release/R2（条件全绿；有阻塞则停）。
4. 仍不使用 Beam/Iceman；模型池 6 SubQ + 2 OpenRouter 免费 nemotron（本轮 7 lane）。

## 1. 7 条并行 lane

| Lane | 模型 | 任务 | 文件所有权 |
|---|---|---|---|
| L1 `hub-sync-ignore` | SubQ | `sync.ignore` 覆盖 Hub 模式 | `src/hub.rs`, `src/sync.rs`, `src/state.rs` |
| L2 `window-geometry` | SubQ | #42 窗口大小/位置记忆 | `src/main.rs`, `src/app.rs`, `src/state.rs` |
| L3 `ui-polish` | OpenRouter | #73 状态栏 tooltip、#74 Esc 统一、#77 空 vault CTA、#78 标签标题省略+tooltip | `src/app.rs`, `src/state.rs`, `src/view/mod.rs`, `src/view/sidebar.rs` |
| L4 `preview-cache` | SubQ | #63 预览渲染缓存 `(rel, mtime, width, theme)` | `src/view/mod.rs`, `src/state.rs`, `src/app.rs` |
| L5 `tree-scan-perf` | SubQ | #61 扫描耗时、#65 文件树分批 500 行、#69 扫描进度 | `src/vault.rs`, `src/state.rs`, `src/view/sidebar.rs`, `src/app.rs` |
| L6 `robustness-polish` | SubQ | #86 临时文件名随机、#88 崩溃提示带路径/打开目录、#68 日志降噪 | `src/vault.rs`, `src/log.rs`, `src/state.rs`, `src/app.rs`, `src/view/mod.rs` |
| L7 `release-rc-workflow` | OpenRouter | release.yml 加 `publish` 开关与 RC artifacts 上传；更新 RELEASE-CHECKLIST；不改 Rust | `.github/workflows/release.yml`, `docs/RELEASE-CHECKLIST.md` |

- 每条 lane 独立 worktree（`/home/solider245/alma/worktrees/runenote/lane-<name>`，从 `main@2224289` 或含任务书的提交建）；不 commit/push，返回改动、测试、风险。
- 共享 `state.rs`/`app.rs`/`view/mod.rs` 的冲突由主线合并解决。
- 约束不变：不新增依赖、不 `unsafe`、不 cargo fmt、不打印凭据、不伪造 GUI 通过。

## 2. 各项验收细节

- **L1**：Hub 本地扫描与远端列表/拉取/删除判定都应用 `sync.ignore`；被忽略的本地不推送，被忽略的远端不拉取/不参与删除；S3 既有行为不变；新增至少 3 个 Hub ignore 测试。
- **L2**：配置保存窗口 `x/y/w/h`（旧 config 缺字段可反序列化默认）；启动恢复（受屏幕/最小尺寸合理钳制）；关闭/移动后写回；若 Rune API 不支持定位/运行时获取 bounds，必须实现可用的尺寸/配置部分并明确阻塞，不伪造。
- **L3**：状态 chip hover 完整状态文本；Esc 按统一顺序关设置/弹窗/菜单（不误关输入）；空 vault 有新建第一篇 CTA（已有则加/确认测试）；长标签标题省略且 hover 显示完整名；每项有纯函数/渲染测试。
- **L4**：预览渲染按 Key 缓存；命中返回缓存，mtime/width/theme/rel 变动失效；编辑保存、删除、切换 vault 清/失效；至少 4 个单测；不改变渲染输出语义。
- **L5**：文件树默认最多渲染前 500 行 +「显示更多」按钮继续；扫描日志写 `scan N notes in M ms` 并可被状态栏 hover 显示；首屏扫描中显示「扫描中… 已 N 个文件」；新增至少 4 个测试。
- **L6**：原子写临时名含随机成分且仍可被旧 `.tmp-*` 清理规则识别（或兼容清理）；崩溃提示包含日志路径且提供打开应用目录入口/命令；正常保存/渲染不再写噪声日志，启动/错误/更新保留；至少 4 个测试（含脱敏/无敏感串）。
- **L7**：`workflow_dispatch` 输入 `publish`（boolean，默认 true）；`publish=false` 仍构建三端并上传 `dist/*` artifact（含 latest.json/checksums/assets），但不创建/更新 GitHub Release；tag push 时保持默认发布；YAML 可解析（`python3 -c 'import yaml;...'`）且关键 step 静态断言；RELEASE-CHECKLIST 写清 RC 命令与下载 artifacts 路径；无 token。

## 3. 主线（合并后）

1. 合并 7 lane；解决冲突；`cargo clean -p runenote`；`cargo check` 0 warnings；`cargo test` 全量；`scripts/run-acceptance.sh` 完整 + `--fast`。
2. 版本 bump 到 `0.3.0`：`Cargo.toml`、`Cargo.lock`（cargo 生成）、`CHANGELOG.md` 改为正式 v0.3.0（不再「未发布」）、重跑 `scripts/gen_third_party_licenses.sh`；确认 `pack_release --verify-cargo`/CI 版本一致。
3. 提交并 push `origin main`（Forgejo）；GitHub main 同步；`rollback/pre-v0.3.0-rc-20261219` 保留。
4. **RC 构建**：`gh workflow run release.yml -f version=0.3.0 -f publish=false`，等成功，下载 artifacts（三端 binary + latest.json + checksums）到本机/测试机。
5. **GUI 补测**：
   - mac：用 `alma cu` 跑 RC 构建（临时 app dir），把 RuneNote 切到前台后补测键盘 `⌘F`、`⌘,`、`⌘+/-/0`、`⌘1/2/3`、Esc；截图/AX 断言写 `docs/gui-smoke-*.md`。若前台仍不可得，明确 BLOCKED 并保持不发布（或按用户确认再决定）。
   - P16：用 RC Windows 二进制跑 `scripts/gui-smoke/p16-smoke.ps1`（交互计划任务）或 Motty `terminal_exec`/`desktop_screenshot`；覆盖启动/首页/设置/插件/稳定性。不可用则报 blocked，不伪造。
   - Linux：完整 acceptance 已验证。
6. **正式发布（全绿后）**：push tag `v0.3.0`（或 workflow_dispatch `publish=true`）→ 等 release workflow 成功 → 验证 `latest.json`/checksums/三端资产 + GitHub Release；`scripts/sync_r2.sh` 同步 `runenote-release` R2；三端更新 E2E（0.2.1→0.3.0，mac/P16/Linux；Linux 至少 CLI/更新路径，mac/P16 点「重启更新」）并记录。
7. 文档/收尾：README/AGENTS/CHANGELOG 测试数与 GUI 结果；EdgeEver 台账记发布/版本；清 lane worktrees/分支/临时文件；最终 `git status` 干净。
8. 失败回退：任何发布前验收失败 → 不发布；保持回退点，按需要 revert/修；不回退已通过的前批 `2224289` 行为。

## 4. 已知限制 / 本轮不做

- 不处理 `#46 #47 #49 #50 #58 #59` 等余下小项（不在本轮用户确认范围；可下一轮）。
- 不新增依赖/不引入 WASM/不碰 Beam/Iceman；不重做插件 P4 SQLite。
- RC/GUI 证据绝不包含真实 token；不把 BLOCKED 当 PASS。


---

## 执行结果（2026-12-19）

- 7 条 lane 全部合并（hub-sync-ignore / window-geometry / ui-polish / preview-cache / tree-scan-perf / robustness-polish / release-rc-workflow）；合并后修掉 `truncate_title` 作用域、测试共享目录碰撞、扫描日志与测试预期冲突、Esc 测试多点同时打开（改为逐层）、tooltip 接线等；最终 `cargo check` 0 warnings、`cargo test` **475 passed / 3 ignored**、`scripts/run-acceptance.sh` 完整模式全绿（15 场景 + CLI 冒烟 + secret scan，总耗时 231s）。
- 版本 bump `0.3.0`；`CHANGELOG` 改正式 v0.3.0；`THIRD_PARTY_LICENSES.md` 重生成；新增 `RELEASE_NOTES.md`。
- RC 构建：`gh workflow run release.yml -f version=0.3.0 -f publish=false` → run `50483669824` success，未创建 Release；下载 `dist` artifact 核对。
- RC GUI：mac `alma cu` 用 `raise` 后补测 `cmd+,`/Esc/`cmd+f`/`cmd+2`/`cmd+0`/`cmd+1`（`cmd+plus/minus` 键名被工具拒绝，单测覆盖），证据 `out/gui/v0.3.0-rc-mac/`；P16 修复 `p16-smoke.ps1`（`-AppDir` 隔离 + `keybd_event`）后 T4 PASS，证据 `out/gui/v0.3.0-rc-win/`。
- 正式发布：tag `v0.3.0`（`6595ab8`）→ GitHub release workflow run `50487479541` success；`check_release_assets.sh 0.3.0` 全过；R2 同步 5 对象并回读 latest.json 一致。
- 更新 E2E：mac/P16 0.2.1→0.3.0 均 PASS（current=0.3.0 / previous=0.2.1；mac pid 65860，P16 pid 33316）；证据 `out/gui/v0.3.0-update-{mac,win}/`；Linux 仅验证 0.3.0 --version/单测/acceptance，未重跑 GUI 点击更新，如实记录。
- 未做/遗留：`#46/#47/#49/#50/#58/#59` 等更小项未含本轮；Linux GUI 更新点击 E2E 未重跑；P16 仅清临时 `rn-rc`；已更新的 0.3.0 保留运行。
- 收尾：lane worktree/分支已清理（`git worktree list` 只剩 main）；工作树干净；`origin/main`/`github/main` 在正文提交后同步；tag v0.3.0 在 GitHub/Forgejo；tag 之后只追加发布后证据文档。
