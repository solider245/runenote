#!/usr/bin/env bash
# wow-smoke.sh <exe> [vault]
#
# Reproducible CLI/MCP smoke test for a RuneNote Windows build on the `wow`
# test machine (ssh wow, Windows WOW-TEST, user alma).
#
#   scripts/wow-smoke.sh dist-final-0.4.2/runenote-0.4.2-windows-x64.exe
#   scripts/wow-smoke.sh path/to/new.exe path/to/fixture-vault
#
# What runs (all against a throw-away vault under C:\Users\alma\rn-wow-smoke):
#   --version
#   check-note --all --vault <temp> --json
#   mcp-serve --access observe : initialize / tools/list / list_notes /
#                                write_note denied and NOT written to disk
#   mcp-serve --access allow-all: write_note succeeds and the file exists
#   layout --list --json         (temporary RUNENOTE_APP_DIR)
#
# The MCP steps are auto-skipped when the exe has no `mcp-serve` subcommand
# (e.g. the 0.4.2 baseline), so the same script works for future builds.
#
# Nothing outside the temp dir is touched: no real vault, no app config, no
# GUI mouse input, no keys are printed. The remote temp dir is removed on exit.
set -euo pipefail

EXE="${1:-}"
VAULT_ARG="${2:-}"
if [ -z "$EXE" ]; then
  echo "用法: scripts/wow-smoke.sh <exe> [vault]" >&2
  exit 2
fi
if [ ! -f "$EXE" ]; then
  echo "exe 不存在: $EXE" >&2
  exit 2
fi
if [ -n "$VAULT_ARG" ] && [ ! -d "$VAULT_ARG" ]; then
  echo "vault 不存在或不是目录: $VAULT_ARG" >&2
  exit 2
fi

SSH=(ssh -o LogLevel=ERROR wow)
SCP=(scp -o LogLevel=ERROR -q)
REMOTE_DIR='C:\Users\alma\rn-wow-smoke'

WORK="$(mktemp -d)"
cleanup() {
  "${SSH[@]}" 'powershell -NoProfile -Command "Remove-Item -Recurse -Force -ErrorAction SilentlyContinue C:\Users\alma\rn-wow-smoke"' >/dev/null 2>&1 || true
  rm -rf "$WORK"
}
trap cleanup EXIT

# --- fixture vault -----------------------------------------------------------
VAULT_DIR="$WORK/vault"
if [ -n "$VAULT_ARG" ]; then
  cp -a "$VAULT_ARG/." "$VAULT_DIR/" 2>/dev/null || { mkdir -p "$VAULT_DIR"; cp -a "$VAULT_ARG/." "$VAULT_DIR/"; }
else
  mkdir -p "$VAULT_DIR/sub"
  printf '# Hello\n\nWorld note.\n' > "$VAULT_DIR/a.md"
  printf '# 中文标题\n\n这是中文内容，包含 UTF-8。\n' > "$VAULT_DIR/中文.md"
  printf -- '---\nkind: note\n---\n\n# Sub\n\nsub note\n' > "$VAULT_DIR/sub/b.md"
  printf 'not a note\n' > "$VAULT_DIR/ignored.txt"
fi

# --- stage on wow ------------------------------------------------------------
"${SSH[@]}" 'powershell -NoProfile -Command "New-Item -ItemType Directory -Force -Path C:\Users\alma\rn-wow-smoke\vault,C:\Users\alma\rn-wow-smoke\app | Out-Null"'
"${SCP[@]}" "$EXE" wow:rn-wow-smoke/runenote.exe
tar -C "$VAULT_DIR" -cf - . | "${SSH[@]}" 'tar -xf - -C C:\Users\alma\rn-wow-smoke\vault'

# --- PowerShell harness ------------------------------------------------------
cat > "$WORK/smoke.ps1" <<'PS1'
param(
  [Parameter(Mandatory=$true)][string]$ExePath,
  [Parameter(Mandatory=$true)][string]$VaultPath,
  [Parameter(Mandatory=$true)][string]$AppDir
)
$ErrorActionPreference = 'Continue'
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
$OutputEncoding = [System.Text.Encoding]::UTF8

$script:fail = 0

# RuneNote is a GUI-subsystem exe: `& exe` returns no output and no
# $LASTEXITCODE. Always use ProcessStartInfo with redirected stdio so output
# and the exit code are observable.
function Invoke-Exe([string]$argLine, [string[]]$stdinLines = @(), [int]$timeoutMs = 120000) {
  $psi = New-Object System.Diagnostics.ProcessStartInfo
  $psi.FileName = $ExePath
  $psi.Arguments = $argLine
  $psi.UseShellExecute = $false
  $psi.RedirectStandardInput = $true
  $psi.RedirectStandardOutput = $true
  $psi.RedirectStandardError = $true
  $psi.StandardOutputEncoding = [System.Text.Encoding]::UTF8
  $psi.StandardErrorEncoding = [System.Text.Encoding]::UTF8
  $p = [System.Diagnostics.Process]::Start($psi)
  $writer = New-Object System.IO.StreamWriter($p.StandardInput.BaseStream, (New-Object System.Text.UTF8Encoding($false)))
  foreach ($l in $stdinLines) { $writer.WriteLine($l) }
  $writer.Close()
  $out = $p.StandardOutput.ReadToEnd()
  $err = $p.StandardError.ReadToEnd()
  if (-not $p.WaitForExit($timeoutMs)) {
    try { $p.Kill() } catch {}
    throw "process timeout after ${timeoutMs}ms"
  }
  return @{ out = $out; err = $err; code = $p.ExitCode }
}

function Step([string]$name, [scriptblock]$body) {
  $sw = [System.Diagnostics.Stopwatch]::StartNew()
  $status = 'PASS'
  $detail = ''
  try { $detail = [string](& $body) }
  catch { $status = 'FAIL'; $detail = $_.Exception.Message }
  $sw.Stop()
  if ($status -eq 'FAIL') { $script:fail++ }
  $detail = ($detail -replace "`r?`n", ' ')
  Write-Output ("STEP|{0}|{1}|ms={2}|{3}" -f $name, $status, $sw.ElapsedMilliseconds, $detail)
}

function Fail([string]$msg) { throw $msg }

Step 'version' {
  $r = Invoke-Exe '--version'
  if ($r.code -ne 0) { Fail "exit=$($r.code) err=$($r.err)" }
  $out = $r.out.Trim()
  if ($out -notmatch 'RuneNote') { Fail "unexpected output: $out" }
  "exit=0 out=$out"
}

Step 'check-note' {
  $r = Invoke-Exe ('check-note --all --vault "' + $VaultPath + '" --json')
  if ($r.code -ne 0) { Fail "exit=$($r.code) out=$($r.out) err=$($r.err)" }
  $j = $r.out | ConvertFrom-Json
  if (-not $j.ok) { Fail "ok=false out=$($r.out)" }
  "exit=0 files=$($j.files.Count)"
}

Step 'layout' {
  $old = $env:RUNENOTE_APP_DIR
  $env:RUNENOTE_APP_DIR = $AppDir
  try { $r = Invoke-Exe 'layout --list --json' } finally { $env:RUNENOTE_APP_DIR = $old }
  if ($r.code -ne 0) { Fail "exit=$($r.code) out=$($r.out) err=$($r.err)" }
  $j = $r.out | ConvertFrom-Json
  if (-not $j.active) { Fail "no active layout: $($r.out)" }
  "exit=0 active=$($j.active) names=$($j.names -join ',')"
}

$mcpHelp = (Invoke-Exe 'mcp-serve --help').out
$mcpSupported = $mcpHelp -match 'mcp-serve'

function Parse-Rpc([string]$out) {
  $byId = @{}
  foreach ($line in ($out -split "`n")) {
    if (-not $line.Trim()) { continue }
    $m = $line | ConvertFrom-Json
    if ($null -ne $m.id) { $byId[[string]$m.id] = $m }
  }
  return $byId
}

$init = '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"wow-smoke","version":"1"}}}'
$inited = '{"jsonrpc":"2.0","method":"notifications/initialized"}'
$toolsList = '{"jsonrpc":"2.0","id":2,"method":"tools/list"}'
$listNotes = '{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"list_notes","arguments":{}}}'
$writeDenied = '{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"write_note","arguments":{"rel":"blocked.md","content":"blocked\n","create":true}}}'

if (-not $mcpSupported) {
  Write-Output 'STEP|mcp-observe|SKIP|ms=0|exe has no mcp-serve subcommand'
  Write-Output 'STEP|mcp-allow-all|SKIP|ms=0|exe has no mcp-serve subcommand'
} else {
  Step 'mcp-observe' {
    $r = Invoke-Exe ('mcp-serve --vault "' + $VaultPath + '" --data-dir "' + $AppDir + '" --access observe') @($init, $inited, $toolsList, $listNotes, $writeDenied)
    if ($r.code -ne 0) { Fail "exit=$($r.code) err=$($r.err)" }
    $byId = Parse-Rpc $r.out
    if (-not $byId['1'].result.protocolVersion) { Fail 'initialize missing protocolVersion' }
    $toolCount = @($byId['2'].result.tools).Count
    if ($toolCount -ne 8) { Fail "tools/list count=$toolCount (want 8)" }
    if ($byId['3'].result.isError) { Fail 'list_notes errored in observe' }
    $listed = $byId['3'].result.content[0].text | ConvertFrom-Json
    if (-not $listed.notes) { Fail 'list_notes returned no notes' }
    $denied = $byId['4'].result
    if (-not $denied.isError) { Fail 'write_note NOT denied in observe' }
    $msg = $denied.content[0].text
    if ($msg -notmatch 'permission_denied') { Fail "deny text unexpected: $msg" }
    if (Test-Path (Join-Path $VaultPath 'blocked.md')) { Fail 'blocked.md was written despite observe' }
    "exit=0 proto=$($byId['1'].result.protocolVersion) tools=$toolCount listed=$(@($listed.notes).Count) write=denied(no file)"
  }

  Step 'mcp-allow-all' {
    $writeOk = '{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"write_note","arguments":{"rel":"written.md","content":"hello from wow smoke\n","create":true}}}'
    $r = Invoke-Exe ('mcp-serve --vault "' + $VaultPath + '" --data-dir "' + $AppDir + '" --access allow-all') @($init, $inited, $writeOk)
    if ($r.code -ne 0) { Fail "exit=$($r.code) err=$($r.err)" }
    $byId = Parse-Rpc $r.out
    $res = $byId['5'].result
    if ($res.isError) { Fail "write_note errored: $($res.content[0].text)" }
    $target = Join-Path $VaultPath 'written.md'
    if (-not (Test-Path $target)) { Fail 'written.md missing on disk' }
    $content = Get-Content -Raw -Encoding UTF8 $target
    if ($content -notmatch 'hello from wow smoke') { Fail "unexpected content: $content" }
    "exit=0 write=ok file=written.md"
  }
}

Write-Output ("SUMMARY|fail={0}" -f $script:fail)
exit $script:fail
PS1

"${SCP[@]}" "$WORK/smoke.ps1" wow:rn-wow-smoke/smoke.ps1

# --- run ---------------------------------------------------------------------
EXE_SHA="$(sha256sum "$EXE" | awk '{print $1}')"
WOW_HOST="$("${SSH[@]}" hostname 2>/dev/null | tr -d '\r')"
echo "wow-smoke: host=${WOW_HOST:-wow} exe=$(basename "$EXE") sha256=$EXE_SHA"
set +e
"${SSH[@]}" 'powershell -NoProfile -ExecutionPolicy Bypass -File C:\Users\alma\rn-wow-smoke\smoke.ps1 -ExePath C:\Users\alma\rn-wow-smoke\runenote.exe -VaultPath C:\Users\alma\rn-wow-smoke\vault -AppDir C:\Users\alma\rn-wow-smoke\app'
RC=$?
set -e
echo "wow-smoke: exit=$RC"
exit "$RC"
