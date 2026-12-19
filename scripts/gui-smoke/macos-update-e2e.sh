#!/usr/bin/env bash
# RuneNote self-update E2E on macOS via Alma computer-use (`alma cu`):
# old binary -> background download -> "重启更新" chip click -> new binary runs.
#
# Scope / limits:
#   - macOS only. On any other platform it exits SKIPPED (3); it never fakes a pass.
#   - By default it drives the REAL app dir (~/Library/Application Support/RuneNote),
#     because that is where the real update E2E runs. Override with --app-dir or
#     RUNENOTE_APP_DIR (tests / a throwaway copy).
#   - It stops the running runenote-<old>, starts that same binary, waits for
#     bin/runenote-<new> to be downloaded (> 50 MB, stable size), raises the window,
#     presses cmd+, and Escape (a modal Settings page blocks the status bar),
#     clicks the update chip at (bounds.x + relX*w, bounds.y + relY*h), and waits
#     for bin/current to switch to <new>.
#   - It only kills processes whose command is exactly bin/runenote-<old> or
#     bin/runenote-<new> (or that it started itself, by pid).
#   - Without --keep-running it closes the instance it started when it exits.
#
# Exit codes: 0 PASS, 1 FAIL, 2 BLOCKED (env/tool/permission/locked), 3 SKIPPED.
#
# Usage:
#   scripts/gui-smoke/macos-update-e2e.sh --old-version 0.3.0 --new-version 0.3.1
#   scripts/gui-smoke/macos-update-e2e.sh --old-version 0.3.0 --new-version 0.3.1 \
#       --out-dir out/gui/update-0.3.1 --keep-running
#   scripts/gui-smoke/macos-update-e2e.sh --help
#
# Compatible with the macOS system bash 3.2 (no arrays / mapfile / bash-4 syntax).

set -u

EXIT_PASS=0
EXIT_FAIL=1
EXIT_BLOCKED=2
EXIT_SKIPPED=3

PROG="$(basename "$0")"
OLD_VERSION=""
NEW_VERSION=""
OUT_DIR="out/gui/update-e2e"
KEEP_RUNNING=0
CHIP_REL_X="0.545"
CHIP_REL_Y="0.984"
DOWNLOAD_WAIT=300
RESTART_WAIT=20
APP_DIR="${RUNENOTE_APP_DIR:-$HOME/Library/Application Support/RuneNote}"

LOG=""
OLD_PID=""
NEW_PID=""
CLICK_X=""
CLICK_Y=""
BOUNDS_X=""
BOUNDS_Y=""
BOUNDS_W=""
BOUNDS_H=""
SHOTS_JSON=""
ERROR=""

PASSED=0
FAILED=0
BLOCKED=0
SKIPPED=0

usage() {
  cat <<'EOF'
RuneNote self-update E2E on macOS via Alma computer-use (`alma cu`).

Usage:
  scripts/gui-smoke/macos-update-e2e.sh --old-version X --new-version Y [options]

Required:
  --old-version X    Version of the installed old binary (bin/runenote-X).
  --new-version Y    Version expected to be published (bin/runenote-Y).

Options:
  --out-dir DIR      Evidence directory (default out/gui/update-e2e).
  --app-dir DIR      App dir (default $RUNENOTE_APP_DIR or
                     ~/Library/Application Support/RuneNote).
  --keep-running     Leave the instance started by this script running.
  --chip-rel-x F     Update chip x as a fraction of window width (default 0.545).
  --chip-rel-y F     Update chip y as a fraction of window height (default 0.984).
  --download-wait S  Max seconds to wait for the downloaded binary (default 300).
  --restart-wait S   Max seconds to wait for bin/current to switch (default 20).
  -h, --help         Show this help.

Exit codes: 0 PASS, 1 FAIL, 2 BLOCKED (env/tool/permission/locked), 3 SKIPPED.
See docs/GUI-TESTING.md.
EOF
}

while [ $# -gt 0 ]; do
  case "$1" in
    --old-version|--new-version|--out-dir|--app-dir|--chip-rel-x|--chip-rel-y|--download-wait|--restart-wait)
      if [ $# -lt 2 ]; then
        echo "$PROG: $1 needs a value" >&2
        exit "$EXIT_FAIL"
      fi
      OPT="$1"
      VAL="$2"
      case "$OPT" in
        --old-version) OLD_VERSION="$VAL" ;;
        --new-version) NEW_VERSION="$VAL" ;;
        --out-dir) OUT_DIR="$VAL" ;;
        --app-dir) APP_DIR="$VAL" ;;
        --chip-rel-x) CHIP_REL_X="$VAL" ;;
        --chip-rel-y) CHIP_REL_Y="$VAL" ;;
        --download-wait) DOWNLOAD_WAIT="$VAL" ;;
        --restart-wait) RESTART_WAIT="$VAL" ;;
      esac
      shift 2
      ;;
    --keep-running) KEEP_RUNNING=1; shift ;;
    -h|--help) usage; exit "$EXIT_PASS" ;;
    *) echo "unknown argument: $1 (try --help)" >&2; exit "$EXIT_FAIL" ;;
  esac
done

if [ -z "$OLD_VERSION" ] || [ -z "$NEW_VERSION" ]; then
  usage >&2
  exit "$EXIT_FAIL"
fi
# Binary/pointer names are normalized (update.rs strips a leading "v").
OLD_VERSION="$(printf '%s' "$OLD_VERSION" | sed -e 's/^[[:space:]]*//' -e 's/[[:space:]]*$//' -e 's/^v//')"
NEW_VERSION="$(printf '%s' "$NEW_VERSION" | sed -e 's/^[[:space:]]*//' -e 's/[[:space:]]*$//' -e 's/^v//')"
if [ "$OLD_VERSION" = "$NEW_VERSION" ]; then
  echo "$PROG: --old-version and --new-version must differ (both are $OLD_VERSION)" >&2
  exit "$EXIT_FAIL"
fi
case "$CHIP_REL_X" in ''|*[!0-9.]*) echo "$PROG: invalid --chip-rel-x: $CHIP_REL_X" >&2; exit "$EXIT_FAIL" ;; esac
case "$CHIP_REL_Y" in ''|*[!0-9.]*) echo "$PROG: invalid --chip-rel-y: $CHIP_REL_Y" >&2; exit "$EXIT_FAIL" ;; esac
case "$DOWNLOAD_WAIT" in ''|*[!0-9]*) echo "$PROG: invalid --download-wait: $DOWNLOAD_WAIT" >&2; exit "$EXIT_FAIL" ;; esac
case "$RESTART_WAIT" in ''|*[!0-9]*) echo "$PROG: invalid --restart-wait: $RESTART_WAIT" >&2; exit "$EXIT_FAIL" ;; esac

mkdir -p "$OUT_DIR"
OUT_DIR="$(cd "$OUT_DIR" && pwd)"
LOG="$OUT_DIR/macos-update-e2e.log"
: > "$LOG"

log() { printf '%s\n' "$*" | tee -a "$LOG"; }
info() { log "[INFO] $*"; }

record() {
  # record <PASS|FAIL|BLOCKED|SKIPPED> <message>
  case "$1" in
    PASS) PASSED=$((PASSED + 1)) ;;
    FAIL) FAILED=$((FAILED + 1)); ERROR="$2" ;;
    BLOCKED) BLOCKED=$((BLOCKED + 1)); ERROR="$2" ;;
    SKIPPED) SKIPPED=$((SKIPPED + 1)) ;;
  esac
  log "[$1] $2"
}

json_escape() {
  printf '%s' "$1" | sed -e 's/\\/\\\\/g' -e 's/"/\\"/g' | tr '\n\r\t' '   '
}

num_or_null() {
  case "$1" in
    ''|*[!0-9-]*) printf 'null' ;;
    *) printf '%s' "$1" ;;
  esac
}

read_pointer() {
  _f="$APP_DIR/bin/$1"
  if [ -f "$_f" ]; then
    tr -d '\r\n' < "$_f"
  fi
}

normalize_version() {
  printf '%s' "$1" | sed -e 's/^[[:space:]]*//' -e 's/[[:space:]]*$//' -e 's/^v//'
}

add_shot() {
  _j="\"$(json_escape "$1")\""
  if [ -z "$SHOTS_JSON" ]; then
    SHOTS_JSON="$_j"
  else
    SHOTS_JSON="$SHOTS_JSON, $_j"
  fi
}

write_result() {
  _status="$1"
  _cur="$(read_pointer current)"
  _prev="$(read_pointer previous)"
  _op="$(num_or_null "$OLD_PID")"
  _np="$(num_or_null "$NEW_PID")"
  _cx="$(num_or_null "$CLICK_X")"
  _cy="$(num_or_null "$CLICK_Y")"
  _bx="$(num_or_null "$BOUNDS_X")"
  _by="$(num_or_null "$BOUNDS_Y")"
  _bw="$(num_or_null "$BOUNDS_W")"
  _bh="$(num_or_null "$BOUNDS_H")"
  cat > "$OUT_DIR/result.json" <<EOF
{
  "status": "$_status",
  "platform": "macos",
  "old_version": "$(json_escape "$OLD_VERSION")",
  "new_version": "$(json_escape "$NEW_VERSION")",
  "current": "$(json_escape "$_cur")",
  "previous": "$(json_escape "$_prev")",
  "click": {
    "x": $_cx,
    "y": $_cy,
    "rel_x": $CHIP_REL_X,
    "rel_y": $CHIP_REL_Y,
    "window": { "x": $_bx, "y": $_by, "width": $_bw, "height": $_bh }
  },
  "pid": { "old": $_op, "new": $_np },
  "screenshots": [ $SHOTS_JSON ],
  "error": "$(json_escape "$ERROR")",
  "app_dir": "$(json_escape "$APP_DIR")",
  "timestamp": "$(date -u +%Y-%m-%dT%H:%M:%SZ)"
}
EOF
}

cleanup() {
  if [ "$KEEP_RUNNING" -eq 1 ]; then
    return
  fi
  if [ -n "$NEW_PID" ] && kill -0 "$NEW_PID" 2>/dev/null; then
    info "cleanup: stopping new instance pid=$NEW_PID"
    kill "$NEW_PID" 2>/dev/null || true
    sleep 1
    kill -9 "$NEW_PID" 2>/dev/null || true
  fi
  if [ -n "$OLD_PID" ] && kill -0 "$OLD_PID" 2>/dev/null; then
    info "cleanup: stopping old instance pid=$OLD_PID"
    kill "$OLD_PID" 2>/dev/null || true
    sleep 1
    kill -9 "$OLD_PID" 2>/dev/null || true
  fi
}
trap cleanup EXIT

finish() {
  if [ "$FAILED" -gt 0 ]; then
    _s="FAIL"
  elif [ "$BLOCKED" -gt 0 ]; then
    _s="BLOCKED"
  elif [ "$PASSED" -gt 0 ]; then
    _s="PASS"
  else
    _s="SKIPPED"
  fi
  write_result "$_s"
  log "result: $_s"
  log "counts: passed=$PASSED failed=$FAILED blocked=$BLOCKED skipped=$SKIPPED"
  log "evidence: $OUT_DIR"
  case "$_s" in
    PASS) exit "$EXIT_PASS" ;;
    FAIL) exit "$EXIT_FAIL" ;;
    BLOCKED) exit "$EXIT_BLOCKED" ;;
    *) exit "$EXIT_SKIPPED" ;;
  esac
}

# ---------------------------------------------------------------- prerequisites
if [ "$(uname -s)" != "Darwin" ]; then
  record SKIPPED "not macOS ($(uname -s)); the update E2E runs on a Mac with a graphical session"
  finish
fi

if ! command -v alma >/dev/null 2>&1; then
  record BLOCKED "alma CLI not found on PATH; install Alma or run on a machine that has it"
  finish
fi

DOCTOR_OUT="$OUT_DIR/alma-cu-doctor.txt"
alma cu doctor > "$DOCTOR_OUT" 2>&1
DOCTOR_STATUS=$?
log "alma cu doctor (exit $DOCTOR_STATUS) -> $DOCTOR_OUT"
sed 's/^/    /' "$DOCTOR_OUT" | tee -a "$LOG"
if [ "$DOCTOR_STATUS" -ne 0 ] \
   || grep -qiE 'not found|denied|not granted|no permission|unauthorized|locked' "$DOCTOR_OUT"; then
  record BLOCKED "alma cu doctor reports a missing helper / permission / locked screen; unlock the Mac and grant Accessibility + Screen Recording"
  finish
fi

OLD_BIN="$APP_DIR/bin/runenote-$OLD_VERSION"
NEW_BIN="$APP_DIR/bin/runenote-$NEW_VERSION"
if [ ! -x "$OLD_BIN" ]; then
  record BLOCKED "old binary not executable: $OLD_BIN (check --app-dir / RUNENOTE_APP_DIR)"
  finish
fi
info "app_dir=$APP_DIR"
info "old binary=$OLD_BIN"
info "new binary expected=$NEW_BIN"

# ---------------------------------------------------------------- helpers
list_pids() {
  _target="$1"
  ps -axo pid=,command= | while read -r _p _c; do
    case "$_c" in
      "$_target"|"$_target "*) printf '%s\n' "$_p" ;;
    esac
  done
}

parse_bounds() {
  # Prints "<x> <y> <w> <h>" from `alma cu windows --json` (or its text output).
  _f="$1"
  if command -v python3 >/dev/null 2>&1; then
    _out="$(python3 - "$_f" <<'PY'
import json, re, sys
text = open(sys.argv[1], encoding="utf-8", errors="replace").read()
def walk(o):
    if isinstance(o, dict):
        def num(k):
            v = o.get(k)
            return v if isinstance(v, (int, float)) and not isinstance(v, bool) else None
        x = num("x"); y = num("y")
        if x is None: x = num("left")
        if y is None: y = num("top")
        w = num("width"); h = num("height")
        if w is None: w = num("w")
        if h is None: h = num("h")
        if None not in (x, y, w, h) and w > 0 and h > 0:
            print(int(x), int(y), int(w), int(h)); sys.exit(0)
        for v in o.values():
            walk(v)
    elif isinstance(o, list):
        if len(o) >= 4 and all(isinstance(v, (int, float)) and not isinstance(v, bool) for v in o[:4]) \
                and o[2] > 0 and o[3] > 0:
            print(int(o[0]), int(o[1]), int(o[2]), int(o[3])); sys.exit(0)
        for v in o:
            walk(v)
try:
    walk(json.loads(text))
except SystemExit:
    raise
except Exception:
    pass
m = re.search(r'(\d+)\s*[x×]\s*(\d+)[^\n]*?\(\s*(-?\d+)\s*,\s*(-?\d+)\s*\)', text)
if m:
    print(m.group(3), m.group(4), m.group(1), m.group(2)); sys.exit(0)
sys.exit(1)
PY
)" || true
    if [ -n "$_out" ]; then
      printf '%s\n' "$_out"
      return 0
    fi
  fi
  # No python3: text fallback ("1280x800 @ (320,73)") or "key": value pairs.
  # Leading space so the greedy .* cannot eat the first digit of the width.
  _line=" $(tr '\n' ' ' < "$_f")"
  _out="$(printf '%s' "$_line" | sed -nE 's/.*[^0-9]([0-9]+)[[:space:]]*[x×][[:space:]]*([0-9]+)[^0-9-]*\(([-0-9]+)[[:space:]]*,[[:space:]]*([-0-9]+)\).*/\3 \4 \1 \2/p' | head -1)"
  if [ -n "$_out" ]; then
    printf '%s\n' "$_out"
    return 0
  fi
  get_num() {
    printf '%s' "$_line" | grep -o "\"$1\"[[:space:]]*:[[:space:]]*-*[0-9]*" | head -1 \
      | sed -nE 's/.*: *(-?[0-9]+).*/\1/p'
  }
  _x="$(get_num x)"; [ -z "$_x" ] && _x="$(get_num left)"
  _y="$(get_num y)"; [ -z "$_y" ] && _y="$(get_num top)"
  _w="$(get_num width)"; [ -z "$_w" ] && _w="$(get_num w)"
  _h="$(get_num height)"; [ -z "$_h" ] && _h="$(get_num h)"
  if [ -n "$_x" ] && [ -n "$_y" ] && [ -n "$_w" ] && [ -n "$_h" ]; then
    printf '%s %s %s %s\n' "$_x" "$_y" "$_w" "$_h"
    return 0
  fi
  return 1
}

# ---------------------------------------------------------------- stop old app
# A runenote-<new> instance may already be running (real app dir): remember its
# pids so the post-click check only accepts a process that appeared afterwards.
NEW_PIDS_BEFORE="$(list_pids "$NEW_BIN")"
if [ -n "$NEW_PIDS_BEFORE" ]; then
  info "pre-existing new-version instance(s) (not counted as the restart): $NEW_PIDS_BEFORE"
fi

OLD_PIDS="$(list_pids "$OLD_BIN")"
if [ -n "$OLD_PIDS" ]; then
  info "stopping running old instance(s): $OLD_PIDS"
  for _p in $OLD_PIDS; do
    kill "$_p" 2>/dev/null || true
  done
  sleep 3
  for _p in $OLD_PIDS; do
    if kill -0 "$_p" 2>/dev/null; then
      kill -9 "$_p" 2>/dev/null || true
    fi
  done
else
  info "no running instance of $OLD_BIN"
fi

# ---------------------------------------------------------------- start old app
nohup env RUNENOTE_APP_DIR="$APP_DIR" "$OLD_BIN" > "$OUT_DIR/old-app.log" 2>&1 &
OLD_PID=$!
info "started old binary (pid $OLD_PID); log: $OUT_DIR/old-app.log"
sleep 3
if ! kill -0 "$OLD_PID" 2>/dev/null; then
  record FAIL "old binary exited early; see $OUT_DIR/old-app.log"
  finish
fi

# ---------------------------------------------------------------- window exists
WINDOWS_TXT="$OUT_DIR/alma-cu-windows.txt"
_i=0
while [ "$_i" -lt 20 ]; do
  if alma cu windows "$OLD_PID" > "$WINDOWS_TXT" 2>&1 \
     && ! grep -qiE 'no window|not running|0 windows' "$WINDOWS_TXT"; then
    break
  fi
  sleep 1
  _i=$((_i + 1))
done
if [ "$_i" -ge 20 ]; then
  record FAIL "no RuneNote window for pid $OLD_PID after 20 s; see $WINDOWS_TXT"
  finish
fi
info "window list -> $WINDOWS_TXT"

# ---------------------------------------------------------------- wait download
info "waiting for $NEW_BIN (> 50 MB and stable across two 2 s samples) ..."
LAST_SIZE=-1
STABLE=0
SIZE=0
_i=0
while [ "$_i" -lt "$DOWNLOAD_WAIT" ]; do
  if [ -f "$NEW_BIN" ]; then
    SIZE="$(stat -f%z "$NEW_BIN" 2>/dev/null || echo 0)"
    if [ "$SIZE" -gt 52428800 ]; then
      if [ "$LAST_SIZE" -ge 0 ] && [ "$SIZE" -eq "$LAST_SIZE" ]; then
        STABLE=1
        break
      fi
      LAST_SIZE="$SIZE"
    fi
  fi
  sleep 2
  _i=$((_i + 2))
done
if [ "$STABLE" -ne 1 ]; then
  record FAIL "runenote-$NEW_VERSION was not downloaded and stable (> 50 MB) within ${DOWNLOAD_WAIT}s"
  finish
fi

# Optional sha256 cross-check when a manifest is available.
MANIFEST="${RUNENOTE_LATEST_JSON:-$OUT_DIR/latest.json}"
if [ -f "$MANIFEST" ] && command -v shasum >/dev/null 2>&1; then
  SHA="$(shasum -a 256 "$NEW_BIN" | awk '{print $1}')"
  if grep -qi "$SHA" "$MANIFEST"; then
    info "sha256 $SHA found in $MANIFEST"
  else
    record FAIL "sha256 $SHA of $NEW_BIN is not listed in $MANIFEST"
    finish
  fi
fi
info "new binary ready: $NEW_BIN (size $SIZE); waiting 8 s for the status bar chip"
sleep 8

# ---------------------------------------------------------------- bounds (JSON)
WINDOWS_JSON="$OUT_DIR/alma-cu-windows.json"
if ! alma cu windows "$OLD_PID" --json > "$WINDOWS_JSON" 2>&1 || [ ! -s "$WINDOWS_JSON" ]; then
  # Older alma cu may not know --json: keep the text output for the parser.
  alma cu windows "$OLD_PID" > "$WINDOWS_JSON" 2>&1 || true
fi
BOUNDS="$(parse_bounds "$WINDOWS_JSON")" || true
if [ -z "$BOUNDS" ]; then
  record FAIL "could not parse window bounds from $WINDOWS_JSON"
  finish
fi
BOUNDS_X="$(printf '%s' "$BOUNDS" | awk '{print $1}')"
BOUNDS_Y="$(printf '%s' "$BOUNDS" | awk '{print $2}')"
BOUNDS_W="$(printf '%s' "$BOUNDS" | awk '{print $3}')"
BOUNDS_H="$(printf '%s' "$BOUNDS" | awk '{print $4}')"
info "window bounds ${BOUNDS_W}x${BOUNDS_H} @ (${BOUNDS_X},${BOUNDS_Y})"

# ---------------------------------------------------------------- raise + Esc
alma cu raise "$OLD_PID" > "$OUT_DIR/alma-cu-raise.txt" 2>&1 \
  || info "alma cu raise failed (continuing); see $OUT_DIR/alma-cu-raise.txt"
sleep 1

alma cu press_key cmd+comma --pid="$OLD_PID" > "$OUT_DIR/alma-cu-press-settings.txt" 2>&1
PRESS_STATUS=$?
if [ "$PRESS_STATUS" -eq 0 ]; then
  info "cmd+, sent (Settings opened)"
  sleep 1
else
  info "cmd+, not sent (exit $PRESS_STATUS); continuing"
fi

alma cu press_key Escape --pid="$OLD_PID" > "$OUT_DIR/alma-cu-press-escape.txt" 2>&1
ESC_STATUS=$?
if [ "$ESC_STATUS" -eq 0 ]; then
  info "Escape sent (closes the Settings modal)"
  sleep 2
else
  info "Escape not sent (exit $ESC_STATUS); continuing"
  sleep 1
fi

# ---------------------------------------------------------------- screenshot 1
SHOT1="$OUT_DIR/01-before-click.png"
if ! alma cu shot "$OLD_PID" --out="$SHOT1" > "$OUT_DIR/alma-cu-shot-1.txt" 2>&1 || [ ! -s "$SHOT1" ]; then
  record BLOCKED "screenshot before the click failed (locked screen / Screen Recording permission?); see $OUT_DIR/alma-cu-shot-1.txt"
  finish
fi
add_shot "$SHOT1"
info "screenshot: $SHOT1"

# ---------------------------------------------------------------- click chip
CLICK_X="$(awk -v b="$BOUNDS_X" -v w="$BOUNDS_W" -v r="$CHIP_REL_X" 'BEGIN { printf "%d", b + w * r }')"
CLICK_Y="$(awk -v b="$BOUNDS_Y" -v h="$BOUNDS_H" -v r="$CHIP_REL_Y" 'BEGIN { printf "%d", b + h * r }')"
info "clicking update chip at (${CLICK_X},${CLICK_Y}) = bounds + (${CHIP_REL_X}w, ${CHIP_REL_Y}h)"
if ! alma cu click --pixel "$CLICK_X" "$CLICK_Y" --pid="$OLD_PID" > "$OUT_DIR/alma-cu-click.txt" 2>&1; then
  record FAIL "alma cu click --pixel $CLICK_X $CLICK_Y failed; see $OUT_DIR/alma-cu-click.txt"
  finish
fi

# ---------------------------------------------------------------- current switch
_i=0
SWITCHED=0
while [ "$_i" -lt "$RESTART_WAIT" ]; do
  if [ "$(normalize_version "$(read_pointer current)")" = "$(normalize_version "$NEW_VERSION")" ]; then
    SWITCHED=1
    break
  fi
  sleep 1
  _i=$((_i + 1))
done
if [ "$SWITCHED" -ne 1 ]; then
  ERROR="bin/current did not switch to $NEW_VERSION within ${RESTART_WAIT}s (still $(read_pointer current))"
  record FAIL "$ERROR"
  finish
fi

# ---------------------------------------------------------------- new process
_i=0
while [ "$_i" -lt 10 ]; do
  for _p in $(list_pids "$NEW_BIN"); do
    case " $NEW_PIDS_BEFORE " in
      *" $_p "*) ;;
      *) NEW_PID="$_p"; break ;;
    esac
  done
  if [ -n "$NEW_PID" ]; then
    break
  fi
  sleep 1
  _i=$((_i + 1))
done
if [ -z "$NEW_PID" ]; then
  ERROR="bin/current is $NEW_VERSION but no runenote-$NEW_VERSION process is running"
  record FAIL "$ERROR"
  finish
fi
info "new instance running: pid=$NEW_PID"

# ---------------------------------------------------------------- screenshot 2
sleep 2
SHOT2="$OUT_DIR/02-after-click.png"
if ! alma cu shot "$NEW_PID" --out="$SHOT2" > "$OUT_DIR/alma-cu-shot-2.txt" 2>&1 || [ ! -s "$SHOT2" ]; then
  ERROR="screenshot after the restart failed; see $OUT_DIR/alma-cu-shot-2.txt"
  record FAIL "$ERROR"
  finish
fi
add_shot "$SHOT2"
info "screenshot: $SHOT2"

record PASS "update $OLD_VERSION -> $NEW_VERSION verified (current=$NEW_VERSION, pid=$NEW_PID)"
finish
