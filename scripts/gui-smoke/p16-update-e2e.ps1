#Requires -Version 5.1
<#
.SYNOPSIS
    RuneNote self-update E2E on the Windows P16 box:
    old binary -> background download -> "重启更新" click -> new binary runs.

.DESCRIPTION
    Runs a REAL update against an ISOLATED app dir (never the user's %APPDATA%\RuneNote):

      1. copy the old exe to <app>\bin\runenote-<old>.exe and write the
         current/previous pointer files;
      2. copy the real config.json into the isolated app dir and change ONLY
         vault_path (the file is never printed - it may contain API keys);
      3. register a short-lived *interactive* scheduled task (SSH is session 0 and
         cannot show a GUI) that starts the old binary;
      4. wait until runenote-<new>.exe exists, is > MinDownloadMB and its size is
         unchanged across two 2 s samples, then wait PostDownloadWaitSec (8-12 s);
      5. bring the window to the foreground (ShowWindow + SetForegroundWindow),
         send Ctrl+, then Escape (a modal Settings page makes the status bar
         unclickable), screenshot, and click the status-bar update chip at
         (ChipRelX * width, ChipRelY * height) from the window's top-left;
      6. wait up to RestartWaitSec for the new process and bin\current == new;
      7. screenshot, close the new process normally, and write result.json.

    Measured 0.3.0 -> 0.3.1 on a 1618x1047 window: the "重启更新 0.3.1" text was
    around x=839..925, y=1017..1028, i.e. ~(0.545w, 0.976h). 0.984h was too low.

    This script NEVER kills an unrelated RuneNote: cleanup is limited to the pids
    it started and to processes whose image lives under <AppDir>\bin.

.PARAMETER OldExe
    The old RuneNote exe to copy into the isolated app dir.

.PARAMETER OldVersion
    Version of OldExe (file name runenote-<OldVersion>.exe), default 0.3.0.

.PARAMETER NewVersion
    Version expected to be published, default 0.3.1.

.PARAMETER AppDir
    Isolated app dir. Default <OutDir>\app. Must not be %APPDATA%\RuneNote.

.PARAMETER VaultPath
    Vault written to the isolated config.json. Default <OutDir>\vault.

.PARAMETER OutDir
    Evidence dir. Default %USERPROFILE%\Downloads\rn-upd-e2e-<timestamp>.

.PARAMETER TaskName
    Scheduled task name. Default RuneNoteUpdateE2E-<timestamp>.

.PARAMETER ChipRelX / ChipRelY
    Update chip position as a fraction of the window width/height (top-left
    origin). Defaults 0.545 / 0.976.

.PARAMETER ConfigSource
    Real config.json to copy. Default %APPDATA%\RuneNote\config.json.

.PARAMETER KeepRunning
    Leave the old/new processes running instead of closing them at the end.

.OUTPUTS
    Exit codes: 0 PASS, 1 FAIL, 2 BLOCKED, 3 SKIPPED.
#>
[CmdletBinding()]
param(
    [string]$OldExe = '',
    [string]$OldVersion = '0.3.0',
    [string]$NewVersion = '0.3.1',
    [string]$AppDir = '',
    [string]$VaultPath = '',
    [string]$OutDir = '',
    [string]$TaskName = '',
    [double]$ChipRelX = 0.545,
    [double]$ChipRelY = 0.976,
    [string]$ConfigSource = '',
    [int]$MinDownloadMB = 50,
    [int]$DownloadWaitSec = 300,
    [int]$PostDownloadWaitSec = 10,
    [int]$RestartWaitSec = 20,
    [switch]$KeepRunning
)

$ErrorActionPreference = 'Stop'

# Binary/pointer names are normalized (update.rs strips a leading "v").
$OldVersion = $OldVersion.Trim().TrimStart([char]'v')
$NewVersion = $NewVersion.Trim().TrimStart([char]'v')

$EXIT_PASS = 0
$EXIT_FAIL = 1
$EXIT_BLOCKED = 2
$EXIT_SKIPPED = 3

function Write-Step {
    param([string]$Status, [string]$Message)
    Write-Host ("[{0}] {1}" -f $Status, $Message)
}

function Get-ExitCode {
    param([string]$Status)
    if ($Status -eq 'PASS') { return $EXIT_PASS }
    if ($Status -eq 'FAIL') { return $EXIT_FAIL }
    if ($Status -eq 'BLOCKED') { return $EXIT_BLOCKED }
    return $EXIT_SKIPPED
}

if ($env:OS -ne 'Windows_NT') {
    Write-Step 'SKIPPED' "not Windows (OS=$env:OS); the P16 update E2E runs on the Windows desktop"
    exit $EXIT_SKIPPED
}

# ---------------------------------------------------------------------------
# Evidence dir first, so every later failure can still write result.json.
# ---------------------------------------------------------------------------
$stamp = Get-Date -Format 'yyyyMMdd-HHmmss'
if ([string]::IsNullOrWhiteSpace($OutDir)) {
    $OutDir = Join-Path $env:USERPROFILE "Downloads\rn-upd-e2e-$stamp"
}
if (-not (Test-Path -LiteralPath $OutDir)) {
    New-Item -ItemType Directory -Path $OutDir -Force | Out-Null
}
$OutDir = (Resolve-Path -LiteralPath $OutDir).Path
$resultPath = Join-Path $OutDir 'result.json'
$helperResultPath = Join-Path $OutDir 'helper-result.json'
Remove-Item -LiteralPath $resultPath -ErrorAction SilentlyContinue
Remove-Item -LiteralPath $helperResultPath -ErrorAction SilentlyContinue

function Save-Result {
    param($Data)
    $enc = [System.Text.UTF8Encoding]::new($false)
    [System.IO.File]::WriteAllText($resultPath, ($Data | ConvertTo-Json -Depth 8), $enc)
}

# RuneNote's Rust side parses config.json with serde_json: a UTF-8 BOM breaks it.
# Windows PowerShell 5.1's -Encoding UTF8 always writes a BOM, so use .NET.
function Write-Utf8NoBom {
    param([string]$Path, [string]$Text)
    $enc = [System.Text.UTF8Encoding]::new($false)
    [System.IO.File]::WriteAllText($Path, $Text, $enc)
}

function Stop-Setup {
    param([string]$Status, [string]$Message)
    Write-Step $Status $Message
    Save-Result ([ordered]@{
            status      = $Status
            old_version = $OldVersion
            new_version = $NewVersion
            error       = $Message
            app_dir     = $AppDir
            out_dir     = $OutDir
            timestamp   = (Get-Date).ToUniversalTime().ToString('yyyy-MM-ddTHH:mm:ssZ')
        })
    exit (Get-ExitCode $Status)
}

if ([string]::IsNullOrWhiteSpace($OldExe) -or -not (Test-Path -LiteralPath $OldExe -PathType Leaf)) {
    Stop-Setup 'BLOCKED' "old exe not found: $OldExe (pass -OldExe PATH)"
}
$OldExe = (Resolve-Path -LiteralPath $OldExe).Path

if ([string]::IsNullOrWhiteSpace($AppDir)) { $AppDir = Join-Path $OutDir 'app' }
if (-not (Test-Path -LiteralPath $AppDir)) {
    New-Item -ItemType Directory -Path $AppDir -Force | Out-Null
}
$AppDir = (Resolve-Path -LiteralPath $AppDir).Path

# Safety: never run the update E2E against the real app dir.
$realAppDir = Join-Path $env:APPDATA 'RuneNote'
if ([System.IO.Path]::GetFullPath($AppDir).TrimEnd([char]'\') -ieq `
        [System.IO.Path]::GetFullPath($realAppDir).TrimEnd([char]'\')) {
    Stop-Setup 'BLOCKED' "AppDir must be isolated; refusing to use the real app dir $realAppDir"
}

if ([string]::IsNullOrWhiteSpace($VaultPath)) { $VaultPath = Join-Path $OutDir 'vault' }
if (-not (Test-Path -LiteralPath $VaultPath)) {
    New-Item -ItemType Directory -Path $VaultPath -Force | Out-Null
}
$VaultPath = (Resolve-Path -LiteralPath $VaultPath).Path

if ([string]::IsNullOrWhiteSpace($TaskName)) { $TaskName = "RuneNoteUpdateE2E-$stamp" }
if ([string]::IsNullOrWhiteSpace($ConfigSource)) {
    $ConfigSource = Join-Path $env:APPDATA 'RuneNote\config.json'
}

$binDir = Join-Path $AppDir 'bin'
New-Item -ItemType Directory -Path $binDir -Force | Out-Null
$oldBin = Join-Path $binDir ("runenote-{0}.exe" -f $OldVersion)
$newBin = Join-Path $binDir ("runenote-{0}.exe" -f $NewVersion)
if ($OldVersion -eq $NewVersion) {
    Stop-Setup 'BLOCKED' "OldVersion and NewVersion must differ (both are $OldVersion)"
}
# A stale download from an earlier run would satisfy the size check instantly.
Remove-Item -LiteralPath $newBin -ErrorAction SilentlyContinue

# ---------------------------------------------------------------------------
# Isolated app dir: old binary + pointers + a config that differs only in vault_path.
# ---------------------------------------------------------------------------
try {
    Copy-Item -LiteralPath $OldExe -Destination $oldBin -Force
    Set-Content -LiteralPath (Join-Path $binDir 'current') -Value $OldVersion -NoNewline -Encoding ASCII
    Set-Content -LiteralPath (Join-Path $binDir 'previous') -Value $OldVersion -NoNewline -Encoding ASCII
    Remove-Item -LiteralPath (Join-Path $binDir 'ignored') -ErrorAction SilentlyContinue

    $configDest = Join-Path $AppDir 'config.json'
    if (Test-Path -LiteralPath $ConfigSource -PathType Leaf) {
        # Read -> change vault_path -> write. The content is never logged:
        # config.json can hold AI API keys and other credentials.
        try {
            $cfg = Get-Content -LiteralPath $ConfigSource -Raw -Encoding UTF8 | ConvertFrom-Json
        }
        catch {
            # Do not surface the parser message: it may quote config content.
            Stop-Setup 'FAIL' "could not parse $ConfigSource as JSON (content not shown; it may contain secrets)"
        }
        if ($cfg.PSObject.Properties.Name -contains 'vault_path') {
            $cfg.vault_path = $VaultPath
        }
        else {
            $cfg | Add-Member -NotePropertyName vault_path -NotePropertyValue $VaultPath
        }
        $updateEnabled = $false
        $updateUrl = ''
        if ($cfg.PSObject.Properties.Name -contains 'update' -and $cfg.update) {
            if ($cfg.update.PSObject.Properties.Name -contains 'enabled') { $updateEnabled = [bool]$cfg.update.enabled }
            if ($cfg.update.PSObject.Properties.Name -contains 'url') { $updateUrl = [string]$cfg.update.url }
        }
        Write-Utf8NoBom -Path $configDest -Text ($cfg | ConvertTo-Json -Depth 20)
        if (-not $updateEnabled -or [string]::IsNullOrWhiteSpace($updateUrl)) {
            Stop-Setup 'BLOCKED' "config has update.enabled=false or an empty update.url; enable it in the real RuneNote settings first"
        }
        Write-Step 'INFO' "isolated config prepared (real config copied, only vault_path changed; update source configured)"
    }
    else {
        $cfg = [ordered]@{
            vault_path = $VaultPath
            update     = [ordered]@{
                enabled = $true
                url     = 'https://github.com/solider245/runenote/releases/latest/download/latest.json'
            }
        }
        Write-Utf8NoBom -Path $configDest -Text ($cfg | ConvertTo-Json -Depth 5)
        Write-Step 'INFO' "no real config at $ConfigSource; wrote a minimal isolated config (default update source)"
    }
}
catch {
    Stop-Setup 'FAIL' ("preparing the isolated app dir failed: {0}" -f $_.Exception.Message)
}

Write-Step 'INFO' "old=$OldVersion new=$NewVersion app=$AppDir out=$OutDir"
Write-Step 'INFO' ("chip=(rel {0}, {1}) min-download={2}MB post-download={3}s" -f `
        $ChipRelX, $ChipRelY, $MinDownloadMB, $PostDownloadWaitSec)

# ---------------------------------------------------------------------------
# Helper that runs inside the interactive desktop session.
# ---------------------------------------------------------------------------
$helperPath = Join-Path $OutDir 'p16-update-helper.ps1'
$helper = @'
param(
    [Parameter(Mandatory = $true)][string]$OldExe,
    [string]$AppDir = '',
    [string]$OldVersion = '',
    [string]$NewVersion = '',
    [string]$OutDir = '',
    [double]$ChipRelX = 0.545,
    [double]$ChipRelY = 0.976,
    [int]$MinDownloadMB = 50,
    [int]$DownloadWaitSec = 300,
    [int]$PostDownloadWaitSec = 10,
    [int]$RestartWaitSec = 20,
    [switch]$KeepRunning
)
$ErrorActionPreference = 'Stop'
$helperResult = Join-Path $OutDir 'helper-result.json'
$binDir = Join-Path $AppDir 'bin'
$newBin = Join-Path $binDir ("runenote-{0}.exe" -f $NewVersion)
$oldBin = Join-Path $binDir ("runenote-{0}.exe" -f $OldVersion)
$script:oldPid = 0
$script:newPid = 0
$script:click = @{}
$script:screenshots = @()
$script:helperError = ''

function Read-Pointer {
    param([string]$Name)
    $p = Join-Path $binDir $Name
    if (Test-Path -LiteralPath $p) { return (Get-Content -LiteralPath $p -Raw).Trim() }
    return ''
}

function Normalize-Version {
    param([string]$Version)
    if ($null -eq $Version) { return '' }
    return $Version.Trim().TrimStart('v')
}

function Save-HelperResult {
    param([string]$Status)
    $data = [ordered]@{
        status      = $Status
        old_version = $OldVersion
        new_version = $NewVersion
        old_pid     = $script:oldPid
        new_pid     = $script:newPid
        click       = $script:click
        current     = (Read-Pointer 'current')
        previous    = (Read-Pointer 'previous')
        screenshots = @($script:screenshots)
        error       = $script:helperError
        timestamp   = (Get-Date).ToUniversalTime().ToString('yyyy-MM-ddTHH:mm:ssZ')
    }
    $enc = [System.Text.UTF8Encoding]::new($false)
    [System.IO.File]::WriteAllText($helperResult, ($data | ConvertTo-Json -Depth 8), $enc)
}

function Get-ProcessByExePath {
    param([string]$Path)
    $full = [System.IO.Path]::GetFullPath($Path)
    @(Get-Process -ErrorAction SilentlyContinue | Where-Object {
            try {
                $p = $_.Path
                if ([string]::IsNullOrWhiteSpace($p)) { $false }
                else { [System.IO.Path]::GetFullPath($p) -ieq $full }
            }
            catch { $false }
        })
}

function Stop-IsolatedProcess {
    param([int]$ProcId, [string[]]$AllowedPaths)
    if ($ProcId -le 0) { return }
    $p = Get-Process -Id $ProcId -ErrorAction SilentlyContinue
    if (-not $p) { return }
    $path = $null
    try { $path = $p.Path } catch { }
    # Cannot prove the image path -> do NOT kill it.
    if ([string]::IsNullOrWhiteSpace($path)) { return }
    $full = [System.IO.Path]::GetFullPath($path)
    $ok = $false
    foreach ($a in $AllowedPaths) {
        if ([string]::IsNullOrWhiteSpace($a)) { continue }
        if ($full -ieq [System.IO.Path]::GetFullPath($a)) { $ok = $true; break }
    }
    if (-not $ok) { return }
    try {
        if (-not $p.HasExited) {
            [void]$p.CloseMainWindow()
            if (-not $p.WaitForExit(5000)) {
                Stop-Process -Id $ProcId -Force -ErrorAction SilentlyContinue
            }
        }
    }
    catch { }
}

try {
    Add-Type -AssemblyName System.Drawing
    Add-Type -AssemblyName System.Windows.Forms

    $signature = @"
using System;
using System.Runtime.InteropServices;
public static class RnUpdNative {
    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left; public int Top; public int Right; public int Bottom; }
    [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
    [DllImport("user32.dll")] public static extern bool SetProcessDpiAwarenessContext(IntPtr value);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hWnd, out RECT rect);
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr hWnd, int nCmdShow);
    [DllImport("user32.dll")] public static extern bool BringWindowToTop(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern IntPtr SetFocus(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
    [DllImport("user32.dll")] public static extern void mouse_event(uint flags, uint dx, uint dy, uint data, UIntPtr extra);
    [DllImport("user32.dll")] public static extern void keybd_event(byte vk, byte scan, uint flags, UIntPtr extra);
}
"@
    Add-Type -TypeDefinition $signature

    # DPI awareness: PER_MONITOR_AWARE_V2 (-4), fall back to system-aware.
    $dpiOk = $false
    try { $dpiOk = [RnUpdNative]::SetProcessDpiAwarenessContext([IntPtr]::new(-4)) }
    catch { $dpiOk = $false }
    if (-not $dpiOk) {
        try { [void][RnUpdNative]::SetProcessDPIAware() } catch { }
    }

    function Save-WindowShot {
        param([IntPtr]$Hwnd, [string]$Path)
        if ($Hwnd -eq [IntPtr]::Zero) { return $false }
        $rect = New-Object -TypeName 'RnUpdNative+RECT'
        if (-not [RnUpdNative]::GetWindowRect($Hwnd, [ref]$rect)) { return $false }
        $vs = [System.Windows.Forms.SystemInformation]::VirtualScreen
        $left = [Math]::Max($rect.Left, $vs.Left)
        $top = [Math]::Max($rect.Top, $vs.Top)
        $right = [Math]::Min($rect.Right, $vs.Right)
        $bottom = [Math]::Min($rect.Bottom, $vs.Bottom)
        $w = $right - $left
        $h = $bottom - $top
        if ($w -le 0 -or $h -le 0) { return $false }
        $bmp = New-Object System.Drawing.Bitmap $w, $h
        $gfx = [System.Drawing.Graphics]::FromImage($bmp)
        try {
            $gfx.CopyFromScreen($left, $top, 0, 0, $bmp.Size)
            $bmp.Save($Path, [System.Drawing.Imaging.ImageFormat]::Png)
        }
        finally {
            $gfx.Dispose()
            $bmp.Dispose()
        }
        return $true
    }

    function Set-Foreground {
        param([IntPtr]$Hwnd)
        if ($Hwnd -eq [IntPtr]::Zero) { return }
        [void][RnUpdNative]::ShowWindow($Hwnd, 9)   # SW_RESTORE
        [void][RnUpdNative]::BringWindowToTop($Hwnd)
        [void][RnUpdNative]::SetForegroundWindow($Hwnd)
        Start-Sleep -Milliseconds 400
        [void][RnUpdNative]::SetForegroundWindow($Hwnd)
        [void][RnUpdNative]::SetFocus($Hwnd)
    }

    function Send-Key {
        param([byte]$Vk)
        [RnUpdNative]::keybd_event($Vk, 0, 0, [UIntPtr]::Zero)
        Start-Sleep -Milliseconds 60
        [RnUpdNative]::keybd_event($Vk, 0, 2, [UIntPtr]::Zero)
    }

    function Send-CtrlComma {
        [RnUpdNative]::keybd_event(0x11, 0, 0, [UIntPtr]::Zero)   # Ctrl down
        Start-Sleep -Milliseconds 40
        [RnUpdNative]::keybd_event(0xBC, 0, 0, [UIntPtr]::Zero)   # comma down
        [RnUpdNative]::keybd_event(0xBC, 0, 2, [UIntPtr]::Zero)   # comma up
        Start-Sleep -Milliseconds 40
        [RnUpdNative]::keybd_event(0x11, 0, 2, [UIntPtr]::Zero)   # Ctrl up
    }

    $env:RUNENOTE_APP_DIR = $AppDir
    $oldProc = Start-Process -FilePath $OldExe -PassThru
    $script:oldPid = $oldProc.Id

    $deadline = (Get-Date).AddSeconds(60)
    $hwnd = [IntPtr]::Zero
    while ((Get-Date) -lt $deadline) {
        Start-Sleep -Milliseconds 500
        try { $oldProc.Refresh() } catch { }
        if ($oldProc.HasExited) { throw "old RuneNote exited early (code $($oldProc.ExitCode))" }
        if ($oldProc.MainWindowHandle -ne [IntPtr]::Zero) { $hwnd = $oldProc.MainWindowHandle; break }
    }
    if ($hwnd -eq [IntPtr]::Zero) { throw 'old RuneNote showed no main window within 60 s' }

    # ---- wait for the new binary to be downloaded and stable -----------------
    $minBytes = [int64]$MinDownloadMB * 1MB
    $deadline = (Get-Date).AddSeconds($DownloadWaitSec)
    $lastSize = [int64]-1
    $stable = $false
    while ((Get-Date) -lt $deadline) {
        if (Test-Path -LiteralPath $newBin -PathType Leaf) {
            $size = (Get-Item -LiteralPath $newBin).Length
            if ($size -gt $minBytes) {
                if ($lastSize -ge 0 -and $size -eq $lastSize) { $stable = $true; break }
                $lastSize = $size
            }
        }
        Start-Sleep -Seconds 2
    }
    if (-not $stable) {
        throw "runenote-$NewVersion.exe was not downloaded and stable (> $MinDownloadMB MB, two equal 2 s samples) within $DownloadWaitSec s"
    }
    Start-Sleep -Seconds $PostDownloadWaitSec

    # ---- foreground, close any modal settings, screenshot -------------------
    try { $oldProc.Refresh() } catch { }
    if ($oldProc.MainWindowHandle -ne [IntPtr]::Zero) { $hwnd = $oldProc.MainWindowHandle }
    Set-Foreground $hwnd
    Send-CtrlComma
    Start-Sleep -Seconds 1
    Send-Key 0x1B          # Escape: closes the Settings modal so the chip is clickable
    Start-Sleep -Seconds 2

    $shot1 = Join-Path $OutDir '01-before-click.png'
    if (-not (Save-WindowShot $hwnd $shot1)) { throw 'could not capture the window before the click' }
    $script:screenshots += $shot1

    # ---- click the status-bar update chip -----------------------------------
    $rect = New-Object -TypeName 'RnUpdNative+RECT'
    if (-not [RnUpdNative]::GetWindowRect($hwnd, [ref]$rect)) { throw 'GetWindowRect failed' }
    $winW = $rect.Right - $rect.Left
    $winH = $rect.Bottom - $rect.Top
    if ($winW -le 0 -or $winH -le 0) { throw "invalid window bounds ${winW}x${winH}" }
    $clickX = $rect.Left + [int][Math]::Round($winW * $ChipRelX)
    $clickY = $rect.Top + [int][Math]::Round($winH * $ChipRelY)
    $script:click = [ordered]@{
        x      = $clickX
        y      = $clickY
        rel_x  = $ChipRelX
        rel_y  = $ChipRelY
        window = [ordered]@{ left = $rect.Left; top = $rect.Top; width = $winW; height = $winH }
    }
    Set-Foreground $hwnd
    [void][RnUpdNative]::SetCursorPos($clickX, $clickY)
    Start-Sleep -Milliseconds 250
    [RnUpdNative]::mouse_event(0x0002, 0, 0, 0, [UIntPtr]::Zero)   # left down
    Start-Sleep -Milliseconds 80
    [RnUpdNative]::mouse_event(0x0004, 0, 0, 0, [UIntPtr]::Zero)   # left up

    # ---- wait for the new process and the current pointer -------------------
    $deadline = (Get-Date).AddSeconds($RestartWaitSec)
    $newProc = $null
    while ((Get-Date) -lt $deadline) {
        $newProc = Get-ProcessByExePath $newBin | Select-Object -First 1
        $cur = Normalize-Version (Read-Pointer 'current')
        if ($newProc -and $cur -eq (Normalize-Version $NewVersion)) { break }
        Start-Sleep -Milliseconds 500
    }
    if (-not $newProc) { throw "no runenote-$NewVersion.exe process appeared within $RestartWaitSec s after the click" }
    $script:newPid = $newProc.Id
    if ((Normalize-Version (Read-Pointer 'current')) -ne (Normalize-Version $NewVersion)) {
        throw "bin\current did not switch to $NewVersion (still $(Read-Pointer 'current'))"
    }

    $deadline = (Get-Date).AddSeconds(10)
    while ((Get-Date) -lt $deadline) {
        try { $newProc.Refresh() } catch { }
        if ($newProc.MainWindowHandle -ne [IntPtr]::Zero) { break }
        Start-Sleep -Milliseconds 500
    }
    Start-Sleep -Seconds 2
    $shot2 = Join-Path $OutDir '02-after-click.png'
    if (-not (Save-WindowShot $newProc.MainWindowHandle $shot2)) {
        throw 'could not capture the new window after the restart'
    }
    $script:screenshots += $shot2

    Save-HelperResult 'PASS'
}
catch {
    $script:helperError = $_.Exception.Message
    Save-HelperResult 'FAIL'
}
finally {
    if (-not $KeepRunning) {
        Stop-IsolatedProcess $script:newPid @($newBin)
        Stop-IsolatedProcess $script:oldPid @($OldExe, $oldBin)
    }
}
'@

Set-Content -LiteralPath $helperPath -Value $helper -Encoding UTF8

$inv = [System.Globalization.CultureInfo]::InvariantCulture
$relX = $ChipRelX.ToString('0.######', $inv)
$relY = $ChipRelY.ToString('0.######', $inv)
$helperArg = @(
    '-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', ('"{0}"' -f $helperPath),
    '-OldExe', ('"{0}"' -f $oldBin),
    '-AppDir', ('"{0}"' -f $AppDir),
    '-OldVersion', ('"{0}"' -f $OldVersion),
    '-NewVersion', ('"{0}"' -f $NewVersion),
    '-OutDir', ('"{0}"' -f $OutDir),
    '-ChipRelX', $relX,
    '-ChipRelY', $relY,
    '-MinDownloadMB', $MinDownloadMB,
    '-DownloadWaitSec', $DownloadWaitSec,
    '-PostDownloadWaitSec', $PostDownloadWaitSec,
    '-RestartWaitSec', $RestartWaitSec
) -join ' '
if ($KeepRunning) { $helperArg += ' -KeepRunning' }

$currentUser = [System.Security.Principal.WindowsIdentity]::GetCurrent().Name
$mySession = (Get-Process -Id $PID).SessionId
Write-Step 'INFO' "user=$currentUser session=$mySession task=$TaskName"
if ($mySession -eq 0) {
    Write-Step 'INFO' 'running in session 0 (SSH/service): the GUI is launched through an interactive scheduled task'
}

$registered = $false
$status = 'BLOCKED'
$errorText = ''
try {
    $action = New-ScheduledTaskAction -Execute 'powershell.exe' -Argument $helperArg
    $principal = New-ScheduledTaskPrincipal -UserId $currentUser -LogonType Interactive -RunLevel Limited
    $taskSettings = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries `
        -DontStopIfGoingOnBatteries -ExecutionTimeLimit (New-TimeSpan -Seconds ($DownloadWaitSec + 180))

    Register-ScheduledTask -TaskName $TaskName -Action $action -Principal $principal `
        -Settings $taskSettings -Force | Out-Null
    $registered = $true
    Start-ScheduledTask -TaskName $TaskName

    $deadline = (Get-Date).AddSeconds($DownloadWaitSec + 210)
    while (((Get-Date) -lt $deadline) -and (-not (Test-Path -LiteralPath $helperResultPath))) {
        Start-Sleep -Seconds 2
    }

    if (-not (Test-Path -LiteralPath $helperResultPath)) {
        $status = 'BLOCKED'
        $errorText = "no helper result after $($DownloadWaitSec + 210) s; is a user logged on to the interactive session?"
        Write-Step $status $errorText
    }
    else {
        $helperData = Get-Content -LiteralPath $helperResultPath -Raw | ConvertFrom-Json
        $status = [string]$helperData.status
        $errorText = [string]$helperData.error
        $shots = @()
        if ($helperData.screenshots) { $shots = @($helperData.screenshots) }
        if ($status -eq 'PASS') {
            Write-Step 'PASS' ("update {0} -> {1} verified; click=({2},{3}) old-pid={4} new-pid={5}" -f `
                    $OldVersion, $NewVersion, $helperData.click.x, $helperData.click.y,
                    $helperData.old_pid, $helperData.new_pid)
        }
        else {
            Write-Step 'FAIL' ("helper failed: {0}" -f $errorText)
        }

        Save-Result ([ordered]@{
                status      = $status
                versions    = [ordered]@{ old = $OldVersion; new = $NewVersion }
                current     = $helperData.current
                previous    = $helperData.previous
                click       = $helperData.click
                pid         = [ordered]@{ old = $helperData.old_pid; new = $helperData.new_pid }
                screenshots = $shots
                error       = $errorText
                task        = $TaskName
                app_dir     = $AppDir
                out_dir     = $OutDir
                timestamp   = (Get-Date).ToUniversalTime().ToString('yyyy-MM-ddTHH:mm:ssZ')
            })
    }
}
catch {
    $status = 'BLOCKED'
    $errorText = $_.Exception.Message
    Write-Step $status ("scheduled task setup/run failed: {0}" -f $errorText)
}
finally {
    if ($registered) {
        Stop-ScheduledTask -TaskName $TaskName -ErrorAction SilentlyContinue
        Unregister-ScheduledTask -TaskName $TaskName -Confirm:$false -ErrorAction SilentlyContinue
    }
    # Fallback cleanup: only processes whose image is under the isolated <AppDir>\bin.
    if (-not $KeepRunning) {
        $binRoot = [System.IO.Path]::GetFullPath($binDir).TrimEnd([char]'\')
        Get-Process -ErrorAction SilentlyContinue | ForEach-Object {
            $p = $_
            $path = $null
            try { $path = $p.Path } catch { }
            if (-not [string]::IsNullOrWhiteSpace($path)) {
                $full = [System.IO.Path]::GetFullPath($path)
                if ($full.StartsWith($binRoot + '\', [System.StringComparison]::OrdinalIgnoreCase)) {
                    try {
                        [void]$p.CloseMainWindow()
                        if (-not $p.WaitForExit(5000)) { Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue }
                    }
                    catch { }
                }
            }
        }
    }
}

if (@('PASS', 'FAIL', 'BLOCKED', 'SKIPPED') -notcontains $status) { $status = 'FAIL' }

if (-not (Test-Path -LiteralPath $resultPath)) {
    Save-Result ([ordered]@{
            status      = $status
            versions    = [ordered]@{ old = $OldVersion; new = $NewVersion }
            error       = $errorText
            task        = $TaskName
            app_dir     = $AppDir
            out_dir     = $OutDir
            timestamp   = (Get-Date).ToUniversalTime().ToString('yyyy-MM-ddTHH:mm:ssZ')
        })
}

exit (Get-ExitCode $status)
