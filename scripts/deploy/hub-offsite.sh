#!/usr/bin/env bash
# hub-offsite.sh — RuneNote Hub 异地备份到 R2
#
# 从 fnos-02 取最新 /vol2/1000/runenote-hub-backups/runenote-hub-*.tar.gz，
# scp 到本地临时目录，tar -tzf 校验；用 wrangler 上传到 R2 bucket notes-backup
# 前缀 runenote-hub/；上传后 wrangler r2 object get 回读并用 sha256 比对。
#
# 默认 dry-run：只打印计划并找出最新文件，不 scp、不上传、不写定时器。
# --apply 才真正传输。CF 凭据仅从 ~/.config/alma/secrets/cf-ops.env 读取（set -a 进环境），
# 不写入仓库、不打印日志。
#
#   hub-offsite.sh [--ssh-host HOST] [--backup-dir DIR] [--latest-file FILE]
#                  [--bucket BUCKET] [--prefix PREFIX] [--keep-local N]
#                  [--wrangler CMD] [--cf-env FILE] [--temp-dir DIR] [--apply]
#   hub-offsite.sh install-timer [--time HH:MM] [--workdir DIR] [--apply]
#   hub-offsite.sh -h | --help
#
# --latest-file：指定已下载到本地的归档，跳过 ssh/scp（测试或离线用）。
set -euo pipefail

PROG=$(basename -- "$0")
SELF=$0
if command -v readlink >/dev/null 2>&1; then
    SELF=$(readlink -f -- "$0" 2>/dev/null || printf '%s' "$0")
fi

DEFAULT_SSH_HOST=fnos-02
DEFAULT_BACKUP_DIR=/vol2/1000/runenote-hub-backups
DEFAULT_BUCKET=notes-backup
DEFAULT_PREFIX=runenote-hub/
DEFAULT_KEEP_LOCAL=0
DEFAULT_TIMER=03:40
CF_ENV_DEFAULT=$HOME/.config/alma/secrets/cf-ops.env

APPLY=0
SSH_HOST=$DEFAULT_SSH_HOST
BACKUP_DIR=$DEFAULT_BACKUP_DIR
LATEST_FILE=
BUCKET=$DEFAULT_BUCKET
PREFIX=$DEFAULT_PREFIX
KEEP_LOCAL=$DEFAULT_KEEP_LOCAL
WRANGLER=wrangler
CF_ENV=$CF_ENV_DEFAULT
TEMP_DIR=
TEMP_DIR_AUTO=0
TIMER=$DEFAULT_TIMER
WORKDIR=

OFFSITE_LATEST=
OFFSITE_OK=0

info() { printf '%s\n' "$*"; }
warn() { printf '%s: warning: %s\n' "$PROG" "$*" >&2; }
die() { printf '%s: error: %s\n' "$PROG" "$*" >&2; exit 1; }

need_value() {
    [ "${2:-0}" -ge 2 ] || die "option $1 needs a value"
}

is_uint() {
    case ${1:-} in
        '' | *[!0-9]*) return 1 ;;
    esac
    [ "$1" -ge 0 ]
}

strip_trailing_slash() {
    local p=$1
    while [ "${#p}" -gt 1 ] && [ "${p%/}" != "$p" ]; do
        p=${p%/}
    done
    printf '%s\n' "$p"
}

cleanup() {
    if [ "$TEMP_DIR_AUTO" -eq 1 ] && [ -n "$TEMP_DIR" ] && [ -e "$TEMP_DIR" ]; then
        if [ "$OFFSITE_OK" -eq 1 ]; then
            rm -rf -- "$TEMP_DIR"
        else
            warn "离线异地备份失败，保留临时目录用于诊断：$TEMP_DIR"
        fi
    fi
}
trap cleanup EXIT

usage() {
    cat <<EOF
Usage:
  $PROG [--ssh-host HOST] [--backup-dir DIR] [--latest-file FILE]
        [--bucket BUCKET] [--prefix PREFIX] [--keep-local N]
        [--wrangler CMD] [--cf-env FILE] [--temp-dir DIR] [--apply]
  $PROG install-timer [--time HH:MM] [--workdir DIR] [--apply]
  $PROG -h | --help

Copy the newest RuneNote Hub backup from fnos-02 to R2 notes-backup/runenote-hub/
and verify it by reading it back (wrangler r2 object get) and comparing sha256.

Defaults:
  --ssh-host   fnos-02
  --backup-dir /vol2/1000/runenote-hub-backups
  --bucket     notes-backup
  --prefix     runenote-hub/
  --keep-local 0
  --cf-env     ~/.config/alma/secrets/cf-ops.env
  --time       03:40   (install-timer)

Without --apply every action only prints what it would do. CF credentials are
read from --cf-env into the environment only; they are never printed and never
enter the repository.
EOF
}

# ---------------------------------------------------------------------------
# locate latest backup (read-only on the NAS)
# ---------------------------------------------------------------------------

locate_latest() {
    if [ -n "$LATEST_FILE" ]; then
        OFFSITE_LATEST=$LATEST_FILE
        [ -f "$OFFSITE_LATEST" ] || die "--latest-file 不存在: $OFFSITE_LATEST"
        return 0
    fi
    local out rc=0
    out=$(ssh -o BatchMode=yes -o ConnectTimeout=10 "$SSH_HOST" \
        "ls -t -- '$BACKUP_DIR'/runenote-hub-*.tar.gz 2>/dev/null | head -n 1" 2>/dev/null) || rc=$?
    OFFSITE_LATEST=${out%$'\r'}
    if [ "$APPLY" -eq 1 ]; then
        [ -n "$OFFSITE_LATEST" ] || die "无法从 $SSH_HOST:$BACKUP_DIR 取得最新备份（ssh rc=$rc）"
        case $OFFSITE_LATEST in
            /*) ;;
            *) die "ssh 返回非绝对路径: $OFFSITE_LATEST" ;;
        esac
    elif [ -z "$OFFSITE_LATEST" ]; then
        warn "无法连 $SSH_HOST 或目录为空；dry-run 仅打印计划"
    fi
}

# ---------------------------------------------------------------------------
# offsite run
# ---------------------------------------------------------------------------

cmd_offsite() {
    while [ $# -gt 0 ]; do
        case $1 in
            --ssh-host) need_value "$1" $#; SSH_HOST=$2; shift 2 ;;
            --backup-dir) need_value "$1" $#; BACKUP_DIR=$2; shift 2 ;;
            --latest-file) need_value "$1" $#; LATEST_FILE=$2; shift 2 ;;
            --bucket) need_value "$1" $#; BUCKET=$2; shift 2 ;;
            --prefix) need_value "$1" $#; PREFIX=$2; shift 2 ;;
            --keep-local) need_value "$1" $#; KEEP_LOCAL=$2; shift 2 ;;
            --wrangler) need_value "$1" $#; WRANGLER=$2; shift 2 ;;
            --cf-env) need_value "$1" $#; CF_ENV=$2; shift 2 ;;
            --temp-dir) need_value "$1" $#; TEMP_DIR=$2; shift 2 ;;
            --apply) APPLY=1; shift ;;
            -h | --help) usage; exit 0 ;;
            *) die "unknown argument: $1" ;;
        esac
    done

    BACKUP_DIR=$(strip_trailing_slash "$BACKUP_DIR")
    PREFIX=$(strip_trailing_slash "$PREFIX")/
    case $PREFIX in
        *..* | *[[:space:]]*) die "--prefix 不得含 '..' 或空白: $PREFIX" ;;
    esac
    case $BUCKET in
        '' | *[[:space:]]*) die "invalid --bucket: $BUCKET" ;;
    esac
    is_uint "$KEEP_LOCAL" || die "--keep-local must be a non-negative integer (got: $KEEP_LOCAL)"

    if [ -z "$TEMP_DIR" ]; then
        TEMP_DIR=$(mktemp -d "${TMPDIR:-/tmp}/runenote-hub-offsite.XXXXXX")
        TEMP_DIR_AUTO=1
    fi

    locate_latest

    local staged dl KEY local_hash remote_hash
    if [ -n "$LATEST_FILE" ]; then
        # --latest-file：归档已在本地，跳过 ssh/scp（测试或离线用）
        staged=$OFFSITE_LATEST
    else
        staged=$TEMP_DIR/$(basename -- "$OFFSITE_LATEST")
    fi

    if [ "$APPLY" -eq 0 ]; then
        info "== hub-offsite (dry-run) =="
        info "ssh host:   $SSH_HOST"
        info "backup dir: $BACKUP_DIR"
        info "latest:     ${OFFSITE_LATEST:-<未找到/未连 NAS>}"
        info "bucket:     $BUCKET"
        info "prefix:     $PREFIX"
        info "keep-local: $KEEP_LOCAL"
        info "cf-env:     $CF_ENV  (--apply 时仅 sourcing 进环境，内容不打印、不入仓库)"
        info "wrangler:   $WRANGLER"
        info "temp dir:   $TEMP_DIR"
        info "steps:"
        info "  1. ssh $SSH_HOST \"ls -t $BACKUP_DIR/runenote-hub-*.tar.gz | head -1\"   # 最新归档"
        info "  2. scp $SSH_HOST:<latest> $TEMP_DIR/"
        info "  3. tar -tzf <archive>                            # 校验"
        info "  4. wrangler r2 object put $BUCKET/$PREFIX<name> --file <archive> --remote   # 上传 R2"
        info "  5. wrangler r2 object get ... --remote --file <dl>  &&  sha256sum 本地/回读 对比"
        info "No changes made; re-run with --apply."
        OFFSITE_OK=1
        return 0
    fi

    # ---------- apply ----------
    [ -f "$CF_ENV" ] || die "cf-env not found: $CF_ENV"
    command -v "$WRANGLER" >/dev/null 2>&1 || die "wrangler not found: $WRANGLER"
    set -a
    # shellcheck source=/dev/null
    . "$CF_ENV"
    set +a
    [ -n "${CLOUDFLARE_API_TOKEN:-}" ] || die "CLOUDFLARE_API_TOKEN 未在 $CF_ENV 中设置"

    if [ -z "$LATEST_FILE" ]; then
        info "scp $SSH_HOST:$OFFSITE_LATEST -> $staged"
        if ! scp -q -o BatchMode=yes -o ConnectTimeout=30 "$SSH_HOST:$OFFSITE_LATEST" "$staged"; then
            die "scp 失败: $OFFSITE_LATEST"
        fi
        [ -s "$staged" ] || die "scp 后文件为空: $staged"
    fi

    info "tar 校验: $staged"
    tar -tzf "$staged" >/dev/null || die "tar 校验失败: $staged"
    local_hash=$(sha256sum "$staged" | cut -d' ' -f1)
    info "local sha256: $local_hash"

    KEY=$PREFIX$(basename -- "$staged")
    info "wrangler r2 object put r2://$BUCKET/$KEY"
    if ! "$WRANGLER" r2 object put "$BUCKET/$KEY" --file "$staged" --content-type application/gzip --remote; then
        die "wrangler r2 object put 失败: r2://$BUCKET/$KEY"
    fi

    dl=$TEMP_DIR/$(basename -- "$staged").got
    info "wrangler r2 object get r2://$BUCKET/$KEY --remote --file $dl"
    if ! "$WRANGLER" r2 object get "$BUCKET/$KEY" --remote --file "$dl"; then
        die "wrangler r2 object get 失败: r2://$BUCKET/$KEY"
    fi
    [ -s "$dl" ] || die "wrangler get 后文件为空: r2://$BUCKET/$KEY"
    remote_hash=$(sha256sum "$dl" | cut -d' ' -f1)
    info "remote sha256: $remote_hash"

    if [ "$local_hash" != "$remote_hash" ]; then
        die "sha256 不一致: local=$local_hash remote=$remote_hash (r2://$BUCKET/$KEY)"
    fi
    info "sha256 一致: $local_hash  (r2://$BUCKET/$KEY verified)"

    if [ "$KEEP_LOCAL" -gt 0 ]; then
        local KEEP_CACHE=$HOME/.cache/runenote-hub-offsite
        local -a cached=()
        local f i=0
        mkdir -p -- "$KEEP_CACHE"
        cp -f -- "$staged" "$KEEP_CACHE/"
        while IFS= read -r f; do
            [ -n "$f" ] && cached+=("$f")
        done < <(ls -t -- "$KEEP_CACHE"/runenote-hub-*.tar.gz 2>/dev/null || true)
        for f in ${cached[@]+"${cached[@]}"}; do
            i=$((i + 1))
            if [ "$i" -gt "$KEEP_LOCAL" ]; then
                rm -f -- "$f"
                info "keep-local 清理: $f"
            fi
        done
        info "keep-local: $KEEP_CACHE (保留最新 $KEEP_LOCAL 份)"
    fi

    OFFSITE_OK=1
    info "离地异地备份完成: r2://$BUCKET/$KEY"
}

# ---------------------------------------------------------------------------
# install-timer
# ---------------------------------------------------------------------------

cmd_install_timer() {
    while [ $# -gt 0 ]; do
        case $1 in
            --time) need_value "$1" $#; TIMER=$2; shift 2 ;;
            --workdir) need_value "$1" $#; WORKDIR=$2; shift 2 ;;
            --apply) APPLY=1; shift ;;
            -h | --help) usage; exit 0 ;;
            *) die "install-timer: unknown argument: $1" ;;
        esac
    done

    case $TIMER in
        [0-9]:*) TIMER="0$TIMER" ;;
    esac
    case $TIMER in
        [01][0-9]:[0-5][0-9] | 2[0-3]:[0-5][0-9]) ;;
        *) die "--time must be HH:MM between 00:00 and 23:59 (got: $TIMER)" ;;
    esac

    [ -z "$WORKDIR" ] && WORKDIR=$(dirname -- "$SELF")

    local unit_dir=$HOME/.config/systemd/user
    local service=$unit_dir/runenote-hub-offsite.service
    local timer=$unit_dir/runenote-hub-offsite.timer

    local extra=()
    [ "$SSH_HOST" != "$DEFAULT_SSH_HOST" ] && extra+=(--ssh-host "$SSH_HOST")
    [ "$BACKUP_DIR" != "$DEFAULT_BACKUP_DIR" ] && extra+=(--backup-dir "$BACKUP_DIR")
    [ -n "$LATEST_FILE" ] && extra+=(--latest-file "$LATEST_FILE")
    [ "$BUCKET" != "$DEFAULT_BUCKET" ] && extra+=(--bucket "$BUCKET")
    [ "$PREFIX" != "$DEFAULT_PREFIX/" ] && extra+=(--prefix "$PREFIX")
    [ "$KEEP_LOCAL" != "$DEFAULT_KEEP_LOCAL" ] && extra+=(--keep-local "$KEEP_LOCAL")
    [ "$WRANGLER" != wrangler ] && extra+=(--wrangler "$WRANGLER")
    [ "$CF_ENV" != "$CF_ENV_DEFAULT" ] && extra+=(--cf-env "$CF_ENV")
    [ -n "$TEMP_DIR" ] && extra+=(--temp-dir "$TEMP_DIR")

    local exec_start="$SELF --apply ${extra[*]+${extra[*]}}"

    local service_body timer_body
    service_body=$(cat <<EOF
[Unit]
Description=RuneNote Hub offsite R2 backup

[Service]
Type=oneshot
WorkingDirectory=$WORKDIR
ExecStart=$exec_start
EOF
    )
    timer_body=$(cat <<EOF
[Unit]
Description=Daily RuneNote Hub offsite R2 backup

[Timer]
OnCalendar=*-*-* $TIMER:00
Persistent=true

[Install]
WantedBy=timers.target
EOF
    )

    if [ "$APPLY" -eq 0 ]; then
        info "== install-timer (dry-run) =="
        info "unit dir: $unit_dir"
        info "timer:    OnCalendar=*-*-* $TIMER:00, Persistent=true"
        info "service:  $service"
        info "--- service ---"
        printf '%s\n' "$service_body"
        info "--- timer ---"
        printf '%s\n' "$timer_body"
        info "commands:"
        info "  systemctl --user daemon-reload"
        info "  systemctl --user enable --now runenote-hub-offsite.timer"
        info "No changes made; re-run with --apply."
        return 0
    fi

    mkdir -p -- "$unit_dir"
    printf '%s\n' "$service_body" >"$service"
    printf '%s\n' "$timer_body" >"$timer"
    chmod 0644 -- "$service" "$timer"
    info "installed: $service"
    info "installed: $timer"

    if command -v systemctl >/dev/null 2>&1; then
        systemctl --user daemon-reload || warn "systemctl --user daemon-reload failed; enable the timer manually"
        systemctl --user enable --now runenote-hub-offsite.timer || warn "could not enable runenote-hub-offsite.timer; do it manually"
    else
        warn "systemctl not found; enable the timer manually: systemctl --user enable --now runenote-hub-offsite.timer"
    fi
}

# ---------------------------------------------------------------------------

case ${1:-} in
    install-timer) shift; cmd_install_timer "$@" ;;
    -h | --help | help) usage ;;
    *) cmd_offsite "$@" ;;
esac
