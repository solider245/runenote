# 下一轮最大并行迭代任务书（2026-12-19，已确认执行）

> 状态：**已按用户 2026-12-19 确认开始执行**（已并入 `remote-desktop` 补充能力；开工基线 `bbb72d6`）。
> 基线：`main@bbb72d6`（等于 `origin/main`，自建 Forgejo）；`cargo test` 371 passed / 3 ignored；`cargo check` 0 warnings；`scripts/run-acceptance.sh` 15 场景全绿。

---

## 0. 一句话目标

沿着现有「插件框架 + AI-first + 稳定免费模型并行 lane」继续迭代一轮，做成 **release-candidate 质量**：补齐剩余高 ROI 的编辑/AI/同步/性能/设置/插件安全项，把 **Alma computer-use GUI 测试**正式纳入验收链路，最后主线合并、全量验收、按情况同步 GitHub。**本轮不 bump 版本、不打 tag、不发 Release。**

---

## 1. 当前形势（开工前事实）

- **代码/仓库**
  - 本地 `main` = `bbb72d6`，`origin` = 自建 Forgejo `http://10.126.126.8:3939/alma/runenote.git`，`origin/main` 已同步。
  - `github` = `https://github.com/solider245/runenote.git`，当前远端引用仍停在 `c7e6a34`（**落后，未推送**）。
  - 工作树干净；8-lane 批次的 worktree/分支和临时文件已清理。
- **已有回退点**
  - `rollback/pre-plugin-20261219`（`42dc6ab`）
  - `rollback/pre-batch8-20261219`（`b081f50`）
  - 本轮开工前会新建 `rollback/pre-next-max-parallel-20261219`（指向 `bbb72d6`）。
- **验证基线**
  - `cargo check --bin runenote`：0 warnings
  - `cargo test --bin runenote`：371 passed / 3 ignored
  - `scripts/run-acceptance.sh`：ALL ACCEPTANCE CHECKS PASSED（15 场景 + 插件 CLI 冒烟 + 密钥扫描）
  - 已有截图 `out/01-home.png` … `out/15-plugins.png`；已有 `assets/icon.png`（Kubai `book-sparkle`）。
- **模型池（本任务固定，不再扩）**
  - 核心/CLI/状态/测试 lane：`mx356n1mydkr0icrfhi:opencode-go/subq-savant-1.4-free`
  - UI/文档/审查类 lane：`mx356n1mydkr0icrfhi:usa-magpie/openrouter/nvidia/nemotron-3.5-super-vl:free`
  - **不使用** Beam Contributor / Iceman Contributor Free；不修改 magpie/Alma provider 配置；不新增模型。
  - 主线模型：`auto/deepseek-v4.1-flash`（契约、合并、审查、最终测试、GUI 验收、文档收口）。
- **已知坑（计划必须规避）**
  - 多 lane 共用 `CARGO_TARGET_DIR` 时，cargo 可能把不同 worktree 的产物误判 fresh；合并后主线必须 `cargo clean -p runenote` 再重跑 check/test。
  - 多 lane 同时改 `src/state.rs` / `src/view/settings.rs` 时由主线负责合并冲突，lane 内不要大范围重排/格式化。
  - 文档中不得声称未实现的命令；GUI 测试不可用（锁屏、TCC 权限、无交互会话）时必须写 blocked/skipped，不能算通过。

---

## 2. 远端 / GitHub 同步策略

1. **开发期**：只在本地 main 与独立 lane worktree 工作；阶段验收前不推任何远端。
2. **主远端**：`origin`（Forgejo）。每批合并、验收全绿、工作树干净后，`git push origin main`；worktree/branch 清理后推送。
3. **GitHub**：作为镜像/异地备份，按情况同步——**本轮验收全绿且确认没有阻塞问题后，由主线把 `main` 推到 `github`**（`git push github main`）。只同步代码分支；**不推 tag、不创建 Release、不改 GitHub Release 资产**。若收尾时发现未验证项/用户要求先停，则保留 Forgejo 为唯一远端并在报告里说明。
4. **禁止**：force push、改写远端历史、把凭据/个人 secrets 写进任何文件；GitHub 同步前检查 `git status` 干净。

---

## 3. 新 GUI 测试工具纳入验收（重点）

> 任务书采用目前已经接通并实测过的 **Alma computer-use** 作为新的 GUI 测试工具；如果用户说的「新的 GUI 测试工具」是另一个（例如 ego-browser / OpenCode Browse / TailRemote），请在确认时点名，主线会把对应层替换进本方案。

### 3.1 工具链分层

| 层 | 工具 | 能证明什么 | 限制 |
|---|---|---|---|
| T0 静态/单元 | `cargo check` + `cargo test` | 逻辑、状态机、数据格式、0 warnings | 不能证明窗口/交互 |
| T1 Headless 渲染 | `runenote --scene <name> --snap out/<name>.png`（debug） | 主界面 15 个场景可见、布局/文字可读、稳定 PNG | 不覆盖真实输入/点击/窗口焦点 |
| T2 Linux 全链路验收 | `scripts/run-acceptance.sh` + `--fast` 选项 | 测试 + 15 场景截图 + 插件 CLI 冒烟 + 密钥扫描 | 不是交互式 GUI 测试 |
| T3 macOS GUI 自动化 | **Alma computer-use**：`alma cu` CLI / `computer-use` MCP（`sky_list_apps` / `sky_get_app_state` / `press_key` / `click` / `type` / `shot`） | 窗口出现、AX 树可见元素/文案、快捷键与点击后的真实界面变化、真实截图 | 需要已解锁图形会话；需 Accessibility + Screen Recording 权限；`alma cu` 仅 macOS helper，P16 不适用 |
| T4 Windows (P16) GUI 自动化 | **Motty MCP**（`motty__list_sessions` / `terminal_exec` / `desktop_screenshot` 等）+ **TailRemote** 浏览器看屏 + PowerShell **交互式计划任务**（`Register-ScheduledTask -LogonType Interactive -RunLevel Limited`）+ DPI-aware 截图（session 1） | Windows 真实窗口启动、可见文案、截图、关键点击；TailRemote 供人眼/主线复核 | 不能从 SSH session 0 直接开窗；Motty 只认 Host: 127.0.0.1（走 Alma 本机隧道）；失败要标 skipped/blocked，不伪造通过 |

> **2026-12-19 补充能力（已具备，纳入本轮验收）**：`remote-desktop` skill（`~/.config/alma/skills/remote-desktop/SKILL.md`）提供三件套：
> 1. **`alma cu` / `computer-use` MCP**：mac 上自动列窗口、AX 树、截图、键鼠（已在 RuneNote 0.1.2 上实测过）；
> 2. **TailRemote**：mac/P16 的浏览器看屏 URL（凭据在 `~/.config/alma/secrets/tailremote.env`，**禁止写进仓库/报告**）；用于主线/人眼复核实时界面；
> 3. **Motty MCP**：Alma 内 `motty__*` 38 工具（`list_sessions` / `list_hosts` / `terminal_exec` / `desktop_screenshot` 等），omarchy→P16 走本机 `127.0.0.1:34090` 隧道；可替代/辅助 P16 的 SSH 执行与截图。
> 具体命令和坑以 `~/.config/alma/skills/remote-desktop/SKILL.md` 为准；GUI 报告只写脱敏后的 URL/截图路径，不写 token。

### 3.2 GUI 测试必须覆盖的用户路径（本轮新增/回归）

1. 启动当前构建（debug 或 release 与 patch 对应）→ 窗口标题 `RuneNote` 存在，尺寸约 1280×800（记录实际 bounds），首页无 panic/白屏；截图存档。
2. 键盘 `⌘,` / `Ctrl+,` → 设置打开 → 切到「插件」：插件卡片可见（fixtures 的 3 个 demo 插件），配置项输入框/「保存配置」按钮存在（可只验证展示/点击后 toast）。
3. 设置 → 「关于」：应用数据目录文本、打开目录按钮、版本号、上次检查时间（若本批实现）可见。
4. 新一批若有 UI 可见项：按批次实际实现逐项加断言（例：AI 面板导出/复制按钮、temperature 预设、设置恢复默认、快捷调整字号、`⌘F` 查找条等）——**每项至少一个 AX/文本断言 + 一个截图证据**。
5. 关闭/重开或 Esc 返回首页，确认状态无崩溃；可选：运行更新 E2E 时再测「重启更新」。
6. 输出证据目录：`out/gui/`（截图）或 `docs/gui-smoke-2026-12-19.md`（路径/时间/命令/AX 断言/结果/阻塞原因）；截图中不得含真实 API key/token（测试使用隔离 app dir 和占位 token）。

### 3.3 预检与失败规则

- 启动 lane 前先在 mac 上探测：`alma cu doctor` / `alma cu windows --json` 能列出 RuneNote；锁屏或 TCC 未授权则暂停 T3，并记录 blocked，**不得用 headless 截图冒充 GUI 通过**。
- P16 通过交互式计划任务探测能启动 `runenote.exe` 且窗口出现在 session 1；不可用则记录 skipped，并在最终验收报告中明确未覆盖。
- Linux 侧继续以 headless scene 为准；如有可用 Xvfb/GUI 环境再追加，但不作为本轮硬门槛。
- 本轮 L8 lane 负责产出可重复的 GUI 测试脚本/清单/模板；**最终 T3/T4 执行由主线在合并后的构建上完成**（不在 lane 分支上签字）。

---

## 4. 8 条并行 lane（最大并行 = 8，6 SubQ + 2 OpenRouter nemotron）

> 每条 lane 独立 worktree（从 `main@bbb72d6` 建），只改自己名下文件；完成后不 commit/push 到远端，报告给主线；主线逐条验证、提交到 lane 分支、合并。`src/state.rs` 与 `src/view/settings.rs` 会被多条 lane 修改，合并冲突由主线解决。

| Lane | 模型 | 主题 | 主要文件所有权 | 对应清单 |
|---|---|---|---|---|
| L1 | SubQ | 笔记内查找 | `src/view/editor.rs`、`src/view/mod.rs`、`src/state.rs`、`src/app.rs` | #41 |
| L2 | SubQ | AI 面板 UX | `src/ai.rs`、`src/state.rs`、`src/view/right_panel.rs`、`src/view/settings.rs` | #24 / #25 / #29 / #30 |
| L3 | SubQ | 同步 / Git 打磨 | `src/sync.rs`、`src/git.rs`、`src/state.rs`、`src/view/settings.rs` | #52 / #53 / #54 / #56 / #57 |
| L4 | SubQ | Vault / 搜索性能 | `src/vault.rs`、`src/search.rs`、`src/state.rs`、`src/app.rs` | #62 / #64 / #66 / #67 / #70 |
| L5 | OpenRouter nemotron | 设置/快捷键可发现性 | `src/state.rs`、`src/app.rs`、`src/view/settings.rs`、`src/view/mod.rs` | #75 / #76 / #79 / #80 |
| L6 | SubQ | 插件权限确认 + 审计 / config CLI | `src/plugins.rs`、`src/state.rs`、`src/view/settings.rs` | 插件协议收尾 |
| L7 | OpenRouter nemotron | 文档 / 验收脚本 / Issue 模板 | `docs/serve-hub.md`、`scripts/run-acceptance.sh`、`.github/ISSUE_TEMPLATE/`、`docs/PLUGIN-FRAMEWORK-PLAN-2026-12-19.md` | #93 / #96 / #97 |
| L8 | SubQ | GUI 测试 harness（computer-use） | `docs/GUI-TESTING.md`、`scripts/gui-smoke/*`、`docs/gui-smoke-*.md` | 新工具接入 |

### L1 `editor-find`（SubQ）

**目标**：当前笔记内 `⌘F` 查找。

- 编辑器顶部/底部出现查找条：输入框（query）、命中数 `当前/总数`、上一个/下一个按钮、关闭按钮。
- `Enter` 下一个、`Shift+Enter` 上一个；`Esc` 关闭查找条并回到编辑；无匹配显示 `0/0`，不崩溃。
- 若 Rune `TextArea` 公开 API 支持选区/滚动定位，则定位到当前匹配并高亮；若不支持，必须实现可用的降级（命中计数 + 索引切换 + 明确限制），**不伪造高亮或定位**。
- 切换笔记/关闭 tab 时清空查找状态，避免串到另一篇笔记。
- 新增纯函数（不依赖窗口的匹配/索引计算）单测至少 5 个：大小写、空 query、无匹配、循环跳转、非 ASCII 字符。

**验收**：`cargo check` 0 warnings、全量测试通过；GUI smoke 在 mac 上验证 `⌘F` 查找条出现并显示命中数。

### L2 `ai-panel-ux`（SubQ）

**目标**：AI 回复可用性 + 测试连接耗时。

- **#24 reasoning 折叠/复制**：`AiState` 控制 reasoning 区块默认折叠（或有可记忆的折叠状态），可展开/收起；加「复制 reasoning」按钮（只复制该条 reasoning 原文，不混正文）；空 reasoning 不显示控件。
- **#25 测试连接耗时**：`start_ai_test` 记录开始时间，结果异步返回后显示 `连接正常，发现 N 个模型（<ms>）`；失败同样带耗时/清晰错误；时间格式复用现有 `ai::format_duration` 或等价。
- **#29 导出/复制当前对话**：命令面板或 AI 面板加「复制当前对话 Markdown」；格式 `## User` / `## Assistant` 分块，包含正文（reasoning 可选不含），空对话时 toast 提示且不写剪贴板；纯 helper 可测。
- **#30 temperature 预设**：设置 → AI 的 temperature 输入框旁加 chips `0.2 / 0.7 / 1.0`，点击写入输入框并触发既有 apply/persist 路径；加 key 便于 GUI 测试。
- 可选（时间充足）：#23 输入框旁显示历史预算（最近 N 条 / 字符 M/24000）。
- 至少 5 个新单测（折叠/复制内容、导出格式、空对话、temperature 预设/边界、耗时格式化）。

**验收**：全量测试与 `cargo check`；GUI smoke 验证 AI 对话框/设置页对应按钮/预设可见（如 AI 面板需要真实模型，GUI 只测静态控件与复制空对话提示，不调用外网）。

### L3 `sync-ops-polish`（SubQ）

**目标**：同步与通知运维项。

- **#52 `sync.ignore`**：`Config::sync.ignore: Vec<String>`（或换行文本配置）；支持常见 glob（`*`、`?`）匹配 vault 相对路径；在扫描/上传和下载过滤中共同遵守（至少上传/collect 与删除判定统一），非法 pattern 不 panic；设置页给出可编辑输入/说明；纯匹配函数 + 测试（`*.tmp`、`.trash/`、`drafts/**` 若实现）。
- **#53 同步速度/耗时**：`SyncReport`/`SyncState` 记录耗时和字节数（至少上传/下载字节），最近同步摘要显示 `3.2s · 120KB/s`（除零保护）；测试格式化 helper。
- **#54 测试连接桶信息**：S3 测试连接结果增加对象数/首 key（或现有 list 返回能拿到的最少可用信息），无权限/空桶要给出清晰回退；不在日志泄露 endpoint 之外的凭据。
- **#56 定时自动同步**：`Config::sync.interval_minutes`（默认 0 关闭）；`poll` 按上次同步时间触发，不重叠运行、失败不刷屏；设置页提供输入与说明；纯 helper 可测。
- **#57 Telegram token 环境变量覆盖**：`RUNENOTE_TG_BOT_TOKEN` 优先于 config 中的 token（仅在非空时），不写入日志/toast；测试解析 helper。
- 至少 6 个新单测。

**验收**：全量测试 0 warnings；GUI smoke 设置→同步/通知能显示对应新增控件与说明。

### L4 `vault-search-perf`（SubQ）

**目标**：vault / 搜索大库性能与卫生。

- **#62 反链按需计算**：仅当右侧面板激活「反向链接」或需要时刷新 `backlinks`；切换 tab/频繁保存不重复全库扫描；保留现有行为/测试。
- **#64 正文搜索跳过大文件**：`search` 的正文搜索跳过 >1MB 文件（可常量 `MAX_BODY_SEARCH_BYTES = 1_048_576`），标题搜索仍可命中，结果标注/日志不崩溃；测试临时大文件。
- **#66 清理遗留 `.tmp-*`**：启动/刷新扫描时清理超过 1 小时的原子写临时文件（只处理 vault 中符合 `.tmp-*` 命名的文件；不删用户任意文件；用可注入 now 的纯 helper + 测试）。
- **#67 `search.max_hits` 可配**：`Config::search.max_hits`（默认 100，范围下限 1、上限合理比如 1000），替换硬编码上限；设置页可选加输入框/说明；测试边界。
- **#70 body_cache 惰性回收**：刷新/删除笔记后清掉已不存在 rel 的缓存条目（保持内存不随长会话上涨）；测试 `retain` 行为。
- 至少 5 个新单测。

**验收**：全量测试 0 warnings；核心搜索/反链现有测试不回归。

### L5 `settings-discoverability`（OpenRouter nemotron）

**目标**：设置/快捷键/状态可发现性与恢复默认。

- **#75 字号快捷键**：`⌘+` / `⌘-` / `⌘0` 调整 `editor_font_size`（有合理 min/max，如 10–28，步长 1），持久化到 config 并 toast 当前值；不吞普通输入。
- **#76 同步模式徽标**：同步区标题/摘要显示 `Hub / S3 / 未配置` 徽标，按当前配置判定；与现有 sync 状态一致，不误报。
- **#79 右侧面板快捷键**：`⌘1` / `⌘2` / `⌘3` 切换 AI / 大纲 / 反向链接（以现有 RightTab 枚举与键位机制为准；macOS/其他平台修饰键沿用现有 helper）。
- **#80 设置「恢复默认」**：设置各分区底部加「恢复此分区默认」按钮；点击进入二次确认（按钮文案变「再点一次确认」或现有确认模式，5 秒后自动取消）；确认后只重置该分区对应 Config 字段 + 同步 SettingsEdits + persist，toast 提示；不误删 vault/插件数据。
- 至少 5 个新单测（纯 helper/状态）；UI 加稳定 key 便于 GUI 测试（如 `settings-reset-general`、`right-tab-1`）。

**验收**：全量测试 0 warnings；GUI smoke 验证设置分区可见按钮与快捷键状态。

### L6 `plugin-permission-audit`（SubQ）

**目标**：补插件协议里最值得做的权限确认与审计，并补 config CLI。

- **首次启用权限确认**：插件含 `vault.write` / `net` / `process`（或非空权限）时，设置页点「启用」不立即写启用状态，先弹确认块/对话框列出 id + 权限 + 说明；点「确认启用」才 `set_enabled`，点取消保持关闭。权限仅有 `vault.read` / 空权限按现有方式或轻提示即可（实现要一致并测试）。CLI 的 `plugins enable` 属于显式用户动作，保持可用（可加 `--yes` 文档说明，不阻塞自动化；按现有测试兼容）。
- **执行审计日志**：插件 `run_plugin` 成功/失败/超时写一行脱敏审计到 `app_dir/plugin-audit.log`（或 `logs/plugin-audit.log`，先选现有日志目录约定）：时间、plugin id、action、dry_run、ok/错误摘要；**绝不写 env、token、完整内容、Authorization**；日志轮转/大小有上限（或复用 `log` 模块方式）；加测试确认敏感串不出现。
- **CLI `plugins config get <id> [key]` / `set <id> <key> <value>`**：复用 `effective_plugin_config` / `parse_config_input` / `save_plugin_config`，支持 `--json`，未知 key/解析失败明确非 0 + JSON 错误；与现有 `parse_config_input` 类型规则一致。
- 至少 6 个新单测 + 必要时更新已有 settings/plugins 测试。

**验收**：全量测试 0 warnings；手工/单测验证权限确认流程、审计脱敏、config CLI get/set 往返。

### L7 `docs-release-ops`（OpenRouter nemotron，只改文档/脚本/模板，不改 Rust）

- **#93 `docs/serve-hub.md`**：补 `--token-file <path>`、`--token` 互斥、`/health` 字段（version/seq/notes）、PUT 8 MiB / 413、SSE `retry: 3000`、鉴权日志不含 token、systemd/curl 部署示例（事实以 `src/hub.rs` 为准，不要编造不存在的字段）。
- **#96 验收脚本耗时摘要与 `--fast`**：`scripts/run-acceptance.sh` 末尾打印总耗时；`--fast` 跳过截图渲染（仍跑 check/test/插件 CLI 冒烟/secret scan）；默认行为保持不变（仍 15 场景）；脚本参数/退出码清晰，`bash -n` + 本地 `--fast` 干跑验证可贴输出（不破坏现有日志路径）。
- **#97 Issue 模板环境字段**：在现有 `.github/ISSUE_TEMPLATE/` 的 bug 模板补 version / OS / 安装方式 / 日志位置（`runenote.log`）/ 已做的排查占位，符合 GitHub issue form 或既有 Markdown 模板格式；不新建重复模板。
- **#93 相关**：`docs/PLUGIN-FRAMEWORK-PLAN-2026-12-19.md` 顶部状态更新为 P1–P3 已实现（未发布）、P4 按需；`docs/RELEASE-CHECKLIST.md` 补本轮 GUI 测试项/链接到 `docs/GUI-TESTING.md`（若 L8 已产出；如未合并先引用计划路径）。
- 验证：`git diff --check`；`bash -n scripts/run-acceptance.sh`；检查文档引用的命令/字段在代码中存在。

### L8 `gui-test-harness`（SubQ）

**目标**：把 Alma computer-use GUI 测试固化且可复用，不做假通过。

- 新增 `docs/GUI-TESTING.md`：三层测试矩阵（T0–T4，见 §3）、前置条件（mac 解锁、TCC Accessibility+Screen Recording、`alma cu`/`computer-use` MCP、P16 交互式计划任务、Motty MCP `motty__desktop_screenshot`/`terminal_exec`、TailRemote 看屏、Linux headless）、执行步骤、证据格式、blocked/skipped 规则、和 `scripts/run-acceptance.sh` 的关系。先读 `~/.config/alma/skills/remote-desktop/SKILL.md`；文档和脚本中不得写入 TailRemote token / Motty token，只引用 secrets 路径和脱敏命令。
- 新增 `scripts/gui-smoke/`：
  - `README.md`（一页命令速查，引用上面三件套；不写 token）
  - `macos.sh` 或等价脚本：在 mac 上按传入 app 路径/版本，用 `alma cu`（或 `computer-use` MCP）执行：列窗口（找 RuneNote，检查 bounds）、截图、按键 `cmd+,`、检查设置可见、Esc、记录结果；每步输出 PASS/FAIL/BLOCKED 与截图路径；工具不存在/锁屏时返回可识别 blocked（非 0 或明确码），不假通过。脚本本身先做 `bash -n`，若当前壳没有 mac 权限则写明“只能在 mac 执行”，不强行本地失败冒充验证。
  - `p16-smoke.ps1` 或等价：P16 Windows 交互任务模板（`Register-ScheduledTask` 或由调用者交互会话启动、DPI-aware 截图/查窗口，结束后清理任务/临时文件；不要碰 OpenSSH 目录，不打印 token）；同时写明可改用 Alma Motty MCP 的 `terminal_exec` / `desktop_screenshot` 及 TailRemote 看屏复核。
  - `REPORT-template.md`：记录日期/版本/commit/OS/工具版本（computer-use/TailRemote/Motty）/每步命令/AX 断言/截图路径/结果/阻塞原因，**不含任何 token**。
- 在 `docs/GUI-TESTING.md` 写清本轮新增 UI 的 GUI 检查清单（⌘F、AI 面板导出/温度预设、设置恢复默认、插件配置保存、字号快捷键、右侧面板快捷键等）。
- 若有可用 mac/P16 访问，lane 可对 `main@bbb72d6` 做一次基线探测并报告“可用/阻塞”；**最终合并后的 GUI 验收由主线执行**。
- 验证：`git diff --check`、`bash -n scripts/gui-smoke/*.sh`（如有）；PowerShell 脚本语法静态审查；文档链接/路径存在。

---

## 5. 并行与集成流程

1. **Preflight**（主线）：确认 `main@bbb72d6` 干净、`origin/main` 同步、创建 `rollback/pre-next-max-parallel-20261219`（`git tag -a`）。不改变模型 provider。
2. **建 worktree**：8 条 lane 各从 `main` 建独立分支/worktree；lane 只改自己所有权内的文件；禁止 commit/push。
3. **并行执行**：6 条 SubQ + 2 条 OpenRouter 免费 nemotron 同时跑（已验证 8 条并发成功）；每条 lane 返回：改动文件、测试/检查结果、风险/阻塞。
4. **主线审查/加固**：逐 lane 检查 diff + 跑最小验证；发现安全/边界问题主线先补丁或退回 lane 修正；敏感逻辑（插件权限/审计、sync ignore、搜索上限）优先审查。
5. **集成合并**：主线在 `main` 上逐个/octopus 合并；解决 `state.rs` / `settings.rs` 冲突；合并后 **`cargo clean -p runenote`** 再跑：
   - `cargo check --bin runenote`（0 warnings）
   - `cargo test --bin runenote`（≥371 passed，3 ignored）
   - `scripts/run-acceptance.sh`（15 场景 + 插件 CLI 冒烟 + secret scan；用新增总耗时摘要验证）
   - 新增/修改的验收路径（`--fast`、plugin config CLI、权限确认等）
6. **GUI 验收（新工具）**：主线按 §3 在 mac（Alma computer-use）与 P16（交互 PowerShell 会话）对合并后构建执行 T3/T4；输出 `docs/gui-smoke-2026-12-19.md` 与 `out/gui/` 截图；不可用项明确标 blocked/skipped。Linux 仍以 T1/T2 为准。
7. **文档收口**：更新 `CHANGELOG.md` 未发布条目（不 bump 版本）、README/AGENTS 如涉及新快捷键/命令/测试数、测试基线数字；`git diff --check`。
8. **清理**：删除 8 条 lane worktree/branch、临时目录、验收生成的未跟踪文件（如 `fixtures/runenote.log`、`fixtures/sync-state.json.bak` 等）；保留回退 tag 与截图证据（已追踪的 `out/`）。
9. **提交与远端**：主线提交到 `main`，`git push origin main`（Forgejo）；按 §2 在验收通过后决定并执行 `git push github main`（不动 tag/Release）。最终报告三行：做了什么 / 验证证据 / 遗留/阻塞。

---

## 6. 验收硬门槛（合并后必须全部满足）

- [ ] 8 条 lane 全部有明确结果；无丢弃 lane、无生产逻辑整块后退；如某 lane 被阻塞，记录原因并保留其余成果。
- [ ] `cargo check --bin runenote` = **0 warnings**。
- [ ] `cargo test --bin runenote` ≥ 371 passed / 0 failed / 3 ignored（新增测试数逐 lane 统计）。
- [ ] `scripts/run-acceptance.sh` 全绿（15 场景不变；截图无缺失/过小；插件 CLI 冒烟/密钥扫描通过）。
- [ ] 新增文档/脚本：`bash -n`/`git diff --check` 通过，文档引用的命令/参数与实现一致。
- [ ] **GUI 测试**：mac T3 成功（至少启动+首页截图+设置→插件/关于 AX/文本断言；如果锁屏/权限缺失则 blocked 并写原因）；P16 T4 成功或明确 skipped/blocked；不允许用 headless 截图代替 GUI 结论。
- [ ] 无凭据/个人路径/未跟踪临时产物进入提交；`git status` 干净。
- [ ] 回退点 tag 存在；lane worktree/branch 清理完成；`origin/main` 已同步（GitHub 同步按 §2 记录结果）。
- [ ] 用户确认前的状态：本任务书只是草案，未触发以上任何步骤。

---

## 7. 明确不做 / 本轮不碰

- 不考虑 Beam Contributor / Iceman Contributor Free；不改 magpie/OpenCode Go/Alma provider 配置。
- 不 bump 版本号、不打 tag、不创建/更新 GitHub Release、不写 R2 release。
- 不做 P4 SQLite 派生索引（按需触发）；不做真实 EdgeEver 发布（只保持 dry-run/测试）；不新增依赖、不使用 `unsafe`、不做 OS 沙箱。
- 不改 RuneNote 的远端地址策略为 GitHub 主源（Forgejo `origin` 仍是主源）。
- 不改用户真实 vault/app_dir；所有测试用临时目录/`fixtures`；不打印凭据。
- 不为了数量制造无价值 lane；每 lane 必须有可验证产出和测试/证据。

---

## 8. 用户确认与执行记录

- **2026-12-19 用户确认**：按本方案执行；已补充 `remote-desktop` 三件套（Alma computer-use + TailRemote 看屏 + Motty MCP）作为 GUI 测试/复核能力；Beam/Iceman 不考虑；GitHub 在验收通过后按 §2 由主线决定同步。
- 执行时按 §5：先建回退点 `rollback/pre-next-max-parallel-20261219`，再开 8 条 lane；完成后回填实际结果、测试数、GUI 证据与远端状态。

### 执行结果回填（2026-12-19）

- 8 条 lane 全部完成并合入 main（`editor-find` / `ai-panel-ux` / `sync-ops-polish` / `vault-search-perf` / `settings-discoverability` / `plugin-permission-audit` / `docs-release-ops` / `gui-test-harness`）；合并冲突一处（`state.rs` 测试块）由主线手工合并。
- 权威验证：`cargo check --bin runenote` 0 warnings；`cargo test --bin runenote` **430 passed / 0 failed / 3 ignored**；`scripts/run-acceptance.sh` 完整模式与 `--fast` 均通过（修复验收脚本可选场景输出变量 `$out/$shot` 后复跑）。
- GUI 验收：mac T3 用 `alma cu` 验证了合并后 `23bd045` debug 构建（窗口/首页/设置 AI 温度预设/复制对话入口/插件列表/权限确认）；键盘和弦因 app 在后台被 `alma cu` 策略拒绝，标 BLOCKED；P16 T4 因本轮无 Windows 构建标 BLOCKED/SKIPPED。详细证据：`docs/gui-smoke-2026-12-19.md`、`out/gui/2026-12-19-23bd045-mac/`。
- 领回退点：`rollback/pre-next-max-parallel-20261219`（`bbb72d6`）；本轮结束 main `23bd045` 已推 `origin/main`（Forgejo）。GitHub 同步按 §2 在最终确认/验收全绿后处理。
- 已知遗留：`sync.ignore` 仅 S3 模式覆盖，Hub 模式 `hub.rs::local_map` 未接；T3 前台键盘快捷键需人工/前台补测；T4 待 Windows 构建；GUI 报告不伪造通过。
