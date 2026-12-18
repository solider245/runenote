#!/usr/bin/env bash
# Recreate fixtures/vault-git/.git (the .git directory is ignored by the main repo).
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
VG="$ROOT/fixtures/vault-git"
if [ ! -d "$VG/.git" ]; then
  git -C "$VG" init -q -b main
  git -C "$VG" config user.email "runenote@example.invalid"
  git -C "$VG" config user.name "RuneNote Fixture"
  git -C "$VG" add -A
  git -C "$VG" commit -q -m "fixture: initial vault"
fi
