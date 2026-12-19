#!/usr/bin/env bash
# hub-restore-drill.sh — RuneNote Hub 恢复演练（在 fnos-02 上执行）
#
# 取最新备份（--archive 指定，或 /vol2/1000/runenote-hub-backups 下最新），
# 用 hub-backup.sh restore 到 /vol2/1000/runenote-restore-drill-<ts>/hub，
# 与线上 /vol2/1000/runenote-hub/hub 逐文件 sha256 对比；完全一致后用
# prod binary `runenote serve --bind 127.0.0.1:<临时端口> --data <restored>
# --token-file <临时token>` 起临时 Hub，curl /health 检查 notes/seq/version
# 并与线上 /health 输出对比；最后杀掉临时进程并删除临时目录。
#
# 默认 dry-run：只打印计划，不改动线上 8787/数据；--apply 才执行演练。
# 可在 fnos-02 本地运行（--local），或从 omarchy 经 ssh 执行（--host fnos-02，默认）。
#
#   hub-restore-drill.sh [--host HOST|--local] [--archive PATH] [--backup-dir DIR]
#                        [--data LIVE_DIR] [--binary PATH] [--port N] [--token-file PATH]
#                        [--live-url URL] [--hub-backup-script PATH] [--keep] [--apply]
#
# 失败时非零退出并保留临时目录用于诊断；--keep 在成功后也保留。
set -euo pipefail

PROG=$(basename -- "$0")
SELF=$0
if command -v readlink >/dev/null 2>&1; then
    SELF=$(readlink -f -- "$0" 2>/dev/null || printf '%s' "$0")
fi

DEFAULT_HOST=fnos-02
DEFAULT_BACKUP_DIR=/vol2/1000/runenote-hub-backups
DEFAULT_DATA=/vol2/1000/runenote-hub/hub
DEFAULT_BINARY=/vol2/1000/runenote-hub/bin/runenote
DEFAULT_PORT=18787
DEFAULT_LIVE_URL=http://10.126.126.9:8787/health
DEFAULT_DRILL_DIR_BASE=/vol2/1000

APPLY=0
DRILL_HOST=$DEFAULT_HOST
DRILL_LOCAL=0
ARCHIVE=
BACKUP_DIR=$DEFAULT_BACKUP_DIR
DATA=$DEFAULT_DATA
BINARY=$DEFAULT_BINARY
PORT=$DEFAULT_PORT
TOKEN_FILE=
LIVE_URL=$DEFAULT_LIVE_URL
HUB_BACKUP_SCRIPT=
DRILL_DIR_BASE=$DEFAULT_DRILL_DIR_BASE
KEEP=0

DRILL_DIR=
HUB_PID=
DRILL_STATE=start

info() { printf '%s\n' "$*"; }
warn() { printf '%s: warning: %s\n' "$PROG" "$*" >&2; }
die() { printf '%s: error: %s\n' "$PROG" "$*" >&2; exit 1; }

need_value() {
    [ "${2:-0}" -ge 2 ] || die "option $1 needs a value"
}

is_port() {
    case ${1:-} in
        '' | *[!0-9]*) return 1 ;;
    esac
    local n=$((10#$1))
    [ "$n" -ge 1 ] && [ "$n" -le 65535 ]
}

strip_trailing_slash() {
    local p=$1
    while [ "${#p}" -gt 1 ] && [ "${p%/}" != "$p" ]; do
        p=${p%/}
    done
    printf '%s\n' "$p"
}

cleanup() {
    # 杀掉临时 Hub（若还在运行）
    if [ -n "${HUB_PID:-}" ]; then
        kill -TERM -- "$HUB_PID" 2>/dev/null || true
        wait "$HUB_PID" 2>/dev/null || true
        HUB_PID=
    fi
    case "$DRILL_STATE" in
        success)
            if [ "$KEEP" -eq 0 ] && [ -n "$DRILL_DIR" ] && [ -e "$DRILL_DIR" ]; then
                rm -rf -- "$DRILL_DIR"
            elif [ -n "$DRILL_DIR" ]; then
                info "保留演练目录: $DRILL_DIR"
            fi
            ;;
        *)
            if [ -n "$DRILL_DIR" ] && [ -e "$DRILL_DIR" ]; then
                warn "演练未成功，保留诊断目录: $DRILL_DIR"
            fi
            ;;
    esac
}
trap cleanup EXIT

usage() {
    cat <<EOF
Usage:
  $PROG [--host HOST|--local] [--archive PATH] [--backup-dir DIR]
        [--data LIVE_DIR] [--binary PATH] [--port N] [--token-file PATH]
        [--live-url URL] [--hub-backup-script PATH] [--keep] [--apply]
  $PROG -h | --help

RuneNote Hub 恢复演练：最新备份 -> hub-backup.sh restore 到临时目录 ->
  全文件 sha256 与线上对比 -> 临时端口启 Hub -> curl /health -> 清理。

Defaults:
  --host             fnos-02   (本机运行时用 --local)
  --backup-dir       /vol2/1000/runenote-hub-backups
  --data             /vol2/1000/runenote-hub/hub
  --binary           /vol2/1000/runenote-hub/bin/runenote
  --port             18787     (临时 Hub，绝不碰线上 8787)
  --live-url         http://10.126.126.9:8787/health   (只读对比)
  --hub-backup-script hub-backup.sh (PATH，或 /vol2/1000/runenote-hub/bin/hub-backup.sh)
  --drill-dir        /vol2/1000   (演练目录的父目录，默认 /vol2/1000)

Without --apply everything is read-only and no directory is created.
EOF
}

# ---------------------------------------------------------------------------
# parse
# ---------------------------------------------------------------------------

parse_args() {
    while [ $# -gt 0 ]; do
        case $1 in
            --host) need_value "$1" $#; DRILL_HOST=$2; shift 2 ;;
            --local) DRILL_LOCAL=1; shift ;;
            --archive) need_value "$1" $#; ARCHIVE=$2; shift 2 ;;
            --backup-dir) need_value "$1" $#; BACKUP_DIR=$2; shift 2 ;;
            --data) need_value "$1" $#; DATA=$2; shift 2 ;;
            --binary) need_value "$1" $#; BINARY=$2; shift 2 ;;
            --port) need_value "$1" $#; PORT=$2; shift 2 ;;
            --token-file) need_value "$1" $#; TOKEN_FILE=$2; shift 2 ;;
            --live-url) need_value "$1" $#; LIVE_URL=$2; shift 2 ;;
            --hub-backup-script) need_value "$1" $#; HUB_BACKUP_SCRIPT=$2; shift 2 ;;
            --drill-dir) need_value "$1" $#; DRILL_DIR_BASE=$2; shift 2 ;;
            --keep) KEEP=1; shift ;;
            --apply) APPLY=1; shift ;;
            -h | --help) usage; exit 0 ;;
            *) die "unknown argument: $1" ;;
        esac
    done

    BACKUP_DIR=$(strip_trailing_slash "$BACKUP_DIR")
    DATA=$(strip_trailing_slash "$DATA")
    is_port "$PORT" || die "--port must be 1-65535 (got: $PORT)"
    case $LIVE_URL in http://* | https://*) ;; *) die "--live-url must be http(s) URL (got: $LIVE_URL)" ;; esac
}

# ---------------------------------------------------------------------------
# 如不在目标主机上，经 ssh 重新执行自身（只读参数透传）
# ---------------------------------------------------------------------------

maybe_remote_exec() {
    if [ -n "${RUNENOTE_DRILL_INNER:-}" ]; then
        export RUNENOTE_DRILL_INNER=1
        return 0
    fi
    local local_host
    local_host=$(hostname 2>/dev/null || printf '%s' "$DRILL_HOST")
    if [ "$DRILL_LOCAL" -eq 1 ] || [ "$local_host" = "$DRILL_HOST" ] \
        || [ "$DRILL_HOST" = localhost ] || [ "$DRILL_HOST" = 127.0.0.1 ]; then
        export RUNENOTE_DRILL_INNER=1
        return 0
    fi

    local quoted=() a
    for a in "$@"; do
        quoted+=("$(printf '%q' "$a")")
    done
    # 把脚本本体经 stdin 送入远端 bash（远端无需预先存副本）
    export RUNENOTE_DRILL_INNER=1
    exec ssh -o BatchMode=yes -o ConnectTimeout=10 "$DRILL_HOST" \
        "RUNENOTE_DRILL_INNER=1 bash -s -- ${quoted[*]+${quoted[*]}}" < "$SELF"
}

# ---------------------------------------------------------------------------
# drill（在目标主机上运行）
# ---------------------------------------------------------------------------

cmd_drill() {
    [ -d "$DATA" ] || die "live data directory not found: $DATA"

    # 定位 hub-backup.sh
    if [ -z "$HUB_BACKUP_SCRIPT" ]; then
        if command -v hub-backup.sh >/dev/null 2>&1; then
            HUB_BACKUP_SCRIPT=$(command -v hub-backup.sh)
        elif [ -x /vol2/1000/runenote-hub/hub/bin/hub-backup.sh ]; then
            HUB_BACKUP_SCRIPT=/vol2/1000/runenote-hub/hub/bin/hub-backup.sh
        elif [ -x /vol2/1000/runenote-hub/bin/hub-backup.sh ]; then
            HUB_BACKUP_SCRIPT=/vol2/1000/runenote-hub/bin/hub-backup.sh
        fi
    fi
    [ -n "$HUB_BACKUP_SCRIPT" ] && [ -f "$HUB_BACKUP_SCRIPT" ] || die "未找到 hub-backup.sh：请用 --hub-backup-script 指定，或把它放在 PATH / /vol2/1000/runenote-hub/bin/hub-backup.sh"

    # 定位归档
    if [ -z "$ARCHIVE" ]; then
        ARCHIVE=$(find "$BACKUP_DIR" -maxdepth 1 -name 'runenote-hub-*.tar.gz' -type f -printf '%T@ %p\n' 2>/dev/null | sort -rn | head -n 1 | cut -d' ' -f2-) || true
        [ -n "$ARCHIVE" ] || die "未在 $BACKUP_DIR 找到 runenote-hub-*.tar.gz"
    fi
    [ -f "$ARCHIVE" ] || die "archive not found: $ARCHIVE"

    DRILL_DIR=$DRILL_DIR_BASE/runenote-restore-drill-$(date +%Y%m%d-%H%M%S)-$$

    info "== hub-restore-drill =="
    info "host:         ${DRILL_HOST:-local}"
    info "archive:      $ARCHIVE"
    info "live data:    $DATA"
    info "binary:       $BINARY"
    info "drill dir:    $DRILL_DIR"
    info "temp port:    $PORT"
    info "live url:     $LIVE_URL"
    info "apply:        $APPLY"
    info "steps:"
    info "  1. hub-backup.sh restore --archive $ARCHIVE --data $DRILL_DIR/hub --apply"
    info "  2. 逐文件 sha256 对比 $DATA 与 $DRILL_DIR/hub"
    info "  3. $BINARY serve --bind 127.0.0.1:$PORT --data <restored> --token-file <temp>"
    info "  4. curl http://127.0.0.1:$PORT/health  vs  $LIVE_URL"
    info "  5. kill 临时 Hub；${KEEP:-0} 等于 1 时保留 $DRILL_DIR，否则删除"

    if [ "$APPLY" -eq 0 ]; then
        info "No changes made; re-run with --apply."
        return 0
    fi

    # ---------- apply ----------
    command -v curl >/dev/null 2>&1 || die "curl not found; needed for /health checks"
    [ -x "$BINARY" ] || die "prod binary not found or not executable: $BINARY"

    # 临时 token（只读，不打印）
    if [ -z "$TOKEN_FILE" ]; then
        TOKEN_FILE=$DRILL_DIR/hub.token
        mkdir -p -- "$DRILL_DIR"
        if command -v openssl >/dev/null 2>&1; then
            (umask 077; openssl rand -hex 32 >"$TOKEN_FILE")
        else
            head -c 32 /dev/urandom | base64 >"$TOKEN_FILE"
        fi
        chmod 0600 -- "$TOKEN_FILE"
    else
        mkdir -p -- "$DRILL_DIR"
        [ -f "$TOKEN_FILE" ] || die "--token-file not found: $TOKEN_FILE"
    fi

    # 1. restore 到临时目录
    info "restore $ARCHIVE -> $DRILL_DIR/hub"
    "$HUB_BACKUP_SCRIPT" restore --archive "$ARCHIVE" --data "$DRILL_DIR/hub" --apply >/dev/null
    [ -d "$DRILL_DIR/hub" ] || die "restore did not produce $DRILL_DIR/hub"

    # 2. 逐文件 sha256 对比
    hash_tree() {
        local dir=$1
        ( cd "$dir" && find . -type f -print0 | sort -z | xargs -0 -r sha256sum )
    }
    info "比对 sha256：线上 $DATA  vs  恢复 $DRILL_DIR/hub"
    if ! diff -u \
        <(hash_tree "$DATA") \
        <(hash_tree "$DRILL_DIR/hub") >"$DRILL_DIR/sha-diff.log" 2>&1; then
        die "逐文件 sha256 对比失败，详见 $DRILL_DIR/sha-diff.log"
    fi
    local file_count
    file_count=$(find "$DATA" -type f | wc -l)
    info "sha256 完全一致：$file_count 个文件"

    # 3. 启临时 Hub（只绑 127.0.0.1，不碰线上 8787）
    info "start temp Hub on 127.0.0.1:$PORT (pid log: $DRILL_DIR/hub.out)"
    "$BINARY" serve --bind "127.0.0.1:$PORT" --data "$DRILL_DIR/hub" \
        --token-file "$TOKEN_FILE" >"$DRILL_DIR/hub.out" 2>&1 &
    HUB_PID=$!

    local i=0 tmp_health=
    while [ "$i" -lt 30 ]; do
        i=$((i + 1))
        if tmp_health=$(curl -fsS --max-time 2 "http://127.0.0.1:$PORT/health" 2>/dev/null) && [ -n "$tmp_health" ]; then
            break
        fi
        sleep 0.5
    done
    [ -n "${tmp_health:-}" ] || die "临时 Hub /health 不可达（127.0.0.1:$PORT），详见 $DRILL_DIR/hub.out"
    printf '%s\n' "$tmp_health" >"$DRILL_DIR/temp-health.json"

    case "$tmp_health" in
        *'"ok":true'*) ;;
        *) die "临时 Hub /health 非 ok:true：$tmp_health" ;;
    esac

    # 4. 线上 /health 只读对比（不改动线上数据）
    local live_health='' t_notes='' t_seq='' t_ver='' l_notes='' l_seq='' l_ver=''
    t_notes=$(json_field "$tmp_health" notes)
    t_seq=$(json_field "$tmp_health" seq)
    t_ver=$(json_field "$tmp_health" version)
    if live_health=$(curl -fsS --max-time 3 "$LIVE_URL" 2>/dev/null) && [ -n "$live_health" ]; then
        printf '%s\n' "$live_health" >"$DRILL_DIR/live-health.json"
        l_notes=$(json_field "$live_health" notes)
        l_seq=$(json_field "$live_health" seq)
        l_ver=$(json_field "$live_health" version)
    else
        warn "线上 /health 不可达：$LIVE_URL（跳过对比，不影响恢复结论）"
    fi

    info "健康检查对比（恢复后 临时端口  vs  线上 $LIVE_URL）："
    printf '  %-8s %-22s %s\n' 字段 恢复后 线上
    printf '  %-8s %-22s %s\n' notes "${t_notes:-<缺失>}" "${l_notes:-<不可达>}"
    printf '  %-8s %-22s %s\n' seq "${t_seq:-<缺失>}" "${l_seq:-<不可达>}"
    printf '  %-8s %-22s %s\n' version "${t_ver:-<缺失>}" "${l_ver:-<不可达>}"

    if [ -n "${l_notes:-}" ] && [ "$t_notes" != "$l_notes" ]; then
        warn "notes 与线上不一致（线上可能已在演练期间写入，以 sha256 对比为准）"
    fi
    if [ -n "${l_ver:-}" ] && [ -n "$t_ver" ] && [ "$t_ver" != "$l_ver" ]; then
        warn "version 与线上不一致：$t_ver vs $l_ver"
    fi
    [ -n "$t_ver" ] || die "临时 /health 缺少 version 字段"

    # 5. 清理
        kill -TERM -- "$HUB_PID" 2>/dev/null || true
        wait "$HUB_PID" 2>/dev/null || true
        HUB_PID=
    info "temp Hub stopped"

    DRILL_STATE=success
    info "恢复演练通过：$ARCHIVE -> sha256 一致 -> /health ok (notes=$t_notes seq=$t_seq version=$t_ver)"
}

json_field() {
    # $1 = json 字符串 $2 = 键名；打印首个匹配值（无则空）
    printf '%s\n' "$1" | sed -n 's/.*"'"$2"'":[[:space:]]*\([^,}]*\).*/\1/p' | head -n 1
}

# ---------------------------------------------------------------------------

parse_args "$@"
maybe_remote_exec "$@"
cmd_drill
