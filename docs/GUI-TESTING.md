# GUI 测试指南（T0–T4）

> 适用版本：0.2.x（本文件 2026-12-19 由 `gui-test-harness` lane 产出）。
> 本 lane 只负责把 GUI 测试流程固化成可复用的脚本 / 清单 / 模板；
> **T3（macOS）与 T4（Windows P16）的最终执行由主线在合并后的构建上完成**，不在 lane 分支上签字。
> 具体远程桌面命令与坑以 `~/.config/alma/skills/remote-desktop/SKILL.md` 为准。

## 0. 原则（不做假通过）

1. **分层证据**：每一层只证明它能证明的东西；headless 截图（T1）**不能**冒充真实 GUI 交互（T3/T4）。
2. **环境不可用就写 blocked / skipped**：锁屏、未授权 TCC、无交互会话、工具缺失 → 明确记录原因，**不得**记成 PASS。
3. **先落盘再判断**：截图 / 原始命令输出先写到证据目录，再根据内容判定 PASS/FAIL/BLOCKED；报告引用路径。
4. **不写凭据**：报告、文档、脚本里只出现脱敏 URL 与 secrets 路径，绝不出现 TailRemote token、Motty token、API key。
5. **不用真实 vault**：GUI 冒烟用隔离的 `RUNENOTE_APP_DIR` 与临时 vault，不碰用户真实笔记。

## 1. 测试矩阵 T0–T4

| 层 | 工具 | 能证明什么 | 限制 | 本仓库入口 |
|---|---|---|---|---|
| **T0** 静态 / 单元 | `cargo check` + `cargo test` | 逻辑、状态机、数据格式、0 warnings | 不能证明窗口 / 交互 | `just check` / `just test` |
| **T1** Headless 渲染 | `runenote --scene <name> --snap out/<name>.png`（**仅 debug 构建**） | 15 个场景可见、布局 / 文字可读、PNG 稳定 | 不覆盖真实输入、点击、窗口焦点 | `just scene <name>` |
| **T2** Linux 全链路验收 | `scripts/run-acceptance.sh`（`--fast` 跳过截图） | 测试 + 15 场景截图 + 插件 CLI 冒烟 + 密钥扫描 | 不是交互式 GUI 测试 | `just acceptance` |
| **T3** macOS GUI 自动化 | **Alma computer-use**：`alma cu`（`status/doctor/list_apps/windows/get_app_state/press_key/click/type_text/shot`）或 `computer-use` MCP | 窗口出现、AX 树可见元素 / 文案、快捷键与点击后的真实界面变化、真实截图 | 需已解锁图形会话；需 Accessibility + Screen Recording 权限；`alma cu` 仅 macOS helper | `scripts/gui-smoke/macos.sh` |
| **T4** Windows (P16) GUI 自动化 | PowerShell **交互式计划任务** + DPI-aware 截图；或 **Motty MCP**（`motty__terminal_exec` / `motty__desktop_screenshot`）；**TailRemote** 供人眼复核 | Windows 真实窗口启动、可见文案、截图、关键点击 | 不能从 SSH session 0 直接开窗；Motty 只认 `Host: 127.0.0.1`（走 Alma 本机隧道）；失败须标 skipped/blocked | `scripts/gui-smoke/p16-smoke.ps1` |

## 2. 前置条件

### 2.1 macOS（T3）

- **图形会话已解锁**（锁屏 / 屏保状态下无法自动化）。
- **TCC 权限**：系统设置 → 隐私与安全性 → **辅助功能（Accessibility）** 与 **屏幕录制（Screen Recording）** 都授予运行 `alma cu` 的进程；改权限后通常要退出重开相关 app。
- `alma cu` 可用（Alma computer-use helper 已构建并安装），或 `computer-use` MCP 已接入。
- 自检：
  ```bash
  alma cu doctor        # 期望报告 helper 存在、权限已授予
  alma cu list_apps     # 能看到正在运行 / 最近使用的 app
  ```
  在 Linux 上 `alma cu doctor` 会显示 `platform: linux`、`helper: NOT FOUND`，这是正常的（T3 不适用）。
- **TailRemote 看屏**（供人眼 / 主线复核）：地址和凭据来自 `~/.config/alma/secrets/tailremote.env`（600）。
  文档 / 报告只写 `http://<host>:7442/t/<redacted>` 形式与 secrets 路径，**不贴完整链接或 token**。

### 2.2 Windows P16（T4）

- P16 上有人已登录的**交互会话（session 1）**；SSH 登录是 session 0，**看不到桌面**。
- PowerShell 可用；计划任务以 `-LogonType Interactive -RunLevel Limited` 在登录用户会话里启动 GUI。
- **Motty MCP**（Alma 里 `motty__*`）：`motty__list_sessions`、`motty__terminal_exec`、`motty__desktop_screenshot` 等。
  链路是 Alma → `http://127.0.0.1:34090/mcp`（本机 SSH 隧道）→ P16 上的 Motty；**Motty 只接受 `Host: 127.0.0.1`**，不能直连 `192.168.x.x:34090`。
- **TailRemote 看屏**：同 2.1，只引用 secrets 路径与脱敏 URL。
- **不要碰 OpenSSH 目录**（`C:\ProgramData\ssh`、用户 `.ssh`）；GUI 冒烟只操作自己的计划任务和临时目录。

### 2.3 Linux（T0/T1/T2）

- Rust 工具链由 `rust-toolchain.toml` 钉死（1.99.1）。
- headless 截图只在 **debug** 构建可用；场景列表见 `src/app.rs` 的 `SCENES`。
- 若本机有 Xvfb / 真实 X 会话，可额外跑交互测试，但**不是本轮硬门槛**。

## 3. 执行步骤

### T0 静态与单元

```bash
cargo check --bin runenote     # 必须 0 warnings
cargo test --bin runenote     # 期望 371 passed, 3 ignored
```

### T1 Headless 渲染

```bash
cargo build --bin runenote
RUNENOTE_APP_DIR=fixtures ./target/debug/runenote \
  --vault fixtures/vault --scene settings --snap out/04-settings.png
```

15 个场景：`home preview light palette settings ai mcp skills sync-settings search daily keys-help focus-mode search-empty plugins`。

### T2 全链路验收

```bash
./scripts/run-acceptance.sh
```

> 说明：`scripts/run-acceptance.sh --fast` 跳过 headless 截图渲染/截图校验，但仍跑 check/test/插件 CLI 冒烟/密钥扫描；默认不带参数仍渲染并校验全部 15 场景。需要更快迭代时用 `--fast`，发布前用完整默认模式。
> 若后续 lane 新增了参数，以脚本实际实现 / `--help` 为准。

### T3 macOS（`scripts/gui-smoke/macos.sh`）

```bash
# 直接对已运行的 RuneNote 执行（通过 pid 或 bundle）
scripts/gui-smoke/macos.sh --pid <pid>

# 或先启动一个隔离实例再测
scripts/gui-smoke/macos.sh --exe ./target/debug/runenote --vault fixtures/vault

# 证据默认写到 out/gui/
scripts/gui-smoke/macos.sh --exe ./target/debug/runenote --out out/gui
```

脚本依次：检查平台 / 工具 → `alma cu doctor` → 列窗口并记录 bounds → 截图 → `press_key cmd+comma`（即 `⌘,`）→ 读 AX 树确认设置页可见 → `Escape` → 再截图。每步输出 `PASS/FAIL/BLOCKED/SKIPPED` 与截图路径。

### T4 Windows P16（`scripts/gui-smoke/p16-smoke.ps1`）

在 P16 的 PowerShell（可从 Motty `terminal_exec` 或 SSH 进入）执行：

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File .\scripts\gui-smoke\p16-smoke.ps1 `
  -ExePath "C:\path\to\runenote.exe" `
  -VaultPath "C:\temp\gui-smoke-vault" `
  -OutDir "$env:TEMP\runenote-gui-smoke"
```

脚本会注册一个**交互式计划任务**在 session 1 启动 exe、等待主窗口、做 DPI-aware 截图并查询窗口 bounds，然后把结果写回 `OutDir`，最后注销任务并清理临时文件。

也可以用 Motty MCP 替代 / 辅助：

- `motty__terminal_exec`：在 P16 上跑上面的命令；
- `motty__desktop_screenshot`：直接抓桌面截图；
- **TailRemote**：人眼实时复核（含锁屏 / UAC / 登录）。

## 3.5 更新 E2E 自动化（可选，0.3.x+）

> 入口：`scripts/gui-smoke/p16-update-e2e.ps1`（Windows P16）与
> `scripts/gui-smoke/macos-update-e2e.sh`（macOS）。  
> 这两个脚本验证的是**自更新链路**：旧版本启动 → 后台下载新版本 → 点状态栏「重启更新」→
> 新版本进程运行且 `bin/current` 指向新版本。它们不替代 T0–T4，只在有真实新版本时执行。

### 前置条件

- 更新源可访问，且目标版本已发布（`latest.json` 里能看到 `-NewVersion`）；没有新版本时脚本只会等到超时，**不要**用它跑日常冒烟。
- 真实 `config.json` 里 `update.enabled=true` 且 `update.url` 非空（P16 脚本会复制真实配置，只改 `vault_path`，**不打印**文件内容）。
- P16：已登录的交互式桌面会话（SSH 是 session 0，必须用交互式计划任务开 GUI）。
- macOS：已解锁图形会话，`alma cu` 的 Accessibility + Screen Recording 权限已授予。
- 留出约 1–5 分钟和足够磁盘（下载 >50MB）。

### P16（Windows）

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File .\scripts\gui-smoke\p16-update-e2e.ps1 `
  -OldExe "C:\Users\xiebing\Downloads\runenote-0.3.0.exe" `
  -OldVersion 0.3.0 -NewVersion 0.3.1
```

默认在 `%USERPROFILE%\Downloads\rn-upd-e2e-<timestamp>` 建全新隔离目录：`app\`
（复制旧 exe 为 `bin\runenote-<old>.exe`，写 `current`/`previous`，复制真实 `config.json`
并只改 `vault_path`）、`vault\`、截图与 `result.json`。脚本注册一个
`-LogonType Interactive -RunLevel Limited` 的临时计划任务启动旧 exe，等
`runenote-<new>.exe` >50MB 且连续两次 2 s 采样大小不变，再等 10 s；随后
`ShowWindow`/`SetForegroundWindow`、发 `Ctrl+,`、1 s 后 `Esc`、2 s 后截图并按窗口比例点击，
最多等 20 s 看新进程与 `bin/current`，最后截图、正常关闭新进程、兜底清理本脚本启动的隔离进程
（按 pid + 镜像路径双重校验，绝不杀无关 RuneNote），注销任务。

常用参数：`-AppDir`、`-VaultPath`、`-OutDir`、`-TaskName`、`-ChipRelX 0.545`、
`-ChipRelY 0.976`、`-KeepRunning`（保留进程）。退出码沿用 §5：0 PASS / 1 FAIL / 2 BLOCKED / 3 SKIPPED。

### macOS

```bash
scripts/gui-smoke/macos-update-e2e.sh --old-version 0.3.0 --new-version 0.3.1
# 想保留更新后的实例：
scripts/gui-smoke/macos-update-e2e.sh --old-version 0.3.0 --new-version 0.3.1 --keep-running
```

默认驱动**真实 app dir**（`~/Library/Application Support/RuneNote`，可用 `--app-dir` 或
`RUNENOTE_APP_DIR` 覆盖）：先停掉 `bin/runenote-<old>`，再启动旧二进制，轮询新二进制
大于 50MB 且大小稳定（若提供了 `latest.json` 还会校验 sha256），用
`alma cu windows <pid> --json` 取 bounds，`raise` → `cmd+,` → `Escape` → 截图 →
`click --pixel`（`bounds.x + 0.545w`, `bounds.y + 0.984h`）→ 轮询 `bin/current` 与
新 pid → 截图 → `result.json`。默认结束时关闭它启动的实例；`--keep-running` 保留。
脚本兼容 macOS 自带的 bash 3.2。

### 已验证 / 未验证边界

- **P16 0.3.0 → 0.3.1 实测**：状态栏「重启更新 0.3.1」文字在 1618×1047 窗口内约
  x=839..925、y=1017..1028，即相对窗口左上角约 `(0.545w, 0.976h)`；早先按 `0.984h`
  点击偏低，点不到。下载完成判据是 `runenote-<new>.exe` >50MB 且两次采样不变（约 54MB），
  之后还要再等几秒让状态栏刷新。打开模态设置时点状态栏无效，必须先 `Esc` 关掉。
- **P16 自动点击在 0.3.1 上未 PASS**：当时自动点击没有成功切换，最终用官方 exe 手动切换兜底；
  因此本脚本的默认 `0.976h` 来自实测文字位置，**下一版仍需实跑验证**。脚本绝不把
  「下载完成」当成 PASS：必须看到新进程 + `bin/current` 切换。
- **macOS 实测**：1280×800 窗口下状态栏更新芯片相对约 `(0.545w, 0.984h)`；打开设置后先
  `Esc` 再点。屏幕坐标 = `bounds.x + 0.545w`, `bounds.y + 0.984h`。本 lane 在 Linux 上，
  没有 mac，`macos-update-e2e.sh` 只做了 `bash -n` 与静态审查，未在 mac 上端到端实跑。
- 两个脚本都要求「新进程出现 + current 切换 + 截图存在」才算 PASS；任一步失败写
  `result.json` 并以 FAIL/BLOCKED 退出，不输出 PASS。

## 4. 证据格式

- 目录：`out/gui/`（本地证据，**不提交**）。每次运行一个子目录：`out/gui/<YYYY-MM-DD>-<version>-<commit>/`。
- 每步至少一条记录：`时间 | 层 | 命令 | AX/文本断言 | 截图路径 | 结果 | 阻塞原因`。
- 截图命名：`01-window.png`、`02-settings.png`、`03-after-escape.png` …… 与步骤顺序一致。
- 汇总报告用 `scripts/gui-smoke/REPORT-template.md` 填写，最终主线产出 `docs/gui-smoke-<date>.md`。
- 截图中不得出现真实 API key / token；测试用隔离 app dir 与占位凭据。

## 5. blocked / skipped / fail 规则

脚本统一退出码（`macos.sh` 与 `p16-smoke.ps1` 一致）：

| 退出码 | 含义 | 何时使用 |
|---|---|---|
| `0` | **PASS** | 所有必测步骤通过 |
| `1` | **FAIL** | 环境正常但断言失败（窗口不存在、设置页没出现、截图缺失等） |
| `2` | **BLOCKED** | 环境 / 工具 / 权限 / 锁屏 / 无交互会话导致**无法测试** |
| `3` | **SKIPPED** | 平台不适用或本轮未覆盖 |

判定细则：

- **BLOCKED ≠ PASS**：锁屏、TCC 未授权、`alma cu` 不存在、计划任务起不来、Motty 通道断开 → BLOCKED，并在报告里写清原因与已尝试的命令。
- **SKIPPED**：例如在 Linux 上跑 T3/T4；或某个 UI 项本轮未实现（写 N/A 而不是勾选）。
- **FAIL**：工具能跑但结果不对（窗口标题不对、`⌘,` 后设置页没出现、截图空白）→ 需要修代码或修测试，而不是改判。
- 最终验收报告里 BLOCKED / SKIPPED 的项必须列出来，并说明未覆盖的风险。

## 6. 与 `scripts/run-acceptance.sh` 的关系

- `run-acceptance.sh` = **T0 + T1 + T2**：check、全量测试、15 个 headless 场景、插件 CLI 冒烟、密钥扫描。它是合并前必须过的门。
- GUI 冒烟（T3/T4）= 在 run-acceptance 之后、对**同一构建产物**追加的真实窗口 / 交互验证；它**补充**而不是替代 run-acceptance。
- 两者证据分开：run-acceptance 写 `logs/` 与 `out/0x-*.png`；GUI 冒烟写 `out/gui/`。
- 若 GUI 冒烟 BLOCKED，`run-acceptance` 仍可通过，但发布验收报告必须标出 GUI 未覆盖。

## 7. 本轮 UI 检查清单

> 这些项来自本轮并行的 UI lane（L1–L7）。合并后逐项跑；
> **每项至少一个 AX/文本断言 + 一张截图**。未实现或环境不可用的项标 N/A / SKIPPED，不勾选。
> 具体的按钮文案 / 稳定 key 以合并后的实现为准，不要照抄本表的猜测文案。

- [ ] 启动 → 窗口标题 `RuneNote` 存在，尺寸约 1280×800（记录实际 bounds），无 panic / 白屏。
- [ ] **`⌘F` / `Ctrl+F` 查找**：编辑器里出现查找条，输入关键词显示命中数；`Esc` 关闭。
- [ ] **AI 面板导出 / 复制**：导出或复制按钮可见且可点击（无真实模型时验证按钮 / toast）。
- [ ] **AI temperature 预设**：设置 → AI，`0.2 / 0.7 / 1.0` chips 可见，点击后输入框数值变化。
- [ ] **设置恢复默认**：`settings-reset-*` 类按钮可见，点击后有确认或 toast。
- [ ] **插件配置保存**：设置 → 插件，3 个 fixture 插件卡片可见；配置输入框 + 「保存配置」按钮存在，点击后有反馈。
- [ ] **字号快捷键**：放大 / 缩小 / 重置快捷键生效，状态栏或设置里能看到当前字号。
- [ ] **右侧面板快捷键**：切换右侧面板显示 / 隐藏，状态无崩溃。
- [ ] **关于页**：应用数据目录文本、打开目录按钮、版本号可见。
- [ ] 关闭 / 重开或 `Esc` 返回首页，状态无崩溃。
- [ ] 可选：更新 E2E 时的「重启更新」。

## 8. 安全与限制

- 只引用 secrets **路径**（`~/.config/alma/secrets/tailremote.env`），不读取、不打印、不复制 token。
- TailRemote 只在内网使用，别把链接发到公网。
- P16 计划任务只注册 / 注销自己的任务名，不修改系统 OpenSSH 配置。
- 本 lane 环境是 Linux，**没有** mac / P16 的可执行权限：`macos.sh` 在非 Darwin 上直接 SKIPPED；`p16-smoke.ps1` 只做了静态审查，未在 P16 实跑。任何「已在 mac/P16 通过」的结论都必须附真实截图与命令输出。


### 3.6 v0.3.2 / v0.3.3 发布与更新验证（2026-12-20）

- **v0.3.2**：tag `v0.3.2`（`68c4473`）；Release run `50529193195` success；`check_release_assets.sh 0.3.2` 全过；R2 latest.json sha `eb1e7ad7…`。mac `0.3.1→0.3.2` E2E PASS（用 `macos-update-e2e.sh`，首次暴露 >50MiB 阈值对 43MiB mac 资产误判，已改 >20MiB）；P16 隔离 `0.3.1→0.3.2` E2E PASS（`p16-update-e2e.ps1`，首次暴露 helper `$error` 与 PowerShell 只读自动变量冲突，改名 `$helperError`）；实际 P16 用官方 exe 切换并验证 VBS 任务启动。
- **v0.3.3**：tag `v0.3.3`（`81fdfac`）；Release run `50533462580` success；`check_release_assets.sh 0.3.3` 全过；R2 latest.json sha `fbb2e846…`。mac `0.3.2→0.3.3` E2E PASS（current=0.3.3, previous=0.3.2, pid 71183，`out/gui/v0.3.3-update-mac/`）；P16 隔离 `0.3.2→0.3.3` E2E PASS（click 978,1118，old 13812 → new 28888，`out/gui/v0.3.3-update-p16/`），正式 bin 已换装 0.3.3。
- **真实剪贴板**：0.3.2 在 mac 隔离实例发现一次粘贴生成 2 个 `assets/pasted-*.png` 且 Markdown 链接嵌套；0.3.3 修复后用官方 0.3.3 隔离实例复测：只生成 1 个 `pasted-20261220-041147.png`，Markdown 完整（`out/gui/v0.3.3-paste-mac/01-preview.png`、`paste-result.txt`）。Linux GUI 点击更新 E2E 未重跑（手工换二进制 + current，timer/service 已核实成功）。
- 三端同步最终收敛：omarchy/mac/P16 均 0.3.3，`seq=24`，`0 uploaded / 0 downloaded / 0 conflicts`。


### 3.7 v0.3.4 真机补测（2026-12-20）

- **mac**：v0.3.3 官方二进制隔离实例真实系统剪贴板 PNG 粘贴已验（单 `assets/pasted-20261220-041147.png`，链接完整），证据 `out/gui/v0.3.3-paste-mac/`；v0.3.4 仅改 AI/插件/脚本，未改剪贴板/预览代码。
- **P16 真实剪贴板自动注入 blocked**：`rn-clip-test` 隔离实例中窗口正常打开、`test.md` 自动打开、`[Windows.Forms.Clipboard]::SetDataObject` 成功（`clip_image=true`）、窗口前台 `foreground=true`，但 `keybd_event` 发送 Ctrl+V（扫描码 0x1D/0x2F，已双次 click 编辑器）文字/图片均未进入编辑器；结果 `assets` 空、note 仍只有标题。判定为 session1 交互任务的合成键盘注入不可靠（非应用保存失败）；不伪造 PASS。P16 剪贴板共享 Rune `ClipboardImage` 代码，`p16-update-e2e.ps1` 与隔离 GUI 冒烟已 PASS；真实剪贴板粘贴需人工在 P16 上按键确认。
- **Linux GUI 点击更新 E2E**：本批未重跑（手工升级 current + 动态 launcher + sync service 已验证）；如实记为未覆盖。
- 临时目录 `C:\Users\xiebing\Downloads\rn-clip-test` 已清理，无 runenote 残留进程。


### 3.8 v0.3.4 更新验证（2026-12-20 05:0x）

- mac `0.3.3 → 0.3.4`：`macos-update-e2e.sh` **PASS**（current=0.3.4, previous=0.3.3, pid 97913；证据 `out/gui/v0.3.4-update-mac/`）。
- P16 `0.3.3 → 0.3.4`：隔离 `p16-update-e2e.ps1` **PASS**（click 978,1118，old 14412 → new 32504；证据 `out/gui/v0.3.4-update-p16/`）；正式 bin 已换装官方 0.3.4（sha `769485af…`，current=0.3.4 previous=0.3.3）。
- Linux GUI 点击更新 E2E 仍未重跑（手工 current + 动态 launcher/sync service 验证成功）；P16 真实剪贴板自动注入仍 blocked（见 §3.7），建议人工在 P16 上按 Ctrl+V 确认一次。


### 3.9 v0.3.5 更新验证（2026-12-20 11:5x）

- mac `0.3.4 → 0.3.5`：`macos-update-e2e.sh` **PASS**（current=0.3.5, previous=0.3.4, pid 40667；证据 `out/gui/v0.3.5-update-mac/`）。
- P16 `0.3.4 → 0.3.5`：隔离 `p16-update-e2e.ps1` **PASS**（old-pid 31408 → new-pid 34236；证据 `out/gui/v0.3.5-update-p16/`）；正式 bin 换装官方 0.3.5（sha `9c377b11…`，current=0.3.5 previous=0.3.4）。
- `runenote conflicts` 只读冲突清单已上线（P16 现有 4 个历史副本仍保留未删）。


### 3.10 v0.3.6 热修复验证（2026-12-20 12:4x）

- **启动无黑窗**：`src/winproc.rs::hide_console` 对 Windows `git`/`tasklist`/插件/MCP/剪贴板子进程统一 `CREATE_NO_WINDOW`；修复启动扫描 `git rev-parse` 与 stale lock `tasklist` 的 cmd 闪窗；新增 `hide_console_accepts_a_command_on_every_platform` 单测。
- **图片粘贴根兜底**：移除 `editor_owns_paste` 跳过；`view::tests::pasting_an_image_with_unfocused_open_editor_still_saves_asset` 覆盖「Edit 标签开着但编辑器未聚焦」；现有聚焦粘贴/文本粘贴测试保持通过。
- **P16 实机 0.3.6**：隔离 app/vault（自动打开 `test.md`、不点击编辑器）→ 写入标准 `PNG` 剪贴板格式 → `SendKeys ^v`：PASS，生成 `assets/pasted-20261220-124132.png` 并保存 `![pasted image](assets/pasted-...)` 到 `test.md`（`attempt1(root) fg=True count=1`）。
- **限制**：若剪贴板只有 `FileGroupDescriptorW`/`FileContents` 虚拟文件（例如某些远程桌面/文件复制，无 PNG/CF_DIB），Rune 的 `ClipboardContent.image()` 不会提供图片；本批未实现虚拟文件解码（需另做 Windows IDataObject stream 读取）。P16 实机测试后已清临时目录；剪贴板被测试图片覆盖（非用户原剪贴板）。
