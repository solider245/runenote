#Requires -Version 5.1
<#
.SYNOPSIS
    RuneNote Windows 安装器 / 自启模板（scripts/install/windows.ps1）。

.DESCRIPTION
    从 %APPDATA%\RuneNote\bin\current 所指的版本生成 RuneNote.lnk 与 VBS 启动器
    到桌面和开始菜单；可选 -Autostart 注册“登录时运行（AtLogOn）”的
    计划任务（只注册自己的任务名，不碰 OpenSSH）。

    0.3.1+ 的 runenote.exe 为 GUI 子系统，启动不应再弹出控制台窗口。主入口
    改为生成 VBS 启动器 runenote-launcher.vbs（由 wscript.exe //B 调用，无控制台；
    读取 bin\current、拼接 runenote-<版本>.exe、校验存在、经 WScript.Shell.Run
    样式 1 启动并转发 WScript.Arguments）。runenote-launcher.cmd 仅保留供旧
    入口兼容，不再作为 main 入口。

    默认 -DryRun：只打印将做的动作，不写任何文件；传入 -Apply 才真正写入。
    不杀进程、不改 OpenSSH、不写凭据/token。脚本为 UTF-8（可退化为 ASCII 只读）。

.PARAMETER Apply
    真正写入文件/计划任务；缺省时仅打印干跑计划。

.PARAMETER DryRun
    显式干跑（即缺省行为），与 -Apply 互斥。

.PARAMETER Autostart
    注册计划任务 RuneNoteAutostart（/sc onlogon /rl LIMITED），启动 VBS 启动器，
    从而始终跟随 bin\current 的当前版本，且不弹控制台窗口。

.PARAMETER AppDir
    RuneNote 应用数据目录，缺省 %APPDATA%\RuneNote（可用环境变量覆盖）。
    bin\current 与 runenote-<版本>.exe 均在此目录下 bin/ 子目录。

.PARAMETER IconSrc
    快捷方式图标文件（建议 .ico），缺省为仓库根 assets/icon.ico。

.EXAMPLE
    .\scripts\install\windows.ps1
    # 干跑：打印将在桌面/开始菜单生成什么，不写入任何文件

.EXAMPLE
    .\scripts\install\windows.ps1 -Apply -Autostart
    # 写入 VBS 启动器、快捷方式（目标 wscript.exe //B），并注册登录时启动任务

.OUTPUTS
    退出码：0 完成；1 参数/环境错误。

#>
[CmdletBinding()]
param(
    [switch]$Apply,
    [switch]$DryRun,
    [switch]$Autostart,
    [string]$AppDir = '',
    [string]$IconSrc = ''
)

$ErrorActionPreference = 'Stop'

$EXIT_OK = 0
$EXIT_ERR = 1

$TASK_NAME = 'RuneNoteAutostart'
$LINK_NAME = 'RuneNote.lnk'
$LAUNCHER_VBS_NAME = 'runenote-launcher.vbs'
$LAUNCHER_CMD_NAME = 'runenote-launcher.cmd'   # 仅保留兼容，不再作为 main 入口
$SHORTCUT_DESC = 'RuneNote — local-first Markdown notes'

# ---------- 互斥参数 ----------
if ($Apply -and $DryRun) {
    Write-Error '-Apply 与 -DryRun 不可同时传入。'
    exit $EXIT_ERR
}

# 缺省即干跑
$doApply = [bool]$Apply

if ($doApply) {
    $MODE = '[apply]'
} else {
    $MODE = '[dry-run]'
}

function Say($msg) {
    Write-Output ("$MODE $msg")
}

# ---------- 路径 ----------
if ($PSScriptRoot) {
    $ROOT = (Get-Item (Join-Path $PSScriptRoot '..\..')).FullName
} else {
    $ROOT = (Get-Location).Path   # 交互式粘贴运行时的退化兜底
}
if (-not [string]::IsNullOrEmpty($AppDir)) {
    $APP_DIR = $AppDir
} else {
    $APP_DIR = "$env:APPDATA\RuneNote"
}
$BIN_DIR = Join-Path $APP_DIR 'bin'
$CURRENT_PTR = Join-Path $BIN_DIR 'current'

if (-not [string]::IsNullOrEmpty($IconSrc)) {
    $ICON_SRC = $IconSrc
} else {
    $ICON_SRC = Join-Path $ROOT 'assets/icon.ico'
}

$DESKTOP_DIR = "$env:USERPROFILE\Desktop"
$START_MENU_DIR = Join-Path "$env:APPDATA\Microsoft\Windows\Start Menu\Programs" 'RuneNote'

$APP_LINK_DESKTOP = Join-Path $DESKTOP_DIR $LINK_NAME
$APP_LINK_START = Join-Path $START_MENU_DIR $LINK_NAME
$LAUNCHER_VBS = Join-Path $BIN_DIR $LAUNCHER_VBS_NAME
$LAUNCHER_CMD = Join-Path $BIN_DIR $LAUNCHER_CMD_NAME   # 仅兼容，不写入主入口逻辑
$ICON_DEST = Join-Path $APP_DIR 'icon.ico'

if (-not [string]::IsNullOrEmpty($env:WINDIR)) {
    $WSCRIPT = Join-Path $env:WINDIR 'System32\wscript.exe'
} else {
    $WSCRIPT = 'wscript.exe'
}

# wscript.exe //B "<vbs>" —— 用于快捷方式目标参数与计划任务 /tr
$VBS_RUN_ARG = '//B "' + $LAUNCHER_VBS + '"'

# ---------- 解析 bin\current 指针（与 src/update.rs 约定一致：文件里是版本号）----------
$VERSION = ''
$BINARY = ''
if (Test-Path $CURRENT_PTR -PathType Leaf) {
    $VERSION = (Get-Content $CURRENT_PTR).Trim()
    $BINARY = Join-Path $BIN_DIR ("runenote-$VERSION.exe")
} else {
    $VERSION = '(未知)'
}

# ---------- 预检 ----------
if ([string]::IsNullOrEmpty($VERSION) -or $VERSION -eq '(未知)') {
    Write-Output "$MODE 错误：找不到当前版本指针 $CURRENT_PTR"
    Write-Output "$MODE 请先把 release 二进制放到 $BIN_DIR\runenote-<版本>.exe，并将版本号写入 $CURRENT_PTR"
    Write-Output "$MODE （或让 autoupdate 的「重启更新」写入 bin/current，见 README §8）"
    exit $EXIT_ERR
}

if (-not (Test-Path $BINARY -PathType Leaf)) {
    Say "注意：目标二进制不可见：$BINARY（快捷方式/任务仍可生成，启动时会报错）"
}

$HAVE_ICON = [bool](Test-Path $ICON_SRC -PathType Leaf)

# ---------- 干跑：只打印计划 ----------
if (-not $doApply) {
    Say "Windows 安装器（dry-run，不写入任何文件）"
    Say "app_dir   = $APP_DIR"
    Say "bin\\current = $VERSION"
    Say "binary    = $BINARY"
    Say "1) VBS 启动器（主入口，无控制台） = $LAUNCHER_VBS （读 bin\\current，wscript 启动当前版本）"
    Say "   cmd 启动器（仅兼容，非主入口） = $LAUNCHER_CMD"
    Say "2) 快捷方式   = $APP_LINK_DESKTOP （目标 $WSCRIPT，参数 $VBS_RUN_ARG，图标 $ICON_DEST）"
    Say "3) 快捷方式   = $APP_LINK_START   同上"
    if ($HAVE_ICON) { Say "   图标可用：$ICON_SRC -> $ICON_DEST" } else { Say "   图标缺失：$ICON_SRC（快捷方式图标回退到 $BINARY/系统默认）" }
    if ($Autostart) {
        $tr = "`"$WSCRIPT`" $VBS_RUN_ARG"
        Say "4) 自启任务   = schtasks /create /tn `"$TASK_NAME`" /tr $tr /sc onlogon /rl LIMITED /f"
    } else {
        Say "4) 自启：未传 -Autostart，不注册计划任务"
    }
    Say "干跑结束，未写入任何文件。如需写入，再运行：$PSCommandPath -Apply [-Autostart]"
    exit $EXIT_OK
}

# ---------- apply：真正写入 ----------
Say "开始写入 Windows 快捷入口（apply）"

# 1) VBS 启动器（主入口：无控制台，读 bin\current，样式 1 启动当前版本，转发参数）
$launcherVbs = @'
' RuneNote VBS 启动器 — 由 wscript.exe //B 调用，不显示控制台窗口
' 生成自 scripts/install/windows.ps1；升级时由安装脚本覆盖。
Option Explicit

Dim fso, shell, binDir, currentPtr, version, target, argStr, i
Set fso = CreateObject("Scripting.FileSystemObject")
Set shell = CreateObject("WScript.Shell")

binDir = fso.GetParentFolderName(WScript.ScriptFullName)
currentPtr = fso.BuildPath(binDir, "current")

version = ""
If fso.FileExists(currentPtr) Then
    version = Trim(fso.OpenTextFile(currentPtr, 1).ReadAll)
End If

If version = "" Then
    WScript.Echo "RuneNote: bin\current 未指定可用版本"
    WScript.Quit 1
End If

target = fso.BuildPath(binDir, "runenote-" & version & ".exe")

If Not fso.FileExists(target) Then
    WScript.Echo "RuneNote: 二进制不存在：" & target
    WScript.Quit 1
End If

argStr = ""
For i = 0 To WScript.Arguments.Count - 1
    argStr = argStr & " " & """" & WScript.Arguments(i) & """"
Next

shell.Run """" & target & """" & argStr, 1, False
'@
[IO.File]::WriteAllText($LAUNCHER_VBS, $launcherVbs, [System.Text.Encoding]::Unicode)
Say "写入 $LAUNCHER_VBS（VBS 主入口，由 wscript.exe //B 调用，无控制台）"

# 1b) cmd 启动器（仅保留兼容，不再作为 main 入口；由旧引用直接调用时使用）
$launcherCmd = @"
@echo off
rem RuneNote launcher — 启动 bin\current 所指的当前版本二进制。
rem 生成自 scripts/install/windows.ps1；仅保留兼容，main 入口为 runenote-launcher.vbs。
setlocal EnableExtensions

if not defined RUNENOTE_BIN_DIR set "RUNENOTE_BIN_DIR=$BIN_DIR"

set "CURRENT_VERSION="
set "TARGET="

if exist "%RUNENOTE_BIN_DIR%\current" (
    for /f "delims=" %%v in ('type "%RUNENOTE_BIN_DIR%\current"') do set "CURRENT_VERSION=%%v"
)

if defined CURRENT_VERSION set "TARGET=%RUNENOTE_BIN_DIR%\runenote-%CURRENT_VERSION%.exe"

if not defined TARGET (
    echo RuneNote: bin\current 未指定可用版本 >&2
    exit /b 1
)

if not exist "%TARGET%" (
    echo RuneNote: 二进制不存在：%TARGET% >&2
    exit /b 1
)

"%TARGET%" %*
"@
[IO.File]::WriteAllText($LAUNCHER_CMD, $launcherCmd, [System.Text.Encoding]::UTF8)
Say "写入 $LAUNCHER_CMD（仅兼容，非主入口）"

# 2) 快捷方式（目标改为 wscript.exe，参数 //B "<vbs>"; 仅在写入时触 COM）
if ($HAVE_ICON) {
    New-Item -ItemType Directory -Path $APP_DIR -Force | Out-Null
    Copy-Item -LiteralPath $ICON_SRC -Destination $ICON_DEST -Force
    Say "拷贝图标 $ICON_SRC -> $ICON_DEST"
}
$shell = New-Object -ComObject WScript.Shell

foreach ($linkPath in @($APP_LINK_DESKTOP, $APP_LINK_START)) {
    $dir = Split-Path -Parent $linkPath
    if (-not (Test-Path $dir -PathType Container)) {
        New-Item -ItemType Directory -Path $dir -Force | Out-Null
    }
    $shortcut = $shell.CreateShortcut($linkPath)
    $shortcut.TargetPath = $WSCRIPT
    $shortcut.Arguments = $VBS_RUN_ARG
    $shortcut.WorkingDirectory = $BIN_DIR
    $shortcut.Description = $SHORTCUT_DESC
    if ($HAVE_ICON) {
        $shortcut.IconLocation = "$ICON_DEST,0"
    } else {
        $shortcut.IconLocation = "$BINARY,0"
    }
    $shortcut.Save()
    Say "写入快捷方式 $linkPath （目标 $WSCRIPT，参数 $VBS_RUN_ARG）"
}

# 3) 自启：AtLogOn 计划任务（/tr 改为 wscript.exe //B "<vbs>"，仅注册自己的任务名）
if ($Autostart) {
    $tr = "`"$WSCRIPT`" $VBS_RUN_ARG"
    & schtasks.exe /create /tn $TASK_NAME /tr $tr /sc onlogon /rl LIMITED /f | Out-Null
    Say "已注册计划任务 $TASK_NAME：schtasks /create /tn `"$TASK_NAME`" /tr $tr /sc onlogon /rl LIMITED /f"
    Say "提示：任务在用户登录的交互会话中启动 VBS 启动器（wscript.exe //B），无控制台窗口，进而启动当前版本二进制"
}

Say "apply 完成。"
Say "卸载/回滚：删除 $APP_LINK_DESKTOP、$APP_LINK_START、$LAUNCHER_VBS、$LAUNCHER_CMD；自启移除：schtasks /delete /tn `"$TASK_NAME`" /f"
exit $EXIT_OK
