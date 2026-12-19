#!/usr/bin/env bash
# RuneNote macOS GUI smoke test via Alma computer-use (`alma cu`).
#
# Scope / limits:
#   - macOS only. On any other platform it exits SKIPPED (3); it never fakes a pass.
#   - Requires an unlocked graphical session and Accessibility + Screen Recording
#     permission for the process running `alma cu` (see docs/GUI-TESTING.md).
#   - It drives the REAL RuneNote window: list windows, check bounds, screenshot,
#     press cmd+, (the ⌘, Settings shortcut), assert Settings is visible, Escape.
#   - Every step prints PASS / FAIL / BLOCKED / SKIPPED and a screenshot path.
#
# Exit codes: 0 PASS, 1 FAIL, 2 BLOCKED (env/tool/permission/locked), 3 SKIPPED.
#
# Usage:
#   scripts/gui-smoke/macos.sh [--pid N] [--app <bundle|name>] [--exe PATH]
#                              [--vault PATH] [--out DIR] [--launch-wait SEC]
#   scripts/gui-smoke/macos.sh --help
#
# Compatible with the macOS system bash 3.2 (no arrays / mapfile / bash-4 syntax).

set -u

EXIT_PASS=0
EXIT_FAIL=1
EXIT_BLOCKED=2
EXIT_SKIPPED=3

PROG="$(basename "$0")"
OUT="out/gui"
APP_SELECTOR=""
APP_PID=""
EXE=""
VAULT=""
LAUNCH_WAIT=5
SETTINGS_KEY="cmd+comma"   # xdotool key name for the ⌘, shortcut
SETTINGS_RE='Settings|设置|General|通用|Appearance|外观|About|关于|Plugins|插件'
LOG=""

FAILED=0
BLOCKED=0
SKIPPED=0
PASSED=0

usage() {
  cat <<'EOF'
RuneNote macOS GUI smoke test via Alma computer-use (`alma cu`). macOS only.

Usage:
  scripts/gui-smoke/macos.sh [options]

Options:
  --pid N            Existing RuneNote pid to drive.
  --app <selector>   Bundle id / app name accepted by `alma cu windows`.
  --exe PATH         Launch this binary first (isolated RUNENOTE_APP_DIR).
  --vault PATH       Vault for --exe (default: <out>/vault).
  --out DIR          Evidence directory (default: out/gui).
  --launch-wait SEC  Seconds to wait after launching --exe (default: 5).
  -h, --help         Show this help.

Exit codes: 0 PASS, 1 FAIL, 2 BLOCKED (env/tool/permission/locked), 3 SKIPPED.
See docs/GUI-TESTING.md.
EOF
}

while [ $# -gt 0 ]; do
  case "$1" in
    --pid|--app|--exe|--vault|--out|--launch-wait)
      if [ $# -lt 2 ]; then
        echo "$PROG: $1 needs a value" >&2
        exit "$EXIT_FAIL"
      fi
      OPT="$1"
      VAL="$2"
      case "$OPT" in
        --pid) APP_PID="$VAL" ;;
        --app) APP_SELECTOR="$VAL" ;;
        --exe) EXE="$VAL" ;;
        --vault) VAULT="$VAL" ;;
        --out) OUT="$VAL" ;;
        --launch-wait) LAUNCH_WAIT="$VAL" ;;
      esac
      shift 2
      ;;
    -h|--help) usage; exit "$EXIT_PASS" ;;
    *) echo "unknown argument: $1 (try --help)" >&2; exit "$EXIT_FAIL" ;;
  esac
done

mkdir -p "$OUT"
LOG="$OUT/macos-smoke.log"
: > "$LOG"

log() { printf '%s\n' "$*" | tee -a "$LOG"; }

record() {
  # record <PASS|FAIL|BLOCKED|SKIPPED> <message>
  case "$1" in
    PASS) PASSED=$((PASSED + 1)) ;;
    FAIL) FAILED=$((FAILED + 1)) ;;
    BLOCKED) BLOCKED=$((BLOCKED + 1)) ;;
    SKIPPED) SKIPPED=$((SKIPPED + 1)) ;;
  esac
  log "[$1] $2"
}

finish() {
  log "----"
  log "summary: PASS=$PASSED FAIL=$FAILED BLOCKED=$BLOCKED SKIPPED=$SKIPPED"
  log "log: $LOG"
  if [ "$FAILED" -gt 0 ]; then
    exit "$EXIT_FAIL"
  elif [ "$BLOCKED" -gt 0 ]; then
    exit "$EXIT_BLOCKED"
  elif [ "$PASSED" -eq 0 ]; then
    exit "$EXIT_SKIPPED"
  fi
  exit "$EXIT_PASS"
}

# ---------------------------------------------------------------- prerequisites
if [ "$(uname -s)" != "Darwin" ]; then
  record SKIPPED "not macOS ($(uname -s)); T3 only runs on a Mac with a graphical session"
  finish
fi

if ! command -v alma >/dev/null 2>&1; then
  record BLOCKED "alma CLI not found on PATH; install Alma or run on a machine that has it"
  finish
fi

DOCTOR_OUT="$OUT/alma-cu-doctor.txt"
alma cu doctor > "$DOCTOR_OUT" 2>&1
DOCTOR_STATUS=$?
log "alma cu doctor (exit $DOCTOR_STATUS) -> $DOCTOR_OUT"
sed 's/^/    /' "$DOCTOR_OUT" | tee -a "$LOG"
if [ "$DOCTOR_STATUS" -ne 0 ] \
   || grep -qiE 'not found|denied|not granted|no permission|unauthorized|locked' "$DOCTOR_OUT"; then
  record BLOCKED "alma cu doctor reports a missing helper / permission / locked screen; unlock the Mac and grant Accessibility + Screen Recording"
  finish
fi

# ---------------------------------------------------------------- resolve target
if [ -n "$EXE" ]; then
  if [ ! -x "$EXE" ]; then
    record FAIL "--exe not executable: $EXE"
    finish
  fi
  APPDIR="$OUT/appdir"
  VAULTDIR="${VAULT:-$OUT/vault}"
  mkdir -p "$APPDIR" "$VAULTDIR"
  log "launching $EXE (RUNENOTE_APP_DIR=$APPDIR, --vault $VAULTDIR)"
  RUNENOTE_APP_DIR="$APPDIR" "$EXE" --vault "$VAULTDIR" > "$OUT/app.log" 2>&1 &
  APP_PID=$!
  sleep "$LAUNCH_WAIT"
  if ! kill -0 "$APP_PID" 2>/dev/null; then
    record FAIL "app exited early; see $OUT/app.log"
    finish
  fi
fi

if [ -n "$APP_PID" ]; then
  TARGET="$APP_PID"
elif [ -n "$APP_SELECTOR" ]; then
  TARGET="$APP_SELECTOR"
else
  # Try to discover a running RuneNote instance.
  APPS_OUT="$OUT/alma-cu-apps.txt"
  alma cu list_apps > "$APPS_OUT" 2>&1 || true
  TARGET="$(grep -iE 'runenote' "$APPS_OUT" | head -1 | grep -oE '[0-9]+' | head -1)"
  if [ -z "$TARGET" ]; then
    record BLOCKED "RuneNote is not running and no --pid/--app/--exe was given; start it first or pass --exe PATH"
    finish
  fi
  log "discovered RuneNote target: $TARGET (from $APPS_OUT)"
fi

PID_FLAG=""
if [ -n "$APP_PID" ]; then
  PID_FLAG="--pid=$APP_PID"
fi

# ---------------------------------------------------------------- step 1: windows
WINDOWS_OUT="$OUT/alma-cu-windows.txt"
alma cu windows "$TARGET" > "$WINDOWS_OUT" 2>&1
WINDOWS_STATUS=$?
log "alma cu windows $TARGET (exit $WINDOWS_STATUS) -> $WINDOWS_OUT"
sed 's/^/    /' "$WINDOWS_OUT" | tee -a "$LOG"
if [ "$WINDOWS_STATUS" -ne 0 ] || [ ! -s "$WINDOWS_OUT" ] \
   || grep -qiE 'no window|not running|0 windows' "$WINDOWS_OUT"; then
  record FAIL "no RuneNote window found for target $TARGET"
  finish
fi
BOUNDS="$(grep -oE '[0-9]+[[:space:]]*[x×][[:space:]]*[0-9]+' "$WINDOWS_OUT" | head -1)"
if [ -n "$BOUNDS" ]; then
  log "window bounds (recorded, expected ~1280x800): $BOUNDS"
else
  log "window bounds: not parseable from output (recorded raw above)"
fi
record PASS "RuneNote window present (target $TARGET)"

# ---------------------------------------------------------------- step 2: shot
SHOT1="$OUT/01-window.png"
alma cu shot "$TARGET" --out="$SHOT1" > "$OUT/alma-cu-shot-1.txt" 2>&1
SHOT1_STATUS=$?
if [ "$SHOT1_STATUS" -ne 0 ] || [ ! -s "$SHOT1" ]; then
  record BLOCKED "screenshot failed (locked screen / Screen Recording permission / window not visible); see $OUT/alma-cu-shot-1.txt"
  finish
fi
record PASS "window screenshot -> $SHOT1"

# ---------------------------------------------------------------- step 3: cmd+,
alma cu press_key "$SETTINGS_KEY" $PID_FLAG > "$OUT/alma-cu-press-settings.txt" 2>&1
KEY_STATUS=$?
log "alma cu press_key $SETTINGS_KEY $PID_FLAG (exit $KEY_STATUS)"
sed 's/^/    /' "$OUT/alma-cu-press-settings.txt" | tee -a "$LOG"
if [ "$KEY_STATUS" -ne 0 ]; then
  # exit 1 = key not sent, 3 = menu item disabled (documented by `alma cu help`)
  record FAIL "could not send $SETTINGS_KEY (exit $KEY_STATUS; 1=not sent, 3=menu item disabled)"
  finish
fi
sleep 1

# ---------------------------------------------------------------- step 4: assert
STATE_OUT="$OUT/alma-cu-settings-state.txt"
alma cu get_app_state "$TARGET" --no-shot --depth=6 > "$STATE_OUT" 2>&1
STATE_STATUS=$?
if [ "$STATE_STATUS" -ne 0 ] || [ ! -s "$STATE_OUT" ]; then
  record BLOCKED "could not read AX state after cmd+,; see $STATE_OUT"
  finish
fi
if grep -qiE "$SETTINGS_RE" "$STATE_OUT"; then
  record PASS "Settings UI visible after cmd+, (matched /$SETTINGS_RE/)"
else
  record FAIL "Settings UI not detected after cmd+,; expected one of /$SETTINGS_RE/ in AX output"
fi

SHOT2="$OUT/02-settings.png"
alma cu shot "$TARGET" --out="$SHOT2" > "$OUT/alma-cu-shot-2.txt" 2>&1
if [ $? -eq 0 ] && [ -s "$SHOT2" ]; then
  record PASS "settings screenshot -> $SHOT2"
else
  record BLOCKED "settings screenshot failed; see $OUT/alma-cu-shot-2.txt"
fi

# ---------------------------------------------------------------- step 5: Escape
alma cu press_key Escape $PID_FLAG > "$OUT/alma-cu-press-escape.txt" 2>&1
ESC_STATUS=$?
if [ "$ESC_STATUS" -eq 0 ]; then
  sleep 1
  SHOT3="$OUT/03-after-escape.png"
  alma cu shot "$TARGET" --out="$SHOT3" > "$OUT/alma-cu-shot-3.txt" 2>&1
  if [ $? -eq 0 ] && [ -s "$SHOT3" ]; then
    record PASS "Escape sent; screenshot -> $SHOT3"
  else
    record BLOCKED "Escape sent but screenshot failed; see $OUT/alma-cu-shot-3.txt"
  fi
else
  record FAIL "could not send Escape (exit $ESC_STATUS)"
fi

finish
