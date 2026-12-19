# RuneNote 安装、自启与更新（三端）

本文说明三端快捷入口与自启的安装/更新/移除。所有脚本在 `scripts/install/`，**默认 dry-run（只打印将做的动作，不写入任何文件）；传入 `--apply`（macOS/Linux）或 `-Apply`（Windows）才真正写入**。
脚本不杀进程、不改 OpenSSH、不写凭据/token；快捷入口始终执行 `<app_dir>/bin/current` 所指的版本。

> 启动器说明：macOS 的 `runenote-launcher`、Linux 的 `runenote-launcher`（`.desktop` 的 Exec）和 Windows 的 `runenote-launcher.vbs` 都会在每次启动时读取 `bin/current`，所以自动更新（切换 `bin/current`）后无需重新生成快捷入口；旧版 `Exec` 写死版本的安装需重跑一次安装脚本。


## 1. 应用数据目录与 bin/ 布局

| 平台 | app_dir（可用 `RUNENOTE_APP_DIR` 覆盖） |
|---|---|
| Linux | `~/.config/runenote` |
| macOS | `~/Library/Application Support/RuneNote` |
| Windows | `%APPDATA%\RuneNote` |

`<app_dir>/bin/` 里放 release 二进制 `runenote-<版本>`（Windows 加 `.exe`），以及文本指针文件：
- `current`：当前使用的版本号，启动器/快捷方式/自启入口均读此文件；
- `previous`：上一版，用于回滚；
- `ignored`：被跳过的版本。

指针由 **autoupdate**（设置 → 关于 → 「重启更新」）维护：下载资产到 `bin/runenote-<版本>`、校验 sha256、写 `bin/current`、`bin/previous`，然后拉起新二进制（不覆盖运行中的文件，Windows 也无文件锁问题）。详见 README §8「自动更新怎么工作」。

## 2. macOS — `scripts/install/macos.sh`

**生成** `~/Applications/RuneNote.app`：
- `Contents/Info.plist`（`CFBundleExecutable=runenote-launcher`，版本取自 `bin/current`）；
- `Contents/MacOS/runenote-launcher`（启动器 shell，`exec <当前二进制> "$@"`）；
- `Contents/Resources/icon.png`——可选，来自仓库 `assets/icon.png`（存在则拷贝，缺失则不写入图标字段）。

**自启（可选 `--autostart`）**：写入 `~/Library/LaunchAgents/com.runenote.autostart.plist`，`RunAtLoad=true`，`ProgramArguments` 指向 `.app` 内的启动器。

**同步定时（可选 `--sync-timer`，与 `--autostart` 独立）**：写入 `~/Library/LaunchAgents/com.runenote.sync.plist`，`Label=com.runenote.sync`，`ProgramArguments="<launcher> sync"`，`StartInterval=3600`，`RunAtLoad=false`，日志写入 `~/Library/Logs/RuneNote/runenote-sync.{out,err}.log`。脚本不自动 `launchctl load`，启用由用户自行执行。

用法：
```bash
scripts/install/macos.sh                          # dry-run：只打印计划
scripts/install/macos.sh --apply                  # 写入 .app
scripts/install/macos.sh --apply --autostart      # 此外写入 autostart LaunchAgent
scripts/install/macos.sh --apply --sync-timer     # 此外写入 1 小时定时同步 LaunchAgent
scripts/install/macos.sh --apply --autostart --sync-timer  # 两者均可并存
```

移除/回滚：`rm -rf ~/Applications/RuneNote.app`；LaunchAgent 先 `launchctl unload`（由用户执行，脚本不自动 load/unload，也不杀进程），再 `rm -f ~/Library/LaunchAgents/com.runenote.autostart.plist`；同步定时同理 `launchctl unload ~/Library/LaunchAgents/com.runenote.sync.plist` 后 `rm -f` 该文件。

## 3. Windows — `scripts/install/windows.ps1`

**生成**（默认 `%APPDATA%\RuneNote`，由 `bin\current` 读当前版本）：
- `bin\runenote-launcher.vbs`：主入口。由 `wscript.exe //B` 调用，**不显示控制台窗口**；读取 `bin\current`，拼接 `bin\runenote-<版本>.exe`，校验存在后经 `WScript.Shell.Run`（窗口样式 1，正常显示）启动，并透传 `WScript.Arguments`。
- `bin\runenote-launcher.cmd`：仅保留供旧入口兼容，不再作为 main 入口。
- 桌面 `RuneNote.lnk` 与 开始菜单 `...\RuneNote\RuneNote.lnk`：目标改为 `wscript.exe`，参数 `//B "<vbs 路径>"`，图标优先用 `assets/icon.png`，缺失则回退到二进制自身/系统默认。

**自启（可选 `-Autostart`）**：注册计划任务 `RuneNoteAutostart`，`/sc onlogon /rl LIMITED`，`/tr` 改为 `wscript.exe //B "<vbs 路径>"`（用户登录的交互会话中启动 VBS 启动器，无控制台窗口，始终跟随 `bin\current` 当前版本）；只注册/删除自己的任务名，**不碰 OpenSSH**。

用法：
```powershell
.\scripts\install\windows.ps1                 # -DryRun：只打印计划（VBS 启动器、快捷方式、任务均按 wscript.exe //B 预览）
.\scripts\install\windows.ps1 -Apply          # 写入 VBS 启动器 + cmd 兼容启动器 + 快捷方式（目标 wscript.exe //B）
.\scripts\install\windows.ps1 -Apply -Autostart # 此外注册登录时启动的 AtLogOn 任务（/tr = wscript.exe //B "<vbs>"）
```

移除/回滚：删除桌面与开始菜单的 `RuneNote.lnk`、`bin\runenote-launcher.vbs`、`bin\runenote-launcher.cmd`；自启移除 `schtasks /delete /tn "RuneNoteAutostart" /f`。

## 4. Linux — `scripts/install/linux.sh`

**生成** `~/.local/share/applications/runenote.desktop`：
- `Exec=<当前二进制>`，`Icon=runenote`；
- 图标文件 `~/.local/share/icons/hicolor/256x256/apps/runenote.png` 来自 `assets/icon.png`（存在则拷贝，缺失时 `.desktop` 仍生成，并提示把图标放到该路径）；
- 二进制缺失时 `.desktop` 仍生成，但 stderr 提示“目标二进制不可见……启动时会报错”。

**自启（可选 `--autostart`）**：写入 systemd 用户单元：
- `~/.config/systemd/user/runenote-sync.service`：`Type=oneshot`，`ExecStart=<当前二进制> sync`；
- `~/.config/systemd/user/runenote-sync.timer`：`OnCalendar=hourly`，`Persistent=true`。

写入后由用户自行执行 `systemctl --user daemon-reload && systemctl --user enable --now runenote-sync.timer`（脚本不替用户启用，也不操作正在运行的任务）。

> `runenote sync` 为无窗口同步子命令（`runenote sync --help` 可发现），v0.3.1+ 正式版已包含；旧版本（<0.3.1）只安装 `.desktop`，不建议 `--autostart`。

用法：
```bash
scripts/install/linux.sh                    # dry-run：只打印计划
scripts/install/linux.sh --apply            # 写入 .desktop（+ 图标）
scripts/install/linux.sh --apply --autostart  # 此外写入 systemd 单元
```

移除/回滚：`rm -f ~/.local/share/applications/runenote.desktop` 及图标；systemd 自启移除 `systemctl --user disable --now runenote-sync.timer`，再 `rm -f` 两个单元文件。

## 5. 与自动更新的关系

- autoupdate 负责把新版下载到 `bin/runenote-<版本>` 并把 `bin/current` 指向它（README §8）；**本目录脚本只负责“入口”**：快捷方式/`.app`/`.desktop`/启动器都读 `bin/current`，因此**更新后无需重装快捷入口**，下次启动即是新版。
- 与 autoupdate 互不替代：autoupdate 由应用内「检查更新 / 重启更新」触发；本脚本由用户在 shell/PowerShell 里手动运行（默认 dry-run）。
- 回滚版本：设置 → 关于「切换并重启」（把 `current` 切回 `previous`），或手动改写 `bin/current` 为旧版本号；`bin/previous` 始终保留上一版，`bin/ignored` 记录被跳过的版本。

## 6. 回滚 / 彻底移除一览表

| 入口 | 文件/任务 | 移除方式 |
|---|---|---|
| macOS App | `~/Applications/RuneNote.app` | `rm -rf`（用户执行） |
| macOS 自启 | `~/Library/LaunchAgents/com.runenote.autostart.plist` | `launchctl unload` → `rm -f`（用户执行） |
| Windows 快捷方式 | 桌面 + 开始菜单 `RuneNote.lnk`，`bin\runenote-launcher.vbs`、`bin\runenote-launcher.cmd` | 删除文件（用户执行） |
| Windows 自启 | 计划任务 `RuneNoteAutostart` | `schtasks /delete /tn "RuneNoteAutostart" /f` |
| Linux 桌面条目 | `~/.local/share/applications/runenote.desktop` | `rm -f`（用户执行） |
| Linux 自启 | `~/.config/systemd/user/runenote-sync.service/.timer` | `systemctl --user disable --now …` → `rm -f` |
| 版本回退 | `bin/current` ← `bin/previous` | 设置→关于「切换并重启」或手动改写指针 |

彻底退出：按上表移除各平台入口，并按需删除 `<app_dir>/bin`（autoupdate 已下载的历史版本会一并清理，保留 `current` 指向的正在运行的版本时请先退出应用）。

## 7. 安全约束

- 所有脚本默认 dry-run，不写入任何文件；`--apply` / `-Apply` 才执行写入。
- 不写入任何 token/凭据/个人配置（`runenote serve` 的 Hub token 仅由用户在设置里填写，见 `docs/serve-hub.md` 鉴权与日志脱敏章节）。
- 不杀已有进程、不改 OpenSSH（Windows 侧只注册/删除自己的计划任务名）、不修改系统 OpenSSH 目录。
- 不覆盖运行中的二进制（与 autoupdate 保持一致）。

## 8. 相关文档

- README §5「下载与运行」：三端 release 二进制与首次启动
- README §8「自动更新怎么工作」：`latest.json` manifest、`bin/current|previous|ignored` 指针
- `docs/serve-hub.md`：`runenote serve` 同步中心与 Hub token 使用
- `docs/PLAN-v0.3.1-daily-2026-12-19.md` L6/L7：lane 验收与 `runenote sync` CLI（0.3.1+）
- `docs/ASSETS-REMOTE.md`：图片/附件普通文件与相对路径约定、R2/S3 同路径镜像与外链模式（预留接口，不改 Markdown 链接）
- `docs/recipes/competitor-analysis.md`、`examples/plugins/competitor-analysis/`：插件 recipe（模板 + 提示词）示例
- `docs/PLAN-v0.3.2-stabilize-2026-12-20.md`：本批 `runenote check-note`、AI 写回/选区、图片粘贴与附件同步的关键契约与三面红旗


## Windows 控制台行为（v0.3.1+）

Windows 版 `runenote.exe` 使用 **GUI 子系统**（PE `Subsystem = 2`），从桌面/开始菜单/快捷方式/更新器启动时**不再弹出黑色控制台窗口**；release CI 会校验 PE 子系统。

CLI 子命令（`--version`、`--help`、`serve`、`sync`、`plugins`、`publish`、`init`、`template`）保持原有输出逻辑，但 GUI 子系统没有自动附加控制台：

- **重定向/管道/CI 下输出正常**：`runenote.exe --version > version.txt 2>&1`、`Start-Process -RedirectStandardOutput`、脚本/CI 捕获都能拿到 stdout/stderr；`serve` 建议 `runenote.exe serve ... > hub.log 2>&1` 或交给服务管理器。
- **直接交互式运行**（在 PowerShell/cmd 里直接敲 `runenote.exe --version`）不会显示文本，因为进程未附加控制台——这是为了保持 `#![deny(unsafe_code)]` 不引入 `AttachConsole` FFI；需要看输出时用重定向或 `| Out-String`/`> out.txt`。
- GUI 启动（Explorer/快捷方式）不会创建控制台；更新器/计划任务启动旧版控制台 exe 时若还挂着终端窗口，先正常退出 RuneNote（`CloseMainWindow` / 关闭主窗口）再关闭终端窗口，不要直接强关终端导致进程被一起结束。
- 安装脚本生成的快捷方式与 AtLogOn 任务均走 `wscript.exe //B "<vbs 路径>"`（见 §3 Windows），因此从桌面/开始菜单/登录自启发起的 RuneNote 同样不弹黑窗；仅在 PowerShell/cmd 里直接敲 `runenote.exe` 才会因 GUI 子系统未附加控制台而不显示文本。
