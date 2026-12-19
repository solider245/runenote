#!/usr/bin/env bash
# RuneNote macOS 安装器 / 自启模板（scripts/install/macos.sh）。
#
# 从 <app_dir>/bin/current 所指向的版本构建并安装 ~/Applications/RuneNote.app：
#   Contents/Info.plist            —— App 元信息
#   Contents/MacOS/runenote-launcher —— 启动器 shell，exec 当前二进制
#   Contents/Resources/icon.png    —— 可选，来自仓库 assets/icon.png（存在时拷贝）
#
# 可选 --autostart 写入 ~/Library/LaunchAgents/com.runenote.autostart.plist（RunAtLoad=true）。
# 可选 --sync-timer（与 --autostart 独立）写入
#   ~/Library/LaunchAgents/com.runenote.sync.plist：
#     Label=com.runenote.sync，ProgramArguments="<launcher> sync"，
#     StartInterval=3600，RunAtLoad=false，
#     StandardOutPath/StandardErrorPath 指向
#     ~/Library/Logs/RuneNote/runenote-sync.{out,err}.log。
#     脚本不自动 launchctl load，启用由用户自行执行。
#
# 默认 dry-run：只打印将做的动作，不写任何文件；传入 --apply 才真正写入。
# 不杀进程、不改 OpenSSH、不写凭据/token。macOS 专用（在非 macOS 上同样只打印计划）。
#
# 兼容 macOS 系统 bash 3.2：不使用数组、mapfile、bash-4 语法。
# 用法:
#   scripts/install/macos.sh [--apply] [--autostart] [--sync-timer] [--dry-run] [-h|--help]
# 环境:
#   RUNENOTE_APP_DIR   应用数据目录，默认 ~/Library/Application Support/RuneNote
set -u

PROG="$(basename "$0")"
APPLY=0
AUTOSTART=0
SYNC_TIMER=0

# ---------- 参数解析 ----------
for arg in "$@"; do
  case "$arg" in
    --apply)    APPLY=1 ;;
    --autostart) AUTOSTART=1 ;;
    --sync-timer) SYNC_TIMER=1 ;;
    --dry-run)  ;;           # 显式干跑，即默认行为
    -h|--help)
      sed -n '1,55p' "$0"
      exit 0
      ;;
    *)
      echo "未知参数: $arg（支持：--apply --autostart --sync-timer --dry-run -h）" >&2
      exit 2
      ;;
  esac
done

if [ "$APPLY" -eq 1 ]; then MODE="[apply]"; else MODE="[dry-run]"; fi

# ---------- 路径 ----------
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"   # 仓库根（scripts/install/../..）
APP_DIR="${RUNENOTE_APP_DIR:-$HOME/Library/Application Support/RuneNote}"
BIN_DIR="$APP_DIR/bin"
CURRENT_PTR="$BIN_DIR/current"
ICON_SRC="$ROOT/assets/icon.png"

APP_NAME="RuneNote.app"
APP_PATH="$HOME/Applications/$APP_NAME"
CONTENTS="$APP_PATH/Contents"
MACOS_DIR="$CONTENTS/MacOS"
RESOURCES_DIR="$CONTENTS/Resources"
LAUNCHER="$MACOS_DIR/runenote-launcher"
INFO_PLIST="$CONTENTS/Info.plist"

LAUNCH_AGENTS_DIR="$HOME/Library/LaunchAgents"
LAUNCH_AGENT_PLIST="$LAUNCH_AGENTS_DIR/com.runenote.autostart.plist"
LAUNCH_AGENT_LABEL="com.runenote.autostart"

# 同步定时 LaunchAgent（与 autostart 独立）
LAUNCH_AGENT_SYNC_PLIST="$LAUNCH_AGENTS_DIR/com.runenote.sync.plist"
LAUNCH_AGENT_SYNC_LABEL="com.runenote.sync"
SYNC_LOG_DIR="$HOME/Library/Logs/RuneNote"
SYNC_OUT_LOG="$SYNC_LOG_DIR/runenote-sync.out.log"
SYNC_ERR_LOG="$SYNC_LOG_DIR/runenote-sync.err.log"

# ---------- 解析当前版本指针（与 src/update.rs bin/current 约定一致）----------
VERSION=""
BINARY=""
if [ -f "$CURRENT_PTR" ]; then
  VERSION="$(cat "$CURRENT_PTR" | tr -d ' \t\r\n')"
  BINARY="$BIN_DIR/runenote-$VERSION"
else
  VERSION="(未知)"
fi

say() {
  echo "$MODE $*"
}

# ---------- 预检 ----------
if [ -z "$VERSION" ] || [ "$VERSION" = "(未知)" ]; then
  echo "$MODE 错误：找不到当前版本指针 $CURRENT_PTR" >&2
  echo "$MODE 请先下载 release 到 $BIN_DIR/runenote-<版本>，并把版本号写入 $CURRENT_PTR" >&2
  echo "$MODE （或让 autoupdate 的「重启更新」写入 bin/current，见 README §8）" >&2
  exit 1
fi

if [ ! -x "$BINARY" ]; then
  say "注意：目标二进制不可见或不可执行：$BINARY（快捷入口仍可生成，启动时会报错）"
fi

HAVE_ICON=0
if [ -f "$ICON_SRC" ]; then HAVE_ICON=1; fi

# ---------- dry-run：只打印计划 ----------
if [ "$APPLY" -eq 0 ]; then
  say "$PROG：macOS 安装器（dry-run，不写入任何文件）"
  say "app_dir        = $APP_DIR"
  say "bin/current    = $VERSION"
  say "binary         = $BINARY"
  say "1) 安装 App    = $APP_PATH"
  say "   - 写入 Info.plist         = $INFO_PLIST （CFBundleExecutable=runenote-launcher, 版本=$VERSION）"
  say "   - 写入启动器              = $LAUNCHER （读 bin/current 后 exec 当前版本，0755）"
  if [ "$HAVE_ICON" -eq 1 ]; then
    say "   - 拷贝图标                = $ICON_SRC -> $RESOURCES_DIR/icon.png"
  else
    say "   - 图标：assets/icon.png 不存在，跳过（CFBundleIconFile 不写入）"
  fi
  if [ "$AUTOSTART" -eq 1 ]; then
    say "2) 自启 LaunchAgent = $LAUNCH_AGENT_PLIST"
    say "   - Label=$LAUNCH_AGENT_LABEL  ProgramArguments=\"$LAUNCHER\"  RunAtLoad=true"
  else
    say "2) 自启：未传 --autostart，不写 LaunchAgent"
  fi
  if [ "$SYNC_TIMER" -eq 1 ]; then
    say "3) 同步定时 LaunchAgent = $LAUNCH_AGENT_SYNC_PLIST"
    say "   - Label=$LAUNCH_AGENT_SYNC_LABEL  ProgramArguments=\"$LAUNCHER sync\"  StartInterval=3600  RunAtLoad=false"
    say "   - StandardOutPath=$SYNC_OUT_LOG  StandardErrorPath=$SYNC_ERR_LOG"
  else
    say "3) 同步定时：未传 --sync-timer，不写 sync LaunchAgent"
  fi
  say "干跑结束，未写入任何文件。如需写入，再运行：$0 --apply [--autostart] [--sync-timer]"
  exit 0
fi

# ---------- apply：真正写入 ----------
say "开始写入 macOS 启动入口（apply）"

# 1) .app bundle
mkdir -p "$MACOS_DIR" "$RESOURCES_DIR" || {
  echo "无法创建 $APP_PATH 内部目录" >&2; exit 1
}

# Info.plist（字段里已把路径/版本展开为字面量，不含未扩展的 shell 变量）
cat > "$INFO_PLIST" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleIdentifier</key><string>com.runenote</string>
  <key>CFBundleName</key><string>RuneNote</string>
  <key>CFBundleDisplayName</key><string>RuneNote</string>
  <key>CFBundleExecutable</key><string>runenote-launcher</string>
EOF

if [ "$HAVE_ICON" -eq 1 ]; then
cat >> "$INFO_PLIST" <<EOF
  <key>CFBundleIconFile</key><string>icon.png</string>
EOF
fi

cat >> "$INFO_PLIST" <<EOF
  <key>CFBundleVersion</key><string>$VERSION</string>
  <key>CFBundleShortVersionString</key><string>$VERSION</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>LSApplicationCategoryType</key><string>public.app-category.productivity</string>
</dict>
</plist>
EOF
say "写入 $INFO_PLIST"

# Launcher（每次启动都读 bin/current，自动更新后无需重装 .app）
cat > "$LAUNCHER" <<EOF
#!/bin/sh
# RuneNote launcher — 执行 bin/current 所指向的当前版本二进制。
# 由 scripts/install/macos.sh 生成；不要手动修改（升级会覆盖）。
bin_dir="$BIN_DIR"
version="\$(tr -d ' \t\r\n' < "\$bin_dir/current" 2>/dev/null)"
if [ -z "\$version" ] || [ ! -x "\$bin_dir/runenote-\$version" ]; then
  echo "RuneNote: 找不到当前版本（\$bin_dir/current）" >&2
  exit 1
fi
exec "\$bin_dir/runenote-\$version" "\$@"
EOF
chmod 0755 "$LAUNCHER"
say "写入 $LAUNCHER（0755）"

# 图标（可选）
if [ "$HAVE_ICON" -eq 1 ]; then
  cp "$ICON_SRC" "$RESOURCES_DIR/icon.png"
  say "拷贝图标 $ICON_SRC -> $RESOURCES_DIR/icon.png"
fi

say "App 已安装：$APP_PATH"

# 2) LaunchAgent 自启（RunAtLoad）
if [ "$AUTOSTART" -eq 1 ]; then
  mkdir -p "$LAUNCH_AGENTS_DIR" || {
    echo "无法创建 $LAUNCH_AGENTS_DIR" >&2; exit 1
  }
  cat > "$LAUNCH_AGENT_PLIST" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key><string>$LAUNCH_AGENT_LABEL</string>
  <key>ProgramArguments</key>
  <array>
    <string>$LAUNCHER</string>
  </array>
  <key>RunAtLoad</key><true/>
  <key>WorkingDirectory</key><string>$HOME</string>
  <key>StandardOutPath</key><string>$HOME/Library/Logs/RuneNote/runenote-autostart.out.log</string>
  <key>StandardErrorPath</key><string>$HOME/Library/Logs/RuneNote/runenote-autostart.err.log</string>
</dict>
</plist>
EOF
  say "写入 LaunchAgent $LAUNCH_AGENT_PLIST（RunAtLoad，标识 $LAUNCH_AGENT_LABEL）"
  say "提示：首次启用自启需用户执行：launchctl load $LAUNCH_AGENT_PLIST（由用户手动触发，脚本不自动 load，也不杀进程）"
else
  say "未传 --autostart，不写 LaunchAgent"
fi

# 3) 同步定时 LaunchAgent（StartInterval 3600s，不自动 load）
if [ "$SYNC_TIMER" -eq 1 ]; then
  mkdir -p "$LAUNCH_AGENTS_DIR" "$SYNC_LOG_DIR" || {
    echo "无法创建 $LAUNCH_AGENTS_DIR 或 $SYNC_LOG_DIR" >&2; exit 1
  }
  cat > "$LAUNCH_AGENT_SYNC_PLIST" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key><string>$LAUNCH_AGENT_SYNC_LABEL</string>
  <key>ProgramArguments</key>
  <array>
    <string>$LAUNCHER</string>
    <string>sync</string>
  </array>
  <key>StartInterval</key><integer>3600</integer>
  <key>RunAtLoad</key><false/>
  <key>StandardOutPath</key><string>$SYNC_OUT_LOG</string>
  <key>StandardErrorPath</key><string>$SYNC_ERR_LOG</string>
</dict>
</plist>
EOF
  say "写入同步定时 LaunchAgent $LAUNCH_AGENT_SYNC_PLIST（标识 $LAUNCH_AGENT_SYNC_LABEL，StartInterval=3600，RunAtLoad=false）"
  say "提示：由用户自行执行 launchctl load $LAUNCH_AGENT_SYNC_PLIST 启用；脚本不自动 load，也不杀进程"
else
  say "未传 --sync-timer，不写 sync LaunchAgent"
fi

say "apply 完成。卸载/回滚：rm -rf \"$APP_PATH\"；自启移除：launchctl unload $LAUNCH_AGENT_PLIST 后 rm -f（用户执行）；同步定时移除：launchctl unload $LAUNCH_AGENT_SYNC_PLIST 后 rm -f \"$LAUNCH_AGENT_SYNC_PLIST\"（用户执行）"
exit 0
