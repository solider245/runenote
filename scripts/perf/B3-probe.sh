#!/usr/bin/env bash
# B3-editor-search performance probe (Phase 1, 2026-12-21).
#
# Copies the current HEAD into a throw-away directory, drops in
# B3-probe.rs as a #[cfg(test)] module, builds into a target dir outside the
# main worktree (or the explicitly allowed reused one), and runs one scenario.
#
# The main worktree src/ is never modified, the real vault is never written
# (search-pure only reads it), the write scenarios run on a `cp -a` copy in
# /tmp/perf-b3-vault (no hardlinks), and every app dir is /tmp/perf-b3-app.
#
# Usage:
#   scripts/perf/B3-probe.sh [debug|release] [build|search-pure|search-state|editor-tabs|preview|edit-save|all]
#
# Environment overrides:
#   REPO       repo to snapshot            (default ~/AlmaProjects/runenote)
#   VAULT      real vault, read-only       (default ~/notes/Obsidian)
#   WORK       throw-away checkout         (default /tmp/perf-b3-repo)
#   TARGET     cargo target dir           (default $REPO/target, reuse allowed)
#   CLEAN=1    remove WORK and the vault copy afterwards
set -euo pipefail

REPO=${REPO:-$HOME/AlmaProjects/runenote}
VAULT=${VAULT:-$HOME/notes/Obsidian}
WORK=${WORK:-/tmp/perf-b3-repo}
TARGET=${TARGET:-$REPO/target}
VAULT_COPY=/tmp/perf-b3-vault
APP=/tmp/perf-b3-app
MODE=${1:-release}
ONLY=${2:-all}

here=$(cd "$(dirname "$0")" && pwd)
FLAG=""
if [ "$MODE" = release ]; then
  FLAG="--release"
elif [ "$MODE" != debug ]; then
  echo "mode must be debug or release: $MODE" >&2
  exit 2
fi

echo "B3ENV mode=$MODE repo=$REPO head=$(git -C "$REPO" rev-parse --short HEAD) target=$TARGET only=$ONLY"

# Reuse the snapshot between cases so cargo does not rebuild the world for a
# fresh mtime. REFRESH=1 recreates it from HEAD.
if [ "${REFRESH:-0}" = 1 ] || [ ! -d "$WORK" ]; then
  rm -rf "$WORK"
  mkdir -p "$WORK"
  git -C "$REPO" archive HEAD | tar -x -C "$WORK"
fi
cp -p "$here/B3-probe.rs" "$WORK/src/perf_b3_tests.rs"
# Idempotent: exactly one `mod perf_b3_tests;`, and only rewrite main.rs when
# the count is wrong (a rewrite changes the mtime and forces a rebuild).
count=$(grep -c 'mod perf_b3_tests;' "$WORK/src/main.rs" || true)
if [ "$count" != 1 ]; then
  sed -i '/mod perf_b3_tests;/d' "$WORK/src/main.rs"
  sed -i '/^mod smoke_tests;$/a #[cfg(test)]\nmod perf_b3_tests;' "$WORK/src/main.rs"
fi

cd "$WORK"
export CARGO_TARGET_DIR="$TARGET"
export PERF_B3_REAL_VAULT="$VAULT"
export PERF_B3_VAULT="$VAULT_COPY"

build() {
  echo "=== build ($MODE) ==="
  cargo test --offline $FLAG --no-run
}

copy_vault() {
  echo "=== copy vault -> $VAULT_COPY (cp -a, no hardlink) ==="
  rm -rf "$VAULT_COPY"
  mkdir -p "$VAULT_COPY"
  cp -a "$VAULT/." "$VAULT_COPY/"
}

run_case() {
  local name=$1 filter=$2 writes=$3
  if [ "$writes" = writes ]; then
    copy_vault
  fi
  rm -rf "$APP"
  echo "=== $filter ($MODE) ==="
  cargo test --offline $FLAG "$filter" -- --nocapture --test-threads=1
}

case "$ONLY" in
  build) build ;;
  search-pure) build; run_case search-pure perf_b3_search_pure readonly ;;
  search-state) build; run_case search-state perf_b3_search_state writes ;;
  editor-tabs) build; run_case editor-tabs perf_b3_editor_tabs writes ;;
  preview) build; run_case preview perf_b3_preview writes ;;
  edit-save) build; run_case edit-save perf_b3_edit_save writes ;;
  all)
    build
    run_case search-pure perf_b3_search_pure readonly
    run_case search-state perf_b3_search_state writes
    run_case editor-tabs perf_b3_editor_tabs writes
    run_case preview perf_b3_preview writes
    run_case edit-save perf_b3_edit_save writes
    ;;
  *)
    echo "unknown case: $ONLY (build|search-pure|search-state|editor-tabs|preview|edit-save|all)" >&2
    exit 2
    ;;
esac

if [ "${CLEAN:-0}" = 1 ]; then
  rm -rf "$WORK" "$VAULT_COPY" "$APP"
fi
