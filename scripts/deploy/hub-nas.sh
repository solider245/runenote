#!/usr/bin/env bash
# Install / upgrade / inspect the RuneNote production sync hub on the NAS (fnos-02).
#
# Every install/upgrade is a dry-run unless --apply is given.
#
#   hub-nas.sh install --binary PATH [--version VER] [--port N] [--bind IP]
#                      [--data DIR] [--service NAME] [--apply]
#   hub-nas.sh upgrade ...      same as install
#   hub-nas.sh status [--port N] [--bind IP] [--service NAME]
#
# Defaults:
#   --data    /vol2/1000/runenote-hub     binary DIR/bin/runenote, hub data DIR/hub,
#                                        token DIR/hub.token
#   --port    8787
#   --bind    10.126.126.9
#   --service runenote-hub.service
#
# The hub token is never printed. It is generated once with `openssl rand -hex 32`
# and reused from DIR/hub.token on later upgrades.

set -euo pipefail

DEFAULT_DATA=/vol2/1000/runenote-hub
DEFAULT_PORT=8787
DEFAULT_BIND=10.126.126.9
DEFAULT_SERVICE=runenote-hub.service

PROG=$(basename -- "$0")

APPLY=0
DATA=$DEFAULT_DATA
PORT=$DEFAULT_PORT
BIND=$DEFAULT_BIND
SERVICE=$DEFAULT_SERVICE
BINARY=
VERSION=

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

norm_path() {
    if command -v realpath >/dev/null 2>&1; then
        realpath -m -- "$1"
    else
        printf '%s\n' "$1"
    fi
}

unique_name() { # $1 = base path
    local name=$1 n=1
    while [ -e "$name" ]; do
        name="$1-$n"
        n=$((n + 1))
    done
    printf '%s\n' "$name"
}

usage() {
    cat <<'EOF'
Usage:
  hub-nas.sh install --binary PATH [--version VER] [--port N] [--bind IP]
                     [--data DIR] [--service NAME] [--apply]
  hub-nas.sh upgrade ...      same as install
  hub-nas.sh status [--port N] [--bind IP] [--service NAME]

Install, upgrade or inspect the RuneNote production sync hub on the NAS.
Without --apply, install/upgrade only prints what would be done.

Defaults:
  --data    /vol2/1000/runenote-hub
  --port    8787
  --bind    10.126.126.9
  --service runenote-hub.service

install (alias: upgrade):
  With --apply only:
    1. create DIR, DIR/bin and DIR/hub with mode 0700
    2. keep an existing DIR/bin/runenote as runenote.bak-YYYYMMDD-HHMMSS
    3. install the new binary as DIR/bin/runenote (0755)
    4. generate DIR/hub.token with `openssl rand -hex 32` (0600) if missing,
       otherwise reuse it; the token is never printed
    5. write ~/.config/systemd/user/SERVICE with ExecStart
       "DIR/bin/runenote serve --bind BIND:PORT --data DIR/hub --token-file DIR/hub.token"
    6. systemctl --user daemon-reload && enable && restart SERVICE
    7. poll http://BIND:PORT/health for up to 10s and print the JSON (no token)
    8. print a loginctl linger hint (no changes) and rollback hints
  --version VER is optional; after the restart the /health version is compared
  with it and a mismatch only warns.

status:
  Show the unit file, active/enabled state, the listen address and the
  /health JSON. Exits non-zero when the service is not active or /health
  does not answer.
EOF
}

health_url() {
    local host=$BIND
    case $host in
        0.0.0.0 | :: | '[::]') host=127.0.0.1 ;;
    esac
    printf 'http://%s:%s/health' "$host" "$PORT"
}

validate_listen() {
    is_port "$PORT" || die "--port must be an integer between 1 and 65535 (got: $PORT)"
    case $BIND in
        '') die "--bind must not be empty" ;;
        *:*) die "--bind takes a host/IP only; pass the port with --port (got: $BIND)" ;;
        *[[:space:]]*) die "--bind must not contain whitespace: $BIND" ;;
    esac
    case $SERVICE in
        '' | */* | *[[:space:]]*) die "invalid --service name: $SERVICE" ;;
    esac
    case $SERVICE in
        *.service) ;;
        *) SERVICE=$SERVICE.service ;;
    esac
}

validate_data() {
    DATA=$(strip_trailing_slash "$DATA")
    case $DATA in
        /*) ;;
        *) die "--data must be an absolute path (got: $DATA)" ;;
    esac
    [ "$DATA" != / ] || die "--data must not be /"
    case $DATA in
        *[[:space:]]*) die "--data must not contain whitespace: $DATA" ;;
    esac
}

unit_body() {
    cat <<EOF
[Unit]
Description=RuneNote sync hub
After=network.target

[Service]
Type=simple
WorkingDirectory=$DATA
ExecStart=$DATA/bin/runenote serve --bind $BIND:$PORT --data $DATA/hub --token-file $DATA/hub.token
Restart=on-failure

[Install]
WantedBy=default.target
EOF
}

linger_hint() {
    command -v loginctl >/dev/null 2>&1 || return 0
    local user linger
    user=$(id -un)
    linger=$(loginctl show-user "$user" -p Linger --value 2>/dev/null || true)
    if [ "$linger" != yes ]; then
        warn "systemd user linger is off for $user: the hub stops when your last session ends"
        warn "ask the NAS admin to run: loginctl enable-linger $user  (this script does not change it)"
    fi
}

rollback_hint() { # $1 = previous binary backup or empty
    info "rollback:"
    if [ -n "${1:-}" ]; then
        info "  previous binary: $1"
        info "  restore: cp -p $1 $DATA/bin/runenote && systemctl --user restart $SERVICE"
    else
        info "  no previous binary to restore"
    fi
    info "  stop and disable: systemctl --user disable --now $SERVICE"
}

# ---------------------------------------------------------------------------
# install / upgrade
# ---------------------------------------------------------------------------

cmd_install() {
    while [ $# -gt 0 ]; do
        case $1 in
            --binary) need_value "$1" $#; BINARY=$2; shift 2 ;;
            --version) need_value "$1" $#; VERSION=$2; shift 2 ;;
            --port) need_value "$1" $#; PORT=$2; shift 2 ;;
            --bind) need_value "$1" $#; BIND=$2; shift 2 ;;
            --data) need_value "$1" $#; DATA=$2; shift 2 ;;
            --service) need_value "$1" $#; SERVICE=$2; shift 2 ;;
            --apply) APPLY=1; shift ;;
            -h | --help) usage; exit 0 ;;
            *) die "install: unknown argument: $1" ;;
        esac
    done

    validate_listen
    validate_data
    [ -n "$BINARY" ] || die "install: --binary PATH is required"
    [ -f "$BINARY" ] || die "install: binary not found: $BINARY"
    [ -r "$BINARY" ] || die "install: binary is not readable: $BINARY"
    [ -s "$BINARY" ] || die "install: binary is empty: $BINARY"
    if [ -n "$VERSION" ]; then
        case $VERSION in
            *[[:space:]]*) die "--version must not contain whitespace: $VERSION" ;;
        esac
    fi

    local target=$DATA/bin/runenote
    local token=$DATA/hub.token
    local unit=$HOME/.config/systemd/user/$SERVICE
    local ts
    ts=$(date +%Y%m%d-%H%M%S)

    if [ "$(norm_path "$BINARY")" = "$(norm_path "$target")" ]; then
        die "install: --binary is already the installed binary ($target)"
    fi

    if [ "$APPLY" -eq 0 ]; then
        info "== install (dry-run) =="
        info "data:    $DATA"
        info "binary:  $BINARY${VERSION:+ (version $VERSION)}"
        info "target:  $target"
        info "hub:     $DATA/hub"
        info "token:   $token"
        info "listen:  $BIND:$PORT"
        info "service: $SERVICE"
        info "unit:    $unit"
        info "steps:"
        info "  1. mkdir -p $DATA/bin $DATA/hub && chmod 0700 $DATA $DATA/bin $DATA/hub"
        if [ -e "$target" ]; then
            info "  2. back up existing binary to $target.bak-$ts (unique name if taken)"
        else
            info "  2. no existing binary; nothing to back up"
        fi
        info "  3. install $BINARY as $target (mode 0755)"
        if [ -f "$token" ]; then
            info "  4. reuse existing token file $token (mode 0600; token never printed)"
        else
            info "  4. generate $token with openssl rand -hex 32 (mode 0600; token never printed)"
        fi
        info "  5. write $unit:"
        info "--- unit ---"
        unit_body
        info "--- unit ---"
        info "  6. systemctl --user daemon-reload"
        info "  7. systemctl --user enable $SERVICE"
        info "  8. systemctl --user restart $SERVICE"
        if [ -n "$VERSION" ]; then
            info "  9. poll $(health_url) for up to 10s, print the JSON and compare its version with $VERSION"
        else
            info "  9. poll $(health_url) for up to 10s and print the JSON (no token)"
        fi
        info " 10. print a loginctl linger hint (no changes) and rollback hints"
        info "No changes made; re-run with --apply."
        return 0
    fi

    command -v systemctl >/dev/null 2>&1 || die "systemctl not found; cannot manage a user service"
    command -v curl >/dev/null 2>&1 || die "curl not found; needed for the /health check"
    if [ ! -f "$token" ]; then
        command -v openssl >/dev/null 2>&1 || die "openssl not found; needed to generate $token"
    fi

    mkdir -p -- "$DATA/bin" "$DATA/hub"
    chmod 0700 -- "$DATA" "$DATA/bin" "$DATA/hub"
    info "data:      $DATA (0700)"

    local bak=
    if [ -e "$target" ]; then
        bak=$(unique_name "$target.bak-$ts")
        cp -p -- "$target" "$bak" || die "could not back up $target"
        info "backed up: $bak"
    fi

    cp -f -- "$BINARY" "$target" || die "could not install $BINARY to $target"
    chmod 0755 -- "$target"
    info "installed: $target (0755)"

    if [ -f "$token" ]; then
        chmod 0600 -- "$token"
        info "token:     reusing $token (0600; not printed)"
    else
        if ! (umask 077; openssl rand -hex 32 >"$token"); then
            rm -f -- "$token"
            die "could not generate token file $token"
        fi
        chmod 0600 -- "$token"
        info "token:     generated $token (0600; not printed)"
    fi

    mkdir -p -- "$(dirname -- "$unit")"
    if ! unit_body >"$unit"; then
        die "could not write unit file $unit"
    fi
    chmod 0644 -- "$unit"
    info "unit:      $unit"

    systemctl --user daemon-reload || die "systemctl --user daemon-reload failed"
    systemctl --user enable "$SERVICE" || die "could not enable $SERVICE"
    if ! systemctl --user restart "$SERVICE"; then
        rollback_hint "$bak"
        die "could not restart $SERVICE"
    fi
    info "service:   $SERVICE restarted"

    local url body ok i
    url=$(health_url)
    body=
    ok=0
    i=0
    while [ "$i" -lt 10 ]; do
        i=$((i + 1))
        if body=$(curl -fsS --max-time 2 "$url" 2>/dev/null) && [ -n "$body" ]; then
            ok=1
            break
        fi
        body=
        sleep 1
    done
    if [ "$ok" -eq 0 ]; then
        warn "health check failed: $url did not answer within 10s"
        warn "inspect logs: journalctl --user -u $SERVICE -n 50 --no-pager"
        rollback_hint "$bak"
        exit 1
    fi
    info "health:    $body"

    case $body in
        *'"ok":true'*) ;;
        *) warn "health answered but does not report ok:true: $body" ;;
    esac

    if [ -n "$VERSION" ]; then
        local got
        got=$(printf '%s\n' "$body" | sed -n 's/.*"version":"\([^"]*\)".*/\1/p')
        if [ -n "$got" ] && [ "$got" != "$VERSION" ]; then
            warn "health reports version $got, expected $VERSION"
        fi
    fi

    linger_hint
    rollback_hint "$bak"
    info "deployed: $SERVICE is serving http://$BIND:$PORT"
}

# ---------------------------------------------------------------------------
# status
# ---------------------------------------------------------------------------

cmd_status() {
    while [ $# -gt 0 ]; do
        case $1 in
            --port) need_value "$1" $#; PORT=$2; shift 2 ;;
            --bind) need_value "$1" $#; BIND=$2; shift 2 ;;
            --service) need_value "$1" $#; SERVICE=$2; shift 2 ;;
            -h | --help) usage; exit 0 ;;
            *) die "status: unknown argument: $1" ;;
        esac
    done

    validate_listen

    local unit=$HOME/.config/systemd/user/$SERVICE
    local active=unknown enabled=unknown
    local rc=0

    info "== status =="
    info "service: $SERVICE"
    if [ -f "$unit" ]; then
        info "unit:    $unit (present)"
    else
        info "unit:    $unit (missing)"
    fi

    if command -v systemctl >/dev/null 2>&1; then
        active=$(systemctl --user is-active "$SERVICE" 2>/dev/null || true)
        enabled=$(systemctl --user is-enabled "$SERVICE" 2>/dev/null || true)
        info "active:  ${active:-unknown}"
        info "enabled: ${enabled:-unknown}"
    else
        warn "systemctl not found; skipping service state"
    fi

    local url body
    url=$(health_url)
    info "listen:  $BIND:$PORT"
    if command -v curl >/dev/null 2>&1 && body=$(curl -fsS --max-time 3 "$url" 2>/dev/null); then
        info "health:  $body"
    else
        info "health:  unreachable ($url)"
        rc=1
    fi

    [ "$active" = active ] || rc=1
    return "$rc"
}

# ---------------------------------------------------------------------------

case ${1:-} in
    install | upgrade) shift; cmd_install "$@" ;;
    status) shift; cmd_status "$@" ;;
    -h | --help | help) usage ;;
    '') usage >&2; exit 2 ;;
    *) die "unknown subcommand: $1" ;;
esac
