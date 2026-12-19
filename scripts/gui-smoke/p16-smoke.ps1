#Requires -Version 5.1
<#
.SYNOPSIS
    RuneNote GUI smoke test for the Windows P16 box.

.DESCRIPTION
    Registers a short-lived *interactive* scheduled task so RuneNote launches in the
    logged-on desktop session (session 1), waits for its main window, takes a
    DPI-aware screenshot, presses Ctrl+, (best effort) and screenshots the Settings
    page. Results are written as JSON into -OutDir; the task and the temporary helper
    are removed afterwards.

    You cannot open a GUI window from an SSH session 0 - that is why this uses a
    scheduled task with -LogonType Interactive.

    Alternatives / cross-checks:
      * Motty MCP: motty__terminal_exec (run this script on P16),
        motty__desktop_screenshot (grab the desktop), motty__list_sessions.
      * TailRemote: watch the P16 screen in a browser for the human / main thread.
        The URL lives in ~/.config/alma/secrets/tailremote.env - never print the token.

    This script only creates/removes its own scheduled task and its own temp files.
    It does not touch OpenSSH config and does not write any credentials.

.PARAMETER ExePath
    Path to runenote.exe on P16.

.PARAMETER VaultPath
    Vault passed to RuneNote. Defaults to <OutDir>\vault (isolated, never a real vault).

.PARAMETER OutDir
    Evidence directory. Defaults to %TEMP%\runenote-gui-smoke.

.PARAMETER TaskName
    Scheduled task name to register. Defaults to RuneNoteGuiSmoke.

.PARAMETER TimeoutSec
    How long to wait for the main window inside the interactive session.

.PARAMETER KeepArtifacts
    Keep the helper script in addition to the screenshots / result.json.

.OUTPUTS
    Exit codes: 0 PASS, 1 FAIL, 2 BLOCKED, 3 SKIPPED.
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)][string]$ExePath,
    [string]$VaultPath = '',
    [string]$AppDir = '',
    [string]$OutDir = (Join-Path $env:TEMP 'runenote-gui-smoke'),
    [string]$TaskName = 'RuneNoteGuiSmoke',
    [int]$TimeoutSec = 60,
    [switch]$KeepArtifacts
)

$ErrorActionPreference = 'Stop'

$EXIT_PASS = 0
$EXIT_FAIL = 1
$EXIT_BLOCKED = 2
$EXIT_SKIPPED = 3

function Write-Step {
    param([string]$Status, [string]$Message)
    Write-Host ("[{0}] {1}" -f $Status, $Message)
}

if ($env:OS -ne 'Windows_NT') {
    Write-Step 'SKIPPED' "not Windows (OS=$env:OS); T4 runs on the P16 Windows desktop session"
    exit $EXIT_SKIPPED
}

if (-not (Test-Path -LiteralPath $ExePath -PathType Leaf)) {
    Write-Step 'BLOCKED' "exe not found: $ExePath"
    exit $EXIT_BLOCKED
}
$ExePath = (Resolve-Path -LiteralPath $ExePath).Path

if (-not (Test-Path -LiteralPath $OutDir)) {
    New-Item -ItemType Directory -Path $OutDir -Force | Out-Null
}
$OutDir = (Resolve-Path -LiteralPath $OutDir).Path
$helperPath = Join-Path $OutDir 'p16-helper.ps1'
$resultPath = Join-Path $OutDir 'result.json'
Remove-Item -LiteralPath $resultPath -ErrorAction SilentlyContinue

if ([string]::IsNullOrWhiteSpace($VaultPath)) {
    $VaultPath = Join-Path $OutDir 'vault'
}
if (-not (Test-Path -LiteralPath $VaultPath)) {
    New-Item -ItemType Directory -Path $VaultPath -Force | Out-Null
}
$VaultPath = (Resolve-Path -LiteralPath $VaultPath).Path

$currentUser = [System.Security.Principal.WindowsIdentity]::GetCurrent().Name
$mySession = (Get-Process -Id $PID).SessionId
Write-Step 'INFO' "user=$currentUser session=$mySession out=$OutDir"
if ($mySession -eq 0) {
    Write-Step 'INFO' 'running in session 0 (SSH/service): the GUI is launched through an interactive scheduled task'
}

# ---------------------------------------------------------------------------
# Helper that runs inside the interactive session. It is a single-quoted here-string
# so its $variables stay literal until it runs; the C# block uses a double-quoted
# here-string, which does not collide with the outer '@ terminator.
# ---------------------------------------------------------------------------
$helper = @'
param(
    [Parameter(Mandatory = $true)][string]$ExePath,
    [string]$VaultPath = '',
    [string]$AppDir = '',
    [string]$OutDir = '',
    [int]$WaitSec = 45
)
$ErrorActionPreference = 'Stop'
$resultPath = Join-Path $OutDir 'result.json'
function Save-Result {
    param([hashtable]$Data)
    ($Data | ConvertTo-Json -Depth 4) | Set-Content -LiteralPath $resultPath -Encoding UTF8
}
$proc = $null
try {
    Add-Type -AssemblyName System.Drawing
    Add-Type -AssemblyName System.Windows.Forms

    $signature = @"
using System;
using System.Runtime.InteropServices;
public static class RnNative {
    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left; public int Top; public int Right; public int Bottom; }
    [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
    [DllImport("user32.dll")] public static extern bool SetProcessDpiAwarenessContext(IntPtr value);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hWnd, out RECT rect);
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern void keybd_event(byte bVk, byte bScan, uint dwFlags, UIntPtr dwExtraInfo);
}
"@
    Add-Type -TypeDefinition $signature

    # DPI awareness: PER_MONITOR_AWARE_V2 (-4), fall back to system-aware.
    try { [void][RnNative]::SetProcessDpiAwarenessContext([IntPtr]::new(-4)) }
    catch { [void][RnNative]::SetProcessDPIAware() }

    if (-not [string]::IsNullOrWhiteSpace($AppDir)) {
        New-Item -ItemType Directory -Path $AppDir -Force | Out-Null
        $env:RUNENOTE_APP_DIR = $AppDir
    }
    $appArgLine = ''
    if (-not [string]::IsNullOrWhiteSpace($VaultPath)) { $appArgLine = "--vault `"$VaultPath`"" }
    if ($appArgLine) { $proc = Start-Process -FilePath $ExePath -ArgumentList $appArgLine -PassThru }
    else { $proc = Start-Process -FilePath $ExePath -PassThru }

    $deadline = (Get-Date).AddSeconds($WaitSec)
    $hwnd = [IntPtr]::Zero
    while ((Get-Date) -lt $deadline) {
        Start-Sleep -Milliseconds 500
        try { $proc.Refresh() } catch { }
        if ($proc.HasExited) { throw "RuneNote exited early (code $($proc.ExitCode))" }
        if ($proc.MainWindowHandle -ne [IntPtr]::Zero) { $hwnd = $proc.MainWindowHandle; break }
    }
    if ($hwnd -eq [IntPtr]::Zero) { throw "no main window after $WaitSec s" }

    $rect = New-Object -TypeName 'RnNative+RECT'
    [void][RnNative]::GetWindowRect($hwnd, [ref]$rect)
    $winWidth = $rect.Right - $rect.Left
    $winHeight = $rect.Bottom - $rect.Top
    if ($winWidth -le 0 -or $winHeight -le 0) { throw "invalid window bounds ${winWidth}x${winHeight}" }

    # Clamp the capture rectangle to the visible virtual screen.
    $vs = [System.Windows.Forms.SystemInformation]::VirtualScreen
    $capLeft = [Math]::Max($rect.Left, $vs.Left)
    $capTop = [Math]::Max($rect.Top, $vs.Top)
    $capRight = [Math]::Min($rect.Right, $vs.Right)
    $capBottom = [Math]::Min($rect.Bottom, $vs.Bottom)
    $capWidth = $capRight - $capLeft
    $capHeight = $capBottom - $capTop
    if ($capWidth -le 0 -or $capHeight -le 0) { throw "window is off-screen (bounds $winWidth x $winHeight)" }

    $shot1 = Join-Path $OutDir '01-window.png'
    $bmp = New-Object System.Drawing.Bitmap $capWidth, $capHeight
    $gfx = [System.Drawing.Graphics]::FromImage($bmp)
    $gfx.CopyFromScreen($capLeft, $capTop, 0, 0, $bmp.Size)
    $bmp.Save($shot1, [System.Drawing.Imaging.ImageFormat]::Png)
    $gfx.Dispose(); $bmp.Dispose()

    # Best effort: focus the window and press Ctrl+, (Settings shortcut).
    [void][RnNative]::SetForegroundWindow($hwnd)
    Start-Sleep -Milliseconds 400
    # Send Ctrl+, with keybd_event; SendKeys can block indefinitely in a
    # non-interactive helper hosted by Task Scheduler.
    [RnNative]::keybd_event(0x11, 0, 0, [UIntPtr]::Zero)
    [RnNative]::keybd_event(0xBC, 0, 0, [UIntPtr]::Zero)
    [RnNative]::keybd_event(0xBC, 0, 2, [UIntPtr]::Zero)
    [RnNative]::keybd_event(0x11, 0, 2, [UIntPtr]::Zero)
    Start-Sleep -Milliseconds 900

    $shot2 = Join-Path $OutDir '02-settings.png'
    $bmp2 = New-Object System.Drawing.Bitmap $capWidth, $capHeight
    $gfx2 = [System.Drawing.Graphics]::FromImage($bmp2)
    $gfx2.CopyFromScreen($capLeft, $capTop, 0, 0, $bmp2.Size)
    $bmp2.Save($shot2, [System.Drawing.Imaging.ImageFormat]::Png)
    $gfx2.Dispose(); $bmp2.Dispose()

    Save-Result @{
        status      = 'PASS'
        pid         = $proc.Id
        hwnd        = $hwnd.ToInt64()
        window      = @{ left = $rect.Left; top = $rect.Top; width = $winWidth; height = $winHeight }
        capture     = @{ left = $capLeft; top = $capTop; width = $capWidth; height = $capHeight }
        screenshots = @($shot1, $shot2)
        note        = 'DPI-aware window screenshot; Ctrl+, sent with keybd_event (best effort)'
    }
}
catch {
    Save-Result @{ status = 'FAIL'; error = $_.Exception.Message }
}
finally {
    if ($proc -and -not $proc.HasExited) {
        Stop-Process -Id $proc.Id -Force -ErrorAction SilentlyContinue
    }
}
'@

Set-Content -LiteralPath $helperPath -Value $helper -Encoding UTF8

$taskArg = "-NoProfile -ExecutionPolicy Bypass -File `"$helperPath`" " +
           "-ExePath `"$ExePath`" -OutDir `"$OutDir`" -WaitSec $TimeoutSec " +
           "-VaultPath `"$VaultPath`" -AppDir `"$AppDir`""

$registered = $false
$exitCode = $EXIT_BLOCKED
try {
    $action = New-ScheduledTaskAction -Execute 'powershell.exe' -Argument $taskArg
    $principal = New-ScheduledTaskPrincipal -UserId $currentUser -LogonType Interactive -RunLevel Limited
    $taskSettings = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries `
        -DontStopIfGoingOnBatteries -ExecutionTimeLimit (New-TimeSpan -Seconds ($TimeoutSec + 60))

    Register-ScheduledTask -TaskName $TaskName -Action $action -Principal $principal `
        -Settings $taskSettings -Force | Out-Null
    $registered = $true
    Start-ScheduledTask -TaskName $TaskName

    $deadline = (Get-Date).AddSeconds($TimeoutSec + 30)
    while (((Get-Date) -lt $deadline) -and (-not (Test-Path -LiteralPath $resultPath))) {
        Start-Sleep -Seconds 2
    }

    if (-not (Test-Path -LiteralPath $resultPath)) {
        Write-Step 'BLOCKED' "no result after $($TimeoutSec + 30) s; is a user logged on to the interactive session?"
        $exitCode = $EXIT_BLOCKED
    }
    else {
        $result = Get-Content -LiteralPath $resultPath -Raw | ConvertFrom-Json
        if ($result.status -eq 'PASS') {
            Write-Step 'PASS' ("window pid={0} bounds={1}x{2} screenshots={3}" -f `
                $result.pid, $result.window.width, $result.window.height, ($result.screenshots -join ', '))
            $exitCode = $EXIT_PASS
        }
        else {
            Write-Step 'FAIL' ("helper failed: {0}" -f $result.error)
            $exitCode = $EXIT_FAIL
        }
    }
}
catch {
    Write-Step 'BLOCKED' ("scheduled task setup/run failed: {0}" -f $_.Exception.Message)
    $exitCode = $EXIT_BLOCKED
}
finally {
    if ($registered) {
        Unregister-ScheduledTask -TaskName $TaskName -Confirm:$false -ErrorAction SilentlyContinue
    }
    if (-not $KeepArtifacts) {
        Remove-Item -LiteralPath $helperPath -ErrorAction SilentlyContinue
    }
}

exit $exitCode
