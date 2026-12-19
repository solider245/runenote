# GUI smoke report — <YYYY-MM-DD>

> Copy this template to `docs/gui-smoke-<date>.md` (or keep the filled copy in
> `out/gui/<run>/`). **Do not put tokens, full TailRemote URLs or API keys in it.**

## Run metadata

| Field | Value |
|---|---|
| Date / time | |
| RuneNote version | |
| Commit | |
| Build | debug / release |
| Executed by | (person / agent / lane) |
| Scope | T3 macOS / T4 Windows P16 / both |

## Environment

| Item | Value |
|---|---|
| OS + version | |
| Session | unlocked interactive / locked / none |
| `alma cu` version + `alma cu doctor` | (paste summary, not tokens) |
| TCC permissions | Accessibility: yes/no · Screen Recording: yes/no |
| Motty MCP | reachable / not reachable (tunnel `127.0.0.1:34090`) |
| TailRemote | used / not used — reference `~/.config/alma/secrets/tailremote.env`, URL redacted as `http://<host>:7442/t/<redacted>` |
| Display / scale | |

## Steps

| # | Layer | Command | AX / text assertion | Screenshot | Result | Blocked reason |
|---|---|---|---|---|---|---|
| 1 | T3 | `alma cu windows <pid>` | window exists; bounds recorded | `01-window.png` | PASS/FAIL/BLOCKED/SKIPPED | |
| 2 | T3 | `alma cu shot <pid> --out=...` | file non-empty PNG | `01-window.png` | | |
| 3 | T3 | `alma cu press_key cmd+comma` | exit 0 | | | |
| 4 | T3 | `alma cu get_app_state <pid> --no-shot` | Settings text present | `02-settings.png` | | |
| 5 | T3 | `alma cu press_key Escape` | exit 0 | `03-after-escape.png` | | |
| 6 | T4 | `p16-smoke.ps1 -ExePath ...` | main window + bounds | `01-window.png` | | |
| 7 | T4 | (script) `Ctrl+,` | Settings screenshot | `02-settings.png` | | |
| 8 | T4 | Motty `desktop_screenshot` | cross-check | | | |

Add one row per UI checklist item from `docs/GUI-TESTING.md` §7.

## UI checklist

| Item | AX / text assertion | Screenshot | Result |
|---|---|---|---|
| `⌘F` find bar + hit count | | | |
| AI panel export / copy | | | |
| AI temperature presets `0.2/0.7/1.0` | | | |
| Settings reset to default | | | |
| Plugin config save | | | |
| Font size shortcut | | | |
| Right panel shortcut | | | |
| About page (version, data dir) | | | |

## Summary

- PASS: <!-- n -->
- FAIL: <!-- n -->
- BLOCKED: <!-- n -->
- SKIPPED: <!-- n -->

## Blocked / skipped items (must be listed)

- <!-- item, reason, what was tried, residual risk -->

## Artifacts

- Evidence dir: `out/gui/<run>/`
- Logs:
- Screenshots:

## Notes / follow-ups

-
