#Requires -Version 5.1
<#
.SYNOPSIS
    RuneNote Windows 安装器 / 自启模板（scripts/install/windows.ps1）。

.DESCRIPTION
    从 %APPDATA%\RuneNote\bin\current 所指的版本生成 RuneNote.lnk 与启动器
    cmd 到桌面和开始菜单；可选 -Autostart 注册“登录时运行（AtLogOn）”的
    计划任务（只注册自己的任务名，不碰 OpenSSH）。

    默认 -DryRun：只打印将做的动作，不写任何文件；传入 -Apply 才真正写入。
    不杀进程、不改 OpenSSH、不写凭据/token。脚本为 UTF-8（可退化为 ASCII 只读）。

.PARAMETER Apply
    真正写入文件/计划任务；缺省时仅打印干跑计划。

.PARAMETER DryRun
    显式干跑（即缺省行为），与 -Apply 互斥。

.PARAMETER Autostart
    注册计划任务 RuneNoteAutostart（/sc onlogon /rl LIMITED），启动启动器 cmd，
    从而始终跟随 bin\current 的当前版本。

.PARAMETER AppDir
    RuneNote 应用数据目录，缺省 %APPDATA%\RuneNote（可用环境变量覆盖）。
    bin\current 与 runenote-<版本>.exe 均在此目录下 bin/ 子目录。

.PARAMETER IconSrc
    图标文件（快捷方式图标回退），缺省为仓库根 assets/icon.png。

.EXAMPLE
    .\scripts\install\windows.ps1
    # 干跑：打印将在桌面/开始菜单生成什么，不写入任何文件

.EXAMPLE
    .\scripts\install\windows.ps1 -Apply -Autostart
    # 写入快捷方式、启动器 cmd，并注册登录时启动的计划任务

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
$LAUNCHER_NAME = 'runenote-launcher.cmd'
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
    $ICON_SRC = Join-Path $ROOT 'assets/icon.png'
}

$DESKTOP_DIR = "$env:USERPROFILE\Desktop"
$START_MENU_DIR = Join-Path "$env:APPDATA\Microsoft\Windows\Start Menu\Programs" 'RuneNote'

$APP_LINK_DESKTOP = Join-Path $DESKTOP_DIR $LINK_NAME
$APP_LINK_START = Join-Path $START_MENU_DIR $LINK_NAME
$LAUNCHER_CMD = Join-Path $BIN_DIR $LAUNCHER_NAME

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
    Say "注意：目标二进制不可见：$BINARY（快捷方式仍可生成，启动时会报错）"
}

$HAVE_ICON = [bool](Test-Path $ICON_SRC -PathType Leaf)

# ---------- 干跑：只打印计划 ----------
if (-not $doApply) {
    Say "Windows 安装器（dry-run，不写入任何文件）"
    Say "app_dir   = $APP_DIR"
    Say "bin\\current = $VERSION"
    Say "binary    = $BINARY"
    Say "1) 启动器 cmd = $LAUNCHER_CMD （读 bin\\current，启动 $BINARY）"
    Say "2) 快捷方式   = $APP_LINK_DESKTOP （目标 $BINARY，图标 $ICON_SRC）"
    Say "3) 快捷方式   = $APP_LINK_START   （同上）"
    if ($HAVE_ICON) { Say "   图标可用：$ICON_SRC" } else { Say "   图标缺失：$ICON_SRC（快捷方式图标回退到系统默认）" }
    if ($Autostart) {
        $tr = "`"$LAUNCHER_CMD`""
        Say "4) 自启任务   = schtasks /create /tn `"$TASK_NAME`" /tr $tr /sc onlogon /rl LIMITED /f"
    } else {
        Say "4) 自启：未传 -Autostart，不注册计划任务"
    }
    Say "干跑结束，未写入任何文件。如需写入，再运行：$PSCommandPath -Apply [-Autostart]"
    exit $EXIT_OK
}

# ---------- apply：真正写入 ----------
Say "开始写入 Windows 快捷入口（apply）"

# 1) 启动器 cmd（参数化 bin 目录，兼容 --AppDir 覆盖）
$launcherCmd = @"
@echo off
rem RuneNote launcher — 启动 bin\current 所指的当前版本二进制。
rem 生成自 scripts/install/windows.ps1；升级时由安装脚本覆盖。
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
Say "写入 $LAUNCHER_CMD"

# 2) 快捷方式（仅在写入时触 COM，干跑不触碰任何系统组件）
$shell = New-Object -ComObject WScript.Shell

foreach ($linkPath in @($APP_LINK_DESKTOP, $APP_LINK_START)) {
    $dir = Split-Path -Parent $linkPath
    if (-not (Test-Path $dir -PathType Container)) {
        New-Item -ItemType Directory -Path $dir -Force | Out-Null
    }
    $shortcut = $shell.CreateShortcut($linkPath)
    $shortcut.TargetPath = $BINARY
    $shortcut.WorkingDirectory = $BIN_DIR
    $shortcut.Arguments = ''
    $shortcut.Description = $SHORTCUT_DESC
    if ($HAVE_ICON) {
        $shortcut.IconLocation = $ICON_SRC
    } else {
        $shortcut.IconLocation = $BINARY
    }
    $shortcut.Save()
    Say "写入快捷方式 $linkPath （目标 $BINARY）"
}

# 3) 自启：AtLogOn 计划任务（仅注册自己的任务名）
if ($Autostart) {
    $tr = "`"$LAUNCHER_CMD`""
    $cmd = "schtasks.exe /create /tn `"$TASK_NAME`" /tr $tr /sc onlogon /rl LIMITED /f"
    # /f：幂等覆盖同名任务；任务以当前登录用户身份在交互会话里运行
    & schtasks.exe /create /tn $TASK_NAME /tr $tr /sc onlogon /rl LIMITED /f | Out-Null
    Say "已注册计划任务 $TASK_NAME：$cmd"
    Say "提示：任务在用户登录的交互会话中启动启动器 cmd，进而启动当前版本二进制"
}

Say "apply 完成。"
Say "卸载/回滚：删除 $APP_LINK_DESKTOP、$APP_LINK_START、$LAUNCHER_CMD；自启移除：schtasks /delete /tn `"$TASK_NAME`" /f"
exit $EXIT_OK
