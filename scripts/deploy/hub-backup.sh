#!/usr/bin/env bash
# Backup / restore / timer installer for a RuneNote sync hub data directory.
#
# Every subcommand is a dry-run unless --apply is given.
#
#   hub-backup.sh backup --data DIR [--out DIR] [--keep N] [--apply]
#   hub-backup.sh restore --archive FILE --data DIR [--apply]
#   hub-backup.sh install-timer [--time HH:MM] [--data DIR] [--out DIR] [--keep N] [--apply]
#
# Defaults:
#   --data /vol2/1000/runenote-hub/hub
#   --out  /vol2/1000/runenote-hub-backups
#   --keep 14
#   --time 03:20
#
# The hub token is never printed. A backup may contain it, so archives are 0600.

set -euo pipefail

DEFAULT_DATA=/vol2/1000/runenote-hub/hub
DEFAULT_OUT=/vol2/1000/runenote-hub-backups
DEFAULT_KEEP=14
DEFAULT_TIME=03:20

# Written after every --apply backup (success or failure) so the timer's result
# stays visible even when nobody reads the journal.
STATUS_FILE_NAME=.hub-backup-status.json
# Optional alert config (0600): TELEGRAM_BOT_TOKEN=... / TELEGRAM_CHAT_ID=...
ALERT_ENV_NAME=.alert.env
BACKUP_STARTED=0
BACKUP_ARCHIVE=
BACKUP_SHA=
BACKUP_ENTRIES=0
BACKUP_ERROR=

PROG=$(basename -- "$0")
SELF=$0
if command -v readlink >/dev/null 2>&1; then
    SELF=$(readlink -f -- "$0" 2>/dev/null || printf '%s' "$0")
fi

APPLY=0
DATA=$DEFAULT_DATA
OUT=$DEFAULT_OUT
KEEP=$DEFAULT_KEEP
ARCHIVE=
TIME=$DEFAULT_TIME
WORKDIR=

status_file() { printf '%s/%s' "$OUT" "$STATUS_FILE_NAME"; }

json_escape() { printf '%s' "$1" | sed 's/\\/\\\\/g; s/"/\\"/g' | tr '\n\r\t' '   '; }

# Last line of defence for the backup timer: a failed run leaves a status file
# (and, when configured, a Telegram alert) instead of only a journal entry.
cleanup() {
    local code=$?
    if [ -n "$WORKDIR" ] && [ -e "$WORKDIR" ]; then
        rm -rf -- "$WORKDIR"
    fi
    if [ "$BACKUP_STARTED" -eq 1 ] && [ "$code" -ne 0 ]; then
        BACKUP_ERROR=${BACKUP_ERROR:-"exit $code"}
        write_backup_status fail || true
        maybe_alert "RuneNote Hub backup FAILED on $(hostname) at $(date '+%F %T'): $BACKUP_ERROR" || true
    fi
}

write_backup_status() { # $1 = ok|fail
    local state=$1 file tmp ok=false
    [ "$state" = ok ] && ok=true
    file=$(status_file)
    mkdir -p -- "$OUT" 2>/dev/null || return 1
    tmp="$OUT/.$(basename -- "$STATUS_FILE_NAME").tmp.$$"
    (
        umask 077
        {
            printf '{\n'
            printf '  "time": "%s",\n' "$(date '+%Y-%m-%dT%H:%M:%S%z')"
            printf '  "host": "%s",\n' "$(hostname)"
            printf '  "ok": %s,\n' "$ok"
            printf '  "archive": "%s",\n' "$(json_escape "$BACKUP_ARCHIVE")"
            printf '  "sha256": "%s",\n' "$BACKUP_SHA"
            printf '  "entries": %s,\n' "$BACKUP_ENTRIES"
            printf '  "error": "%s"\n' "$(json_escape "$BACKUP_ERROR")"
            printf '}\n'
        } >"$tmp"
    ) && mv -f -- "$tmp" "$file"
}

load_alert_config() {
    ALERT_TOKEN=${RUNENOTE_ALERT_TELEGRAM_TOKEN:-}
    ALERT_CHAT=${RUNENOTE_ALERT_TELEGRAM_CHAT:-}
    local f="$OUT/$ALERT_ENV_NAME"
    if [ -f "$f" ]; then
        # shellcheck disable=SC1090
        . "$f"
        ALERT_TOKEN=${ALERT_TOKEN:-${TELEGRAM_BOT_TOKEN:-}}
        ALERT_CHAT=${ALERT_CHAT:-${TELEGRAM_CHAT_ID:-}}
    fi
}

maybe_alert() { # $1 = message; never prints the token
    local msg=$1
    load_alert_config
    if [ -z "${ALERT_TOKEN:-}" ] || [ -z "${ALERT_CHAT:-}" ]; then
        info "alert: not configured (set RUNENOTE_ALERT_TELEGRAM_TOKEN/CHAT or $OUT/$ALERT_ENV_NAME)"
        return 0
    fi
    if ! command -v curl >/dev/null 2>&1; then
        warn "alert: curl not found"
        return 0
    fi
    if curl -fsS --max-time 10 -o /dev/null 2>/dev/null \
        --data-urlencode "chat_id=$ALERT_CHAT" \
        --data-urlencode "text=$msg" \
        "https://api.telegram.org/bot$ALERT_TOKEN/sendMessage"; then
        info "alert: sent"
    else
        warn "alert: Telegram send failed"
    fi
}

trap cleanup EXIT

info() { printf '%s\n' "$*"; }
warn() { printf '%s: warning: %s\n' "$PROG" "$*" >&2; }
die() {
    printf '%s: error: %s\n' "$PROG" "$*" >&2
    if [ "${BACKUP_STARTED:-0}" -eq 1 ]; then BACKUP_ERROR=$*; fi
    exit 1
}

need_value() {
    [ "${2:-0}" -ge 2 ] || die "option $1 needs a value"
}

is_uint() {
    case ${1:-} in
        '' | *[!0-9]*) return 1 ;;
    esac
    [ "$1" -gt 0 ]
}

# Absolute, normalized form when realpath exists; the raw path otherwise.
norm_path() {
    if command -v realpath >/dev/null 2>&1; then
        realpath -m -- "$1"
    else
        printf '%s\n' "$1"
    fi
}

strip_trailing_slash() {
    local p=$1
    while [ "${#p}" -gt 1 ] && [ "${p%/}" != "$p" ]; do
        p=${p%/}
    done
    printf '%s\n' "$p"
}

usage() {
    cat <<'EOF'
Usage:
  hub-backup.sh backup --data DIR [--out DIR] [--keep N] [--apply]
  hub-backup.sh restore --archive FILE --data DIR [--apply]
  hub-backup.sh install-timer [--time HH:MM] [--data DIR] [--out DIR] [--keep N] [--apply]
  hub-backup.sh status [--out DIR]

Back up, restore or schedule backups of a RuneNote sync hub data directory.
Without --apply every subcommand only prints what it would do.

Every applied backup writes OUT/.hub-backup-status.json (time, ok, archive,
sha256, entries, error). A failed backup keeps its non-zero exit and also
sends an optional Telegram alert when OUT/.alert.env (0600) defines
TELEGRAM_BOT_TOKEN and TELEGRAM_CHAT_ID, or when
RUNENOTE_ALERT_TELEGRAM_TOKEN / RUNENOTE_ALERT_TELEGRAM_CHAT are set.
`status` prints that file and exits non-zero when the last run failed.

Defaults:
  --data /vol2/1000/runenote-hub/hub
  --out  /vol2/1000/runenote-hub-backups
  --keep 14
  --time 03:20

backup:
  Snapshot DIR with cp -a (dropping atomic-write temp files), write
  OUT/runenote-hub-YYYYMMDD-HHMMSS.tar.gz, verify it with tar -tzf and keep
  only the newest N archives.

restore:
  Verify the archive, reject absolute and '..' entries, then (with --apply)
  extract it next to DIR, move the current DIR to DIR.bak-YYYYMMDD-HHMMSS and
  atomically put the restored tree in place. DIR is untouched on failure.

install-timer:
  Install this script as DATA/bin/hub-backup.sh plus a systemd user timer that
  runs a backup every day at --time.
EOF
}

# ---------------------------------------------------------------------------
# backup
# ---------------------------------------------------------------------------

# Newest first: mtime descending, name ascending for archives from one second.
list_backups() {
    local f
    for f in "$OUT"/runenote-hub-*.tar.gz; do
        [ -f "$f" ] || continue
        printf '%s\t%s\n' "$(stat -c %Y -- "$f" 2>/dev/null || stat -f %m -- "$f")" "$f"
    done | sort -t $'\t' -k1,1nr -k2,2 | cut -f2-
}

unique_archive_name() { # $1 = timestamp
    local name="$OUT/runenote-hub-$1.tar.gz" n=1
    while [ -e "$name" ]; do
        name="$OUT/runenote-hub-$1-$n.tar.gz"
        n=$((n + 1))
    done
    printf '%s\n' "$name"
}

retention_plan() { # $1 = dry|apply, $2 = planned archive (dry-run only)
    local mode=$1 planned=${2:-}
    local -a all=()
    mapfile -t all < <(list_backups)
    if [ -n "$planned" ]; then
        if [ "${#all[@]}" -gt 0 ]; then
            all=("$planned" "${all[@]}")
        else
            all=("$planned")
        fi
    fi

    local total=${#all[@]} kept=0 removed=0 i=0 f
    info "retention (keep $KEEP, $total archive(s)):"
    for f in ${all[@]+"${all[@]}"}; do
        if [ "$i" -lt "$KEEP" ]; then
            kept=$((kept + 1))
            info "  keep: $f"
        elif [ "$mode" = apply ]; then
            if rm -f -- "$f"; then
                removed=$((removed + 1))
                info "  removed: $f"
            else
                warn "could not remove old backup: $f"
            fi
        else
            info "  would remove: $f"
        fi
        i=$((i + 1))
    done
    info "kept $kept archive(s)"
}

cmd_backup() {
    while [ $# -gt 0 ]; do
        case $1 in
            --data) need_value "$1" $#; DATA=$2; shift 2 ;;
            --out) need_value "$1" $#; OUT=$2; shift 2 ;;
            --keep) need_value "$1" $#; KEEP=$2; shift 2 ;;
            --apply) APPLY=1; shift ;;
            -h | --help) usage; exit 0 ;;
            *) die "backup: unknown argument: $1" ;;
        esac
    done

    DATA=$(strip_trailing_slash "$DATA")
    OUT=$(strip_trailing_slash "$OUT")
    [ -d "$DATA" ] || die "data directory not found: $DATA"
    is_uint "$KEEP" || die "--keep must be a positive integer (got: $KEEP)"
    case "$(norm_path "$OUT")/" in
        "$(norm_path "$DATA")"/*) die "--out must not be inside --data: $OUT" ;;
    esac
    if [ ! -f "$DATA/.runenote/state.json" ]; then
        warn "$DATA/.runenote/state.json not found; is this really a hub data directory?"
    fi

    local ts planned
    ts=$(date +%Y%m%d-%H%M%S)
    planned=$(unique_archive_name "$ts")

    if [ "$APPLY" -eq 0 ]; then
        info "== backup (dry-run) =="
        info "data:    $DATA"
        info "out:     $OUT"
        info "archive: $planned (would be created)"
        info "steps:"
        info "  1. cp -a $DATA to a temp snapshot, dropping atomic-write temp files"
        info "  2. tar -czf $planned from the snapshot"
        info "  3. verify it with tar -tzf"
        info "  4. keep the newest $KEEP archive(s) and remove older ones"
        retention_plan dry "$planned"
        info "No changes made; re-run with --apply."
        return 0
    fi

    BACKUP_STARTED=1
    mkdir -p -- "$OUT"
    local snap
    snap=$(mktemp -d "${TMPDIR:-/tmp}/runenote-hub-backup.XXXXXX")
    WORKDIR=$snap
    case "$(norm_path "$snap")/" in
        "$(norm_path "$DATA")"/*) die "TMPDIR is inside --data; set TMPDIR elsewhere" ;;
    esac

    # Snapshot first so tar never reads a file the hub is writing right now.
    if ! cp -a -- "$DATA/." "$snap/"; then
        warn "some files changed while snapshotting; retrying once"
        rm -rf -- "$snap"
        mkdir -p -- "$snap"
        cp -a -- "$DATA/." "$snap/"
    fi
    # Drop abandoned atomic-write temp files (see vault::is_atomic_tmp_name).
    find "$snap" -type f \( -name '.runenote-tmp-*' -o -name '.*.tmp-*' \) -delete

    local archive tmp_archive entries bytes human
    archive=$planned
    tmp_archive="$OUT/.$(basename -- "$archive").part.$$"
    if ! (umask 077; tar -czf "$tmp_archive" -C "$snap" .); then
        rm -f -- "$tmp_archive"
        die "tar failed; no backup written"
    fi
    if ! tar -tzf "$tmp_archive" >/dev/null 2>&1; then
        rm -f -- "$tmp_archive"
        die "archive verification failed; no backup written"
    fi
    chmod 0600 -- "$tmp_archive"
    mv -- "$tmp_archive" "$archive"

    entries=$(tar -tzf "$archive" | wc -l)
    bytes=$(stat -c %s -- "$archive" 2>/dev/null || stat -f %z -- "$archive")
    human=$(du -h -- "$archive" | cut -f1)
    if command -v sha256sum >/dev/null 2>&1; then
        BACKUP_SHA=$(sha256sum -- "$archive" | cut -d' ' -f1)
    elif command -v shasum >/dev/null 2>&1; then
        BACKUP_SHA=$(shasum -a 256 -- "$archive" | cut -d' ' -f1)
    fi
    BACKUP_ARCHIVE=$archive
    BACKUP_ENTRIES=$entries
    BACKUP_ERROR=
    write_backup_status ok || warn "could not write backup status: $(status_file)"
    info "archive: $archive"
    info "size:    $human ($bytes bytes, $entries entries)"
    info "verified with tar -tzf"
    info "status:  $(status_file)"
    retention_plan apply
}

# ---------------------------------------------------------------------------
# status
# ---------------------------------------------------------------------------

cmd_status() {
    while [ $# -gt 0 ]; do
        case $1 in
            --out) need_value "$1" $#; OUT=$2; shift 2 ;;
            -h | --help) usage; exit 0 ;;
            *) die "status: unknown argument: $1" ;;
        esac
    done
    OUT=$(strip_trailing_slash "$OUT")
    local file
    file=$(status_file)
    if [ ! -f "$file" ]; then
        info "no backup status yet: $file"
        return 0
    fi
    cat -- "$file"
    grep -q '"ok": true' "$file"
}

# ---------------------------------------------------------------------------
# restore
# ---------------------------------------------------------------------------

cmd_restore() {
    while [ $# -gt 0 ]; do
        case $1 in
            --archive) need_value "$1" $#; ARCHIVE=$2; shift 2 ;;
            --data) need_value "$1" $#; DATA=$2; shift 2 ;;
            --apply) APPLY=1; shift ;;
            -h | --help) usage; exit 0 ;;
            *) die "restore: unknown argument: $1" ;;
        esac
    done

    DATA=$(strip_trailing_slash "$DATA")
    [ -n "$ARCHIVE" ] || die "restore: --archive is required"
    [ -f "$ARCHIVE" ] || die "archive not found: $ARCHIVE"
    tar -tzf "$ARCHIVE" >/dev/null 2>&1 || die "not a valid tar.gz archive: $ARCHIVE"

    local -a entries=()
    mapfile -t entries < <(tar -tzf "$ARCHIVE")
    [ "${#entries[@]}" -gt 0 ] || die "archive is empty: $ARCHIVE"

    local entry
    for entry in "${entries[@]}"; do
        case $entry in
            /*) die "refusing archive entry with absolute path: $entry" ;;
        esac
        case "/$entry/" in
            */../*) die "refusing archive entry with '..' component: $entry" ;;
        esac
    done

    local ts bak n
    ts=$(date +%Y%m%d-%H%M%S)
    bak="$DATA.bak-$ts"
    n=1
    while [ -e "$bak" ]; do
        bak="$DATA.bak-$ts-$n"
        n=$((n + 1))
    done

    if [ "$APPLY" -eq 0 ]; then
        info "== restore (dry-run) =="
        info "archive: $ARCHIVE (${#entries[@]} entries, verified)"
        info "data:    $DATA"
        info "steps:"
        if [ -e "$DATA" ]; then
            info "  1. move $DATA to $bak"
        else
            info "  1. no existing $DATA; nothing to move aside"
        fi
        info "  2. extract the archive to a temp dir next to $DATA and verify"
        info "  3. atomically move the extracted tree to $DATA"
        info "Extraction happens first, so $DATA is untouched on failure."
        info "No changes made; re-run with --apply."
        return 0
    fi

    if [ -L "$DATA" ]; then
        die "refusing to replace a symlink: $DATA"
    fi
    if [ -e "$DATA" ] && [ ! -d "$DATA" ]; then
        die "existing data path is not a directory: $DATA"
    fi

    local parent tmp
    parent=$(dirname -- "$DATA")
    mkdir -p -- "$parent"
    tmp=$(mktemp -d "$parent/.runenote-restore.XXXXXX")
    WORKDIR=$tmp
    if ! tar -xzf "$ARCHIVE" -C "$tmp"; then
        die "extraction failed; $DATA was not touched"
    fi

    if [ -e "$DATA" ]; then
        mv -- "$DATA" "$bak" || die "could not move $DATA aside; nothing changed"
    else
        bak=
    fi
    if ! mv -- "$tmp" "$DATA"; then
        if [ -n "$bak" ] && [ -e "$bak" ]; then
            mv -- "$bak" "$DATA" || warn "could not restore $DATA from $bak"
        fi
        die "could not move restored data into place"
    fi
    WORKDIR=
    info "restored: $ARCHIVE to $DATA"
    if [ -n "$bak" ]; then
        info "previous data: $bak"
    fi
}

# ---------------------------------------------------------------------------
# install-timer
# ---------------------------------------------------------------------------

cmd_install_timer() {
    while [ $# -gt 0 ]; do
        case $1 in
            --time) need_value "$1" $#; TIME=$2; shift 2 ;;
            --data) need_value "$1" $#; DATA=$2; shift 2 ;;
            --out) need_value "$1" $#; OUT=$2; shift 2 ;;
            --keep) need_value "$1" $#; KEEP=$2; shift 2 ;;
            --apply) APPLY=1; shift ;;
            -h | --help) usage; exit 0 ;;
            *) die "install-timer: unknown argument: $1" ;;
        esac
    done

    DATA=$(strip_trailing_slash "$DATA")
    OUT=$(strip_trailing_slash "$OUT")
    is_uint "$KEEP" || die "--keep must be a positive integer (got: $KEEP)"
    case $TIME in
        [0-9]:*) TIME="0$TIME" ;;
    esac
    case $TIME in
        [01][0-9]:[0-5][0-9] | 2[0-3]:[0-5][0-9]) ;;
        *) die "--time must be HH:MM between 00:00 and 23:59 (got: $TIME)" ;;
    esac

    local unit_dir="$HOME/.config/systemd/user"
    local service="$unit_dir/runenote-hub-backup.service"
    local timer="$unit_dir/runenote-hub-backup.timer"
    local installed="$DATA/bin/hub-backup.sh"
    local exec_start="$installed backup --data $DATA --out $OUT --keep $KEEP --apply"
    local service_body timer_body

    service_body=$(cat <<EOF
[Unit]
Description=RuneNote Hub backup

[Service]
Type=oneshot
ExecStart=$exec_start
EOF
    )
    timer_body=$(cat <<EOF
[Unit]
Description=Daily RuneNote Hub backup

[Timer]
OnCalendar=*-*-* $TIME:00
Persistent=true

[Install]
WantedBy=timers.target
EOF
    )

    if [ "$APPLY" -eq 0 ]; then
        info "== install-timer (dry-run) =="
        info "script:  $installed (would be installed with mode 0755)"
        info "service: $service"
        info "--- service ---"
        printf '%s\n' "$service_body"
        info "--- timer ---"
        printf '%s\n' "$timer_body"
        info "commands:"
        info "  systemctl --user daemon-reload"
        info "  systemctl --user enable --now runenote-hub-backup.timer"
        info "No changes made; re-run with --apply."
        return 0
    fi

    mkdir -p -- "$DATA/bin" "$unit_dir"
    if [ "$(norm_path "$SELF")" != "$(norm_path "$installed")" ]; then
        cp -f -- "$SELF" "$installed"
    fi
    chmod 0755 -- "$installed"
    printf '%s\n' "$service_body" >"$service"
    printf '%s\n' "$timer_body" >"$timer"
    chmod 0644 -- "$service" "$timer"
    info "installed: $installed"
    info "service:   $service"
    info "timer:     $timer"

    if command -v systemctl >/dev/null 2>&1; then
        if ! systemctl --user daemon-reload; then
            warn "systemctl --user daemon-reload failed; enable the timer manually"
        fi
        if ! systemctl --user enable --now runenote-hub-backup.timer; then
            warn "could not enable runenote-hub-backup.timer; do it manually"
        fi
    else
        warn "systemctl not found; enable the timer manually: systemctl --user enable --now runenote-hub-backup.timer"
    fi
}

# ---------------------------------------------------------------------------

case ${1:-} in
    backup) shift; cmd_backup "$@" ;;
    restore) shift; cmd_restore "$@" ;;
    install-timer) shift; cmd_install_timer "$@" ;;
    status) shift; cmd_status "$@" ;;
    -h | --help | help) usage ;;
    '') usage >&2; exit 2 ;;
    *) die "unknown subcommand: $1" ;;
esac
