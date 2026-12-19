# GUI smoke scripts

One-page command reference for the real-window GUI checks (T3 macOS / T4 Windows P16).
Full matrix, prerequisites and pass/blocked rules live in [`docs/GUI-TESTING.md`](../../docs/GUI-TESTING.md).

> These scripts never prove a pass by themselves: an unavailable environment must come
> back as **BLOCKED** or **SKIPPED**, never as PASS. Headless screenshots are not a GUI pass.

## Exit codes (both scripts)

| Code | Meaning |
|---|---|
| `0` | PASS |
| `1` | FAIL (assertion failed) |
| `2` | BLOCKED (tool / permission / locked / no interactive session) |
| `3` | SKIPPED (platform not applicable / not covered) |

## macOS — `macos.sh` (Alma computer-use)

Requires: unlocked session, Accessibility + Screen Recording permission, `alma cu` installed.

```bash
alma cu doctor                     # helper + permissions
alma cu list_apps                  # find the running app

# drive an already running instance
scripts/gui-smoke/macos.sh --pid <pid>

# or launch an isolated instance first
scripts/gui-smoke/macos.sh --exe ./target/debug/runenote --vault fixtures/vault

# evidence goes to out/gui/ (screenshots + macos-smoke.log)
scripts/gui-smoke/macos.sh --exe ./target/debug/runenote --out out/gui
```

What it does: `alma cu windows` (bounds) → `alma cu shot` → `alma cu press_key cmd+comma`
(the `⌘,` Settings shortcut) → `alma cu get_app_state` (assert Settings is visible) →
`alma cu shot` → `alma cu press_key Escape` → `alma cu shot`.

Key `alma cu` verbs used: `doctor`, `list_apps`, `windows`, `get_app_state`, `shot`,
`press_key`. See `alma cu help` for the full list.

## Windows P16 — `p16-smoke.ps1` (interactive scheduled task)

Requires: a logged-on interactive desktop session on P16. SSH is session 0 and cannot
open windows.

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File .\scripts\gui-smoke\p16-smoke.ps1 `
  -ExePath "C:\path\to\runenote.exe" `
  -VaultPath "C:\temp\gui-smoke-vault" `
  -OutDir "$env:TEMP\runenote-gui-smoke"
```

What it does: registers `RuneNoteGuiSmoke` (`-LogonType Interactive -RunLevel Limited`),
launches `runenote.exe` in the desktop session, waits for the main window, takes a
DPI-aware screenshot, presses `Ctrl+,` (best effort) and screenshots Settings, writes
`result.json`, then unregisters the task and removes the helper.

## Cross-checks (P16)

- **Motty MCP** (Alma `motty__*`): `motty__list_sessions`, `motty__terminal_exec` (run the
  script above), `motty__desktop_screenshot` (grab the desktop).
  Motty only accepts `Host: 127.0.0.1` through the local tunnel `127.0.0.1:34090`.
- **TailRemote** for the human / main thread to watch the screen.
  URL + credential live in `~/.config/alma/secrets/tailremote.env` (600) — reference the
  path only, never paste the token or the full URL into a report.

## Linux

T0/T1/T2 only: `cargo check`, `cargo test`, headless `--scene/--snap`, and
`scripts/run-acceptance.sh`. There is no `alma cu` helper on Linux.
