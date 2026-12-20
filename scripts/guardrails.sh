#!/usr/bin/env bash
# Fast, no-compile pre-push checks inspired by Darkline's scripts/guardrails.sh.
# Target: 1-2 seconds. Run from anywhere inside the repo.
#
#   scripts/guardrails.sh
#
# CI still runs the slower gates (cargo check/test, license freshness, platforms).
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

fail=0
note() { printf '  %-18s %s\n' "$1" "$2"; }
bad() { printf 'FAIL: %s\n' "$1" >&2; fail=1; }

# 1. Version must agree across Cargo.toml, CHANGELOG, AGENTS.md, and THIRD_PARTY_LICENSES.md.
VER="$(sed -n 's/^version = "\([^"]*\)"/\1/p' Cargo.toml | head -1)"
[ -n "$VER" ] || bad "Cargo.toml has no package version"
grep -q "^## v${VER} —" CHANGELOG.md || bad "CHANGELOG.md has no '## v${VER} —' section"
grep -q "Version is \`${VER}\`" AGENTS.md || bad "AGENTS.md does not say Version is \`${VER}\`"
grep -q "Root crate: \`runenote ${VER}\`" THIRD_PARTY_LICENSES.md || bad "THIRD_PARTY_LICENSES.md root crate is not runenote ${VER} (run scripts/gen_third_party_licenses.sh)"
note "version" "$VER"

# 2. Test counts quoted in README.md and AGENTS.md must agree.
R_COUNT="$(sed -n 's/.*\*\*\([0-9][0-9]*\) 个测试\*\*.*/\1/p' README.md | head -1)"
A_COUNT="$(sed -n 's/.*expect \*\*\([0-9][0-9]*\) passed\*\*.*/\1/p' AGENTS.md | head -1)"
[ -n "$R_COUNT" ] || bad "README.md has no '**N 个测试**' count"
[ -n "$A_COUNT" ] || bad "AGENTS.md has no 'expect **N passed**' count"
[ -z "$R_COUNT" ] || [ -z "$A_COUNT" ] || [ "$R_COUNT" = "$A_COUNT" ] || bad "test count mismatch: README=$R_COUNT AGENTS=$A_COUNT"
note "tests" "README=$R_COUNT AGENTS=$A_COUNT"

# 3. No unsafe code outside tests (single-crate policy).
grep -q '^#!\[deny(unsafe_code)\]' src/main.rs || bad "src/main.rs lost #![deny(unsafe_code)]"
if command -v rg >/dev/null 2>&1; then
  if rg -n '\bunsafe[[:space:]]*\{' src --glob '!acceptance_tests.rs' --glob '!smoke_tests.rs' >/dev/null 2>&1; then
    bad "unsafe block found outside test modules"
  fi
fi
note "unsafe" "deny(unsafe_code) present; none outside tests"

# 4. Deferred items must live in docs/plans.md (what / why / date / revisit condition).
[ -s docs/plans.md ] || bad "docs/plans.md is missing or empty"
note "plans" "docs/plans.md present"

# 5. Generated/artifact directories must not be tracked, and whitespace must be clean.
if git rev-parse --is-inside-work-tree >/dev/null 2>&1; then
  if git ls-files --error-unmatch target >/dev/null 2>&1; then bad "target/ is tracked"; fi
  git diff --check >/dev/null 2>&1 || bad "git diff --check reported whitespace errors"
  git diff --cached --check >/dev/null 2>&1 || bad "staged diff has whitespace errors"
fi
note "git" "no tracked target/; whitespace clean"

if [ "$fail" -ne 0 ]; then
  echo "guardrails: FAILED" >&2
  exit 1
fi
echo "guardrails: OK"
