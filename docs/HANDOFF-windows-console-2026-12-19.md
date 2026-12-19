# P16 Windows 控制台弹窗交接（2026-12-19）

来源线程：`mxuhp7tb7qc64xge0ro`（P16 wgpu GPU 弹窗来源与解决）
状态：**主线已处理（2026-12-19）** —— ① 已加 Windows GUI 子系统 + release CI 守卫 + 文档；② P16 pid 33316 已正常退出、遗留控制台清理完毕；本文件入库留档。

## 现象

P16（Windows 11，双显卡 Intel UHD Graphics + NVIDIA）上出现黑色控制台窗口，内容有一行：

```
rune: GPU "Intel(R) UHD Graphics" (wgpu; Dx12, IntegratedGpu): the GPU driving the primary display
```

而且 RuneNote 每次启动（Explorer 双击 / 终端 / 更新后）都会带出一个控制台黑窗。

## 已查清的原因（证据）

1. **Windows 二进制全是控制台子系统（CUI）**：
   `runenote-0.2.0.exe`、`runenote-0.2.1.exe`、`runenote-0.3.0.exe` 的 PE OptionalHeader.Subsystem 均为 `3`（WINDOWS_CUI），不是 `2`（WINDOWS_GUI）。
   `src/main.rs` 顶部只有 `#![deny(unsafe_code)]`，没有 `#![windows_subsystem = "windows"]`（或 `cfg_attr`）。
2. **那行 `rune: GPU ...` 是 rune 框架对双 GPU 的一次性诊断**：
   依赖 `rune` 的 `crates/rune-gpu/src/pick.rs::log()`：当枚举适配器数 > 1 且是本进程第一次选 GPU 时，`eprintln!` 打一行（`RUNE_GPU_LOG=1` 只是让每次 pick 都打；**这条触发条件不依赖环境变量**，见 `pick.rs:659-665`）。P16 有核显 + 独显两个适配器，所以每次启动都会打。GUI 子系统下 stderr 无控制台自然不可见；CUI 下就显示在黑窗里。
3. **这次留在桌面上的那个窗口是谁留下的**：
   今天 20:41:37 的 RuneNote v0.3.0 更新 E2E（交互式计划任务 helper `C:\Users\xiebing\Downloads\rn-rc\upd-helper.ps1`，已删）启动了 `runenote-0.2.1.exe`（pid 33788），20:42:09 点击「重启更新 0.3.0」拉起 `runenote-0.3.0.exe`（pid 33316），0.2.1 退出。新进程继承了 0.2.1 的控制台（conhost 30480 / Windows Terminal pid 15464 的窗口），所以窗口一直挂着。`runenote.log` 两行与 `docs/gui-smoke-2026-12-19.md` 的「新进程 pid 33316」「已更新的 0.3.0 保留运行」对得上。
   - 目前 `runenote-0.3.0.exe` pid 33316 仍在 session 1 运行（`--vault C:\Users\xiebing\Documents/RuneVault`，父进程 33788 已不存在）。
   - 该 terminal 窗口标题/Tab 显示 `C:\Users\xiebing\AppData\Roaming\RuneNote\bin\runenote-0.2.1.exe`（还有一个管理员 PowerShell 窗口同属 WT 15464）。**直接关窗口可能把 RuneNote 一起结束**（它 attached 到该控制台）。

## 交给主线处理的两件事

### 1. 根治：Windows 版改用 GUI 子系统

- 在 `src/main.rs` 加 `#![cfg_attr(windows, windows_subsystem = "windows")]`（或仅 release 生效的写法；注意 `#![deny(unsafe_code)]` 与 CLI 子命令）。
- 需要处理的边界：`serve` / `mcp` / `--version` / `--help` 是控制台子命令。可选方案：
  - 拆一个 `runenote-cli`（console 子系统）或只有在需要输出时才 attach 父控制台（若引入 windows API 会碰 `unsafe`，要评估项目原则）；
  - 或 GUI 子系统下 stdout 被重定向（管道/文件/CI）时照常输出，交互式终端不显示控制台文本，需在文档说明。
- 验收建议：
  - Windows release 资产 PE 子系统 = 2（可加 CI 检查：解析 PE OptionalHeader.Subsystem 或 `objdump -p` 断言）；
  - P16 上 Explorer/快捷方式启动不再出控制台窗口；`--version`、`serve` 原有行为不回归；
  - 不需要改 rune 的 GPU 诊断（GUI 子系统下 stderr 不可见）；如果保留 console 仍想静音，需要在 rune 上游/依赖打补丁（当前版本 `RUNE_GPU_LOG=0` 关不掉 adapters>1 的那条，已验证源码）。
- 发版后记得更新 P16 上的 `runenote-0.3.0+` 资产，并考虑是否删掉 Alma 的临时 VBS 启动器（见下）。

### 2. 清理 P16 上遗留的控制台窗口 + 以后 E2E 不要留

- 现状：`runenote-0.3.0.exe` pid 33316 还挂在旧控制台上（见上）。
- 清理方式（二选一）：
  - 正常退出 RuneNote（关主窗口/托盘退出），确认 pid 33316 消失，Windows Terminal 那个 `runenote-0.2.1.exe` 窗口随之关闭；
  - 或 `taskkill /PID 33316`（先确认没有未保存内容），再关掉 Windows Terminal 窗口（pid 15464 的对应标签/窗口）。
- 之后如需重新打开 RuneNote，可用 Alma 建好的隐藏启动器（见「Alma 已做的缓解」），或等新 GUI 子系统版本。
- E2E helper 改进：启动被测 exe 用隐藏方式（`wscript //B launch-hidden.vbs` 或 `Start-Process -WindowStyle Hidden`），并及时清理测试残留进程；不要把「已更新的 0.3.0 保留运行」的控制台实例留到用户桌面。

## Alma 已做的缓解（第 3、4 项，已落地 P16，2026-12-19 22:22-22:24）

不属于主线代码，只是用户日常不再看到黑窗的临时措施；主线发 GUI 版本后可保留作兜底（也可删）。

- RuneNote 隐藏启动器：`C:\Users\xiebing\AppData\Roaming\RuneNote\launch-hidden.vbs`
  - 读取 `AppData\Roaming\RuneNote\bin\current` 和 `config.json` 的 `vault_path`，用 `WshShell.Run(..., 0, False)` 隐藏启动当前版本 exe。
  - 新建快捷方式：桌面 `RuneNote.lnk`、开始菜单 `Programs\RuneNote.lnk`（目标 `wscript.exe //B "...\launch-hidden.vbs"`，图标取当前 exe）。
- 计划任务改隐藏包装（原 XML 已备份）：
  - `AlmaSshAgentKeys` → `wscript.exe //B "C:\Users\xiebing\.config\alma\bin\ssh-agent-load-hidden.vbs"`（调原 `.cmd`，`shell.Run(..., 0, True)` + 退出码回传）。实测启动 result=0、ssh-add 密钥在。
  - `WeChatArchiveDaily` → `wscript.exe //B "C:\Users\xiebing\moect-cli\wx_daily_hidden.vbs"`（调原 `wx_daily.bat`，隐藏等待并回传退出码）。
  - 备份：P16 `C:\Users\xiebing\AppData\Local\Temp\p16-console-fix-backup-20261219\`（两个任务 XML + actions-before.txt），omarchy 同步一份 `~/.config/alma/scratch/p16-console-fix-backup-20261219/`。
- 回滚：删除上述 3 个 vbs + 2 个快捷方式；用备份 XML `Register-ScheduledTask -TaskName <n> -Xml (Get-Content ... -Raw)` 恢复两个任务动作（或 `Set-ScheduledTask` 改回原 cmd/bat）。

## 相关文件/位置

- 调查线程：`alma://thread/mxuhp7tb7qc64xge0ro`
- RuneNote 主线线程：`mxsgd5ijcvq28d0rmqh`（项目 `mxtbyp4bsivvrf34js8`）
- 今天更新 E2E 记录：`docs/gui-smoke-2026-12-19.md`（P16 0.2.1 → 0.3.0 PASS，pid 33316）
- 本机源码：`src/main.rs`（顶部无 `windows_subsystem`）；rune 源码 `~/.cargo/git/checkouts/rune-.../6751b5f/crates/rune-gpu/src/pick.rs:659`


## 主线处理记录（2026-12-19，接单后）

1. **GUI 子系统**：`src/main.rs` 顶部加 `#![cfg_attr(all(windows, not(test)), windows_subsystem = "windows")]`（test 构建保留控制台；保留 `#![deny(unsafe_code)]`，不引入 FFI AttachConsole）。`.github/workflows/release.yml` 的 `windows-x64` build 新增 `Guard Windows GUI subsystem (= 2)` 步骤，解析 PE OptionalHeader.Subsystem 要求等于 2。行为说明补进 `docs/INSTALL.md`「Windows 控制台行为」：重定向/管道/CI 下 `--version/serve/--help` 输出正常；交互终端直接运行需重定向（因为不 attach 控制台）。
2. **P16 遗留清理**：在交互会话用 `CloseMainWindow()` 正常退出 `runenote-0.3.0.exe` pid 33316（WaitForExit 8s = true）；其 OpenConsole/旧控制台随进程退出；WindowsTerminal pid 15464 现只剩管理员 PowerShell 窗口（不是 RuneNote），未关闭。测试临时 `gui-test.* / p16-close-*` 已清理。后续 E2E 仍用隔离 AppDir、helper finally 杀自启进程，不保留常驻测试实例。
3. **真机验证**：由 main 的 `workflow_dispatch`（`publish=false`，不创建 Release）构建 Windows exe，核对 PE Subsystem=2；P16 上用重定向验证 `--version` / `--help` / `serve --help` 输出，并用 `p16-smoke.ps1` 验证 GUI 窗口启动与退出无残留。


## 验证结果（2026-12-19，main `e5d4bd7`）

- `gh workflow run release.yml --ref main -f version=0.3.0 -f publish=false` → run `50502387071` success（未创建/修改 GitHub Release）。
- CI `Guard Windows GUI subsystem (= 2)` 通过；下载 `bin-windows-x64` artifact（run 505023871? 实际 run `50502387071`）核对 PE：`magic=0x20b, subsystem=2`, size 54,006,784。
- P16 上 `Start-Process ... -RedirectStandardOutput/-RedirectStandardError` 实测：`--version` → `RuneNote 0.3.0`；`--help` / `serve --help` / `sync --help` 均正常输出，exit 0。
- P16 上 `p16-smoke.ps1` 用 GUI 子系统 exe（隔离 AppDir/VaultPath）PASS：窗口 1618×1047、Ctrl+, 设置截图、helper 退出后无残留 runenote 进程。
- 遗留 P16 清理：pid 33316 已通过交互会话 `CloseMainWindow()` 正常退出；其控制台/OpenConsole 消失，剩余 WindowsTerminal 15464 只是管理员 PowerShell 窗口未关闭；临时测试脚本/exe/结果文件已清；旧 0.3.0 CUI 二进制仍在正式 bin，等 v0.3.1 发布后替换（临时仍有隐藏启动器兜底）。
