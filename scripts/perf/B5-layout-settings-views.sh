#!/usr/bin/env bash
# B5-layout-settings-views performance probe (Phase 1, 2026-12-21).
#
# Copies the current HEAD into a throw-away directory, drops in
# B5-layout-settings-views-probe.rs as a #[cfg(test)] module, builds into a
# target dir outside the main worktree, and runs the layout / settings / views
# scenarios. The real vault is read-only for the pure views measurements; the
# AppState scenarios use a writable copy because the app touches `.runenote`
# and stale tmp files inside a vault.
#
# The main worktree src/ is never modified, the real vault is never written and
# nothing is committed.
#
# Usage:
#   scripts/perf/B5-layout-settings-views.sh [debug|release] [all|layoutcfg|switch|views|viewsstate|settings|settingsrender|frameeffects]
#
# Environment overrides:
#   REPO        repo to snapshot           (default ~/AlmaProjects/runenote)
#   VAULT       real vault, read-only     (default ~/notes/Obsidian)
#   WORK        throw-away checkout       (default /tmp/perf-b5-repo)
#   TARGET      cargo target dir         (default /tmp/perf-b5-target, a symlink
#                                        to TARGET_REAL because /tmp is small)
#   TARGET_REAL real target storage      (default ~/AlmaProjects/perf-b5-target)
#   VAULT_COPY  writable vault copy      (default /tmp/perf-b5-vault, a symlink
#                                        to VAULT_COPY_REAL for the same reason)
#   VAULT_COPY_REAL real vault copy      (default ~/AlmaProjects/perf-b5-vault)
#   CLEAN=1     remove WORK / TARGET / VAULT_COPY afterwards
set -euo pipefail

REPO=${REPO:-$HOME/AlmaProjects/runenote}
VAULT=${VAULT:-$HOME/notes/Obsidian}
WORK=${WORK:-/tmp/perf-b5-repo}
TARGET=${TARGET:-/tmp/perf-b5-target}
TARGET_REAL=${TARGET_REAL:-$HOME/AlmaProjects/perf-b5-target}
VAULT_COPY=${VAULT_COPY:-/tmp/perf-b5-vault}
VAULT_COPY_REAL=${VAULT_COPY_REAL:-$HOME/AlmaProjects/perf-b5-vault}
MODE=${1:-debug}
ONLY=${2:-all}

here=$(cd "$(dirname "$0")" && pwd)
FLAG=""
if [ "$MODE" = release ]; then
  FLAG="--release"
elif [ "$MODE" != debug ]; then
  echo "mode must be debug or release: $MODE" >&2
  exit 2
fi

# /tmp is a small tmpfs here; keep the real build output on the big disk but
# still expose it under the agreed /tmp/perf-b5-* path.
if [ ! -e "$TARGET" ] && [ ! -L "$TARGET" ]; then
  mkdir -p "$TARGET_REAL"
  ln -s "$TARGET_REAL" "$TARGET"
fi

if [ ! -d "$WORK" ]; then
  mkdir -p "$WORK"
  # Only what `cargo test --bin runenote` needs: the tracked dist/ binaries
  # would otherwise blow the small /tmp tmpfs.
  git -C "$REPO" archive HEAD src Cargo.toml Cargo.lock rust-toolchain.toml | tar -x -C "$WORK"
fi
cp "$here/B5-layout-settings-views-probe.rs" "$WORK/src/perf_b5_tests.rs"
if ! grep -q 'mod perf_b5_tests;' "$WORK/src/main.rs"; then
  sed -i '/^mod smoke_tests;$/a #[cfg(test)]\nmod perf_b5_tests;' "$WORK/src/main.rs"
fi
if [ ! -e "$VAULT_COPY" ] && [ ! -L "$VAULT_COPY" ]; then
  mkdir -p "$VAULT_COPY_REAL"
  ln -s "$VAULT_COPY_REAL" "$VAULT_COPY"
fi
if [ -d "$VAULT" ] && [ -z "$(ls -A "$VAULT_COPY" 2>/dev/null)" ]; then
  cp -a "$VAULT/." "$VAULT_COPY/"
fi

cd "$WORK"
export CARGO_TARGET_DIR="$TARGET"
export RUSTFLAGS="${RUSTFLAGS:--C debuginfo=0}"
export CARGO_INCREMENTAL=0
export PERF_B5_VAULT="$VAULT"
export PERF_B5_VAULT_COPY="$VAULT_COPY"
cargo test --offline $FLAG --bin runenote --no-run

run_case() {
  echo "=== $1 ($MODE) ==="
  cargo test --offline $FLAG --bin runenote "$1" -- --nocapture --test-threads=1
}

case "$ONLY" in
  all)
    run_case perf_b5_layout_config_load
    run_case perf_b5_layout_switch_state
    run_case perf_b5_views_real_vault
    run_case perf_b5_views_store_load
    run_case perf_b5_views_app_state
    run_case perf_b5_settings_state
    run_case perf_b5_settings_render
    run_case perf_b5_layout_frame_effects
    ;;
  layoutcfg) run_case perf_b5_layout_config_load ;;
  switch) run_case perf_b5_layout_switch_state ;;
  views) run_case perf_b5_views_real_vault ;;
  viewsstore) run_case perf_b5_views_store_load ;;
  viewsstate) run_case perf_b5_views_app_state ;;
  settings) run_case perf_b5_settings_state ;;
  settingsrender) run_case perf_b5_settings_render ;;
  frameeffects) run_case perf_b5_layout_frame_effects ;;
  *)
    echo "unknown case: $ONLY" >&2
    exit 2
    ;;
esac

if [ "${CLEAN:-0}" = 1 ]; then
  rm -rf "$WORK"
  if [ -L "$TARGET" ]; then
    rm -f "$TARGET"
    rm -rf "$TARGET_REAL"
  else
    rm -rf "$TARGET"
  fi
  if [ -L "$VAULT_COPY" ]; then
    rm -f "$VAULT_COPY"
    rm -rf "$VAULT_COPY_REAL"
  else
    rm -rf "$VAULT_COPY"
  fi
fi
