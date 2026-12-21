#!/usr/bin/env bash
# B2-links performance probe (Phase 1, 2026-12-21).
#
# Copies the current HEAD into a throw-away directory, drops in
# B2-links-probe.rs as a #[cfg(test)] module, builds into a target dir outside
# the main worktree, and runs the link-graph scenarios against the real vault
# (read-only, temporary app dirs under /tmp/perf-b2-*).
#
# The main worktree src/ is never modified, the real vault is never written and
# nothing is committed.
#
# Usage:
#   scripts/perf/B2-links-probe.sh [debug|release] [all|pipeline|structure|small|frame]
#
# Environment overrides:
#   REPO    repo to snapshot           (default ~/AlmaProjects/runenote)
#   VAULT   real vault, read-only      (default ~/notes/Obsidian)
#   WORK    throw-away checkout        (default /tmp/perf-b2-repo)
#   TARGET  cargo target dir          (default ~/AlmaProjects/perf-b2-target)
#   CLEAN=1 remove WORK afterwards
set -euo pipefail

REPO=${REPO:-$HOME/AlmaProjects/runenote}
VAULT=${VAULT:-$HOME/notes/Obsidian}
WORK=${WORK:-/tmp/perf-b2-repo}
TARGET=${TARGET:-$HOME/AlmaProjects/perf-b2-target}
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

if [ ! -d "$WORK" ]; then
  mkdir -p "$WORK"
  git -C "$REPO" archive HEAD | tar -x -C "$WORK"
fi
cp "$here/B2-links-probe.rs" "$WORK/src/perf_b2_tests.rs"
if ! grep -q 'mod perf_b2_tests;' "$WORK/src/main.rs"; then
  sed -i '/^mod smoke_tests;$/a #[cfg(test)]\nmod perf_b2_tests;' "$WORK/src/main.rs"
fi

cd "$WORK"
export CARGO_TARGET_DIR="$TARGET"
export PERF_B2_VAULT="$VAULT"
cargo test --offline $FLAG --no-run

run_case() {
  echo "=== $1 ($MODE) ==="
  cargo test --offline $FLAG "$1" -- --nocapture --test-threads=1
}

case "$ONLY" in
  all)
    run_case perf_b2_real_vault_pipeline
    run_case perf_b2_real_vault_structure
    run_case perf_b2_small_vault_and_refresh
    run_case perf_b2_real_vault_frame_render
    ;;
  pipeline) run_case perf_b2_real_vault_pipeline ;;
  structure) run_case perf_b2_real_vault_structure ;;
  small) run_case perf_b2_small_vault_and_refresh ;;
  frame) run_case perf_b2_real_vault_frame_render ;;
  *)
    echo "unknown case: $ONLY (all|pipeline|structure|small|frame)" >&2
    exit 2
    ;;
esac

if [ "${CLEAN:-0}" = 1 ]; then
  rm -rf "$WORK"
fi
