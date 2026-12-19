#!/usr/bin/env bash
# RuneNote Linux 安装器 / 自启模板（scripts/install/linux.sh）。
#
# 安装 ~/.local/share/applications/runenote.desktop（Exec/Icon 指向
# <app_dir>/bin/current 所指的当前版本二进制；二进制或图标缺失时提示）。
#
# 可选 --autostart 写入 ~/.config/systemd/user/runenote-sync.service 与
# .timer，定期执行 `<当前二进制> sync`（即 `runenote sync`；该 CLI 已并入
# 主线 L7 lane sync-cli-headless，可被 timer 调用；v0.3.1 正式版尚未
# 打 tag/发布，老二进制可能不含 sync 子命令，见 docs/PLAN-v0.3.1-daily-2026-12-19.md）。
#
# 默认 dry-run：只打印将做的动作，不写任何文件；传入 --apply 才真正写入。
# 不杀进程、不改 OpenSSH、不写凭据/token。
#
# 用法:
#   scripts/install/linux.sh [--apply] [--autostart] [--dry-run] [-h|--help]
# 环境:
#   RUNENOTE_APP_DIR   应用数据目录，默认 ~/.config/runenote（与 README §5 一致）
set -euo pipefail

PROG="$(basename "$0")"
APPLY=0
AUTOSTART=0

# ---------- 参数解析 ----------
for arg in "$@"; do
  case "$arg" in
    --apply)    APPLY=1 ;;
    --autostart) AUTOSTART=1 ;;
    --dry-run)  ;;
    -h|--help)
      sed -n '1,48p' "$0"
      exit 0
      ;;
    *)
      echo "未知参数: $arg（支持：--apply --autostart --dry-run -h）" >&2
      exit 2
      ;;
  esac
done

if [ "$APPLY" -eq 1 ]; then MODE="[apply]"; else MODE="[dry-run]"; fi

# ---------- 路径 ----------
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"   # 仓库根（scripts/install/../..）
APP_DIR="${RUNENOTE_APP_DIR:-$HOME/.config/runenote}"
BIN_DIR="$APP_DIR/bin"
CURRENT_PTR="$BIN_DIR/current"
ICON_SRC="$ROOT/assets/icon.png"

DESKTOP_DIR="$HOME/.local/share/applications"
ICON_DIR="$HOME/.local/share/icons/hicolor/256x256/apps"
DESKTOP_FILE="$DESKTOP_DIR/runenote.desktop"
ICON_FILE="$ICON_DIR/runenote.png"
LAUNCHER="$BIN_DIR/runenote-launcher"

SYSTEMD_USER_DIR="$HOME/.config/systemd/user"
SYSTEMD_SERVICE="$SYSTEMD_USER_DIR/runenote-sync.service"
SYSTEMD_TIMER="$SYSTEMD_USER_DIR/runenote-sync.timer"

# ---------- 解析当前版本指针（与 src/update.rs bin/current 约定一致）----------
VERSION=""
BINARY=""
if [ -f "$CURRENT_PTR" ]; then
  VERSION="$(tr -d ' \t\r\n' < "$CURRENT_PTR")"
  BINARY="$BIN_DIR/runenote-$VERSION"
else
  VERSION="(未知)"
fi

say() {
  printf '%s %s\n' "$MODE" "$*"
}

# ---------- 预检 ----------
if [ -z "$VERSION" ] || [ "$VERSION" = "(未知)" ]; then
  echo "$MODE 错误：找不到当前版本指针 $CURRENT_PTR" >&2
  echo "$MODE 请先把 release 二进制放到 $BIN_DIR/runenote-<版本>，并将版本号写入 $CURRENT_PTR" >&2
  echo "$MODE （或让 autoupdate 的「重启更新」写入 bin/current，见 README §8）" >&2
  exit 1
fi

if [ ! -x "$BINARY" ]; then
  say "注意：目标二进制不可见或不可执行：$BINARY（.desktop 仍可生成，启动时会报错）"
fi

HAVE_ICON=0
if [ -f "$ICON_SRC" ]; then HAVE_ICON=1; fi

# ---------- dry-run：只打印计划 ----------
if [ "$APPLY" -eq 0 ]; then
  say "$PROG：Linux 安装器（dry-run，不写入任何文件）"
  say "app_dir   = $APP_DIR"
  say "bin/current = $VERSION"
  say "binary    = $BINARY"
  say "1) 桌面条目 = $DESKTOP_FILE （Exec=$LAUNCHER 读 bin/current，Icon=runenote）"
  say "   启动器     = $LAUNCHER （exec $BIN_DIR/runenote-<current>，0755）"
  if [ "$HAVE_ICON" -eq 1 ]; then
    say "   图标将拷贝：$ICON_SRC -> $ICON_FILE"
  else
    say "   提示：assets/icon.png 不存在；.desktop 的 Icon 回退到主题图标 runenote，"
    say "         建议自行把图标放到 $ICON_FILE"
  fi
  if [ "$AUTOSTART" -eq 1 ]; then
    say "2) systemd 用户单元 = $SYSTEMD_SERVICE + $SYSTEMD_TIMER"
    say "   ExecStart=$LAUNCHER sync（OnCalendar=hourly，Persistent=true）"
    say "   注意：runenote sync CLI 已并入主线 L7 lane sync-cli-headless，可被 timer 调用；0.3.1+ 已包含 sync 子命令；旧二进制可能不含。"
    say "   写入后由用户自行执行：systemctl --user daemon-reload && systemctl --user enable --now runenote-sync.timer"
  else
    say "2) 自启：未传 --autostart，不写 systemd 单元"
  fi
  say "干跑结束，未写入任何文件。如需写入，再运行：$0 --apply [--autostart]"
  exit 0
fi

# ---------- apply：真正写入 ----------
say "开始写入 Linux 桌面条目（apply）"

# 1) 桌面条目
mkdir -p "$DESKTOP_DIR" || { echo "无法创建 $DESKTOP_DIR" >&2; exit 1; }

if [ "$HAVE_ICON" -eq 1 ]; then
  mkdir -p "$ICON_DIR" || { echo "无法创建 $ICON_DIR" >&2; exit 1; }
  cp "$ICON_SRC" "$ICON_FILE"
  say "拷贝图标 $ICON_SRC -> $ICON_FILE"
else
  say "提示：assets/icon.png 不存在；.desktop Icon=runenote 依赖主题图标，"
  say "      如需图标请自行放到 $ICON_FILE"
fi

cat > "$LAUNCHER" <<EOF
#!/bin/sh
# RuneNote launcher — 执行 bin/current 所指向的当前版本二进制。
# 由 scripts/install/linux.sh 生成；升级覆盖，自动更新后无需重装 .desktop。
bin_dir="$BIN_DIR"
version="\$(tr -d ' \t\r\n' < "\$bin_dir/current" 2>/dev/null)"
if [ -z "\$version" ] || [ ! -x "\$bin_dir/runenote-\$version" ]; then
  echo "RuneNote: 找不到当前版本（\$bin_dir/current）" >&2
  exit 1
fi
exec "\$bin_dir/runenote-\$version" "\$@"
EOF
chmod 0755 "$LAUNCHER"
say "写入 $LAUNCHER （读 bin/current，0755）"

cat > "$DESKTOP_FILE" <<EOF
[Desktop Entry]
Type=Application
Name=RuneNote
Comment=RuneNote — 本地优先 Markdown 笔记（Rust + Rune 原生 UI）
Exec=$LAUNCHER
Icon=runenote
Terminal=false
Categories=Office;TextEditor;
StartupNotify=true
EOF
say "写入 $DESKTOP_FILE （Exec=$LAUNCHER，Icon=runenote）"

# 2) systemd 用户自启（定时同步，<当前二进制> sync）
if [ "$AUTOSTART" -eq 1 ]; then
  mkdir -p "$SYSTEMD_USER_DIR" || { echo "无法创建 $SYSTEMD_USER_DIR" >&2; exit 1; }

  cat > "$SYSTEMD_SERVICE" <<EOF
[Unit]
Description=RuneNote sync (runenote sync)
After=network-online.target
Wants=network-online.target

[Service]
Type=oneshot
ExecStart=$LAUNCHER sync
WorkingDirectory=$APP_DIR
EOF
  say "写入 $SYSTEMD_SERVICE （ExecStart=$LAUNCHER sync）"

  cat > "$SYSTEMD_TIMER" <<EOF
[Unit]
Description=Run RuneNote sync periodically

[Timer]
OnCalendar=hourly
Persistent=true
Unit=runenote-sync.service

[Install]
WantedBy=timers.target
EOF
  say "写入 $SYSTEMD_TIMER （OnCalendar=hourly，Persistent=true）"
  say "提示：单元仅写入，未启用。由用户自行执行："
  say "  systemctl --user daemon-reload"
  say "  systemctl --user enable --now runenote-sync.timer"
  say "注意：runenote sync CLI 已并入主线 L7 lane sync-cli-headless，可被 timer 调用；0.3.1+ 已包含 sync 子命令；旧二进制可能不含。"
else
  say "未传 --autostart，不写 systemd 单元"
fi

say "apply 完成。"
say "卸载/回滚：rm -f $DESKTOP_FILE $LAUNCHER $ICON_FILE；自启移除：systemctl --user disable --now runenote-sync.timer && rm -f $SYSTEMD_SERVICE $SYSTEMD_TIMER"
exit 0
