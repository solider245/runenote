#!/usr/bin/env bash
# Regenerate THIRD_PARTY_LICENSES.md from `cargo metadata` (issue #100).
#
#   scripts/gen_third_party_licenses.sh            # write THIRD_PARTY_LICENSES.md
#   scripts/gen_third_party_licenses.sh --check    # verify the committed file is current
#
# The inventory covers every package reachable from the Cargo.lock resolve graph for
# ALL targets (linux / macOS / Windows), so no platform-only dependency is missed.
# Output is deterministic: sorted by (name, version), no timestamps, no local paths.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

OUT="THIRD_PARTY_LICENSES.md"
CHECK=0
if [ "${1:-}" = "--check" ]; then
  CHECK=1
elif [ -n "${1:-}" ]; then
  echo "usage: $0 [--check]" >&2
  exit 2
fi

command -v python3 >/dev/null 2>&1 || { echo "ERROR: python3 is required" >&2; exit 1; }

META="$(mktemp)"
TARGET="$ROOT/$OUT"
if [ "$CHECK" = "1" ]; then
  TARGET="$(mktemp)"
fi
cleanup() {
  rm -f "$META"
  if [ "$CHECK" = "1" ]; then
    rm -f "$TARGET"
  fi
  return 0
}
trap cleanup EXIT

# `--locked`: fail instead of silently resolving a different dependency graph.
# No `--filter-platform`: the full cross-platform graph is what we want to list.
cargo metadata --format-version 1 --locked --manifest-path "$ROOT/Cargo.toml" > "$META"

python3 - "$META" "$OUT" > "$TARGET" <<'PY'
import json
import sys
from collections import Counter

meta = json.load(open(sys.argv[1]))
out_name = sys.argv[2]

pkgs = {p["id"]: p for p in meta["packages"]}
nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
root = meta["resolve"]["root"]
if root is None:
    root = [p["id"] for p in meta["packages"] if p["name"] == "runenote"][0]

# Breadth-first walk of the resolve graph: everything reachable from the workspace
# crate is a third-party dependency (the root crate itself is excluded below).
seen, stack = set(), [root]
while stack:
    cur = stack.pop()
    for dep in nodes[cur]["deps"]:
        pid = dep["pkg"]
        if pid not in seen:
            seen.add(pid)
            stack.append(pid)

root_pkg = pkgs[root]
deps = sorted(
    (pkgs[pid] for pid in seen if pid != root),
    key=lambda p: (p["name"].lower(), p["name"], p["version"]),
)

missing = [p for p in deps if not (p.get("license") or p.get("license_file"))]
if missing:
    for p in missing:
        print(f"ERROR: no license field for {p['name']} {p['version']}", file=sys.stderr)
    raise SystemExit(1)


def source_label(p):
    src = p.get("source") or ""
    if src.startswith("registry+"):
        return "crates.io"
    if src.startswith("git+"):
        # git+https://host/org/repo?rev=<rev>#<resolved-rev> -> org/repo @ <rev>
        body = src[len("git+"):]
        url, _, frag = body.partition("#")
        rev = frag or ""
        if "?rev=" in url:
            rev = url.split("?rev=", 1)[1].split("&", 1)[0]
        url = url.split("?", 1)[0]
        url = url.replace("https://github.com/", "").replace("http://github.com/", "")
        return f"git {url} @ {rev[:7]}" if rev else f"git {url}"
    return "path"


rows = []
for p in deps:
    rows.append(
        (
            p["name"],
            p["version"],
            p.get("license") or "(see LICENSE file in the crate)",
            source_label(p),
        )
    )

license_counts = Counter(r[2] for r in rows)
git_sources = sorted({r[3] for r in rows if r[3].startswith("git ")})

L = []
L.append("# Third-party licenses")
L.append("")
L.append(
    "RuneNote itself is licensed under **MIT** (see [LICENSE](LICENSE)). "
    "This file inventories every third-party crate that ends up in the build."
)
L.append("")
L.append("## How this file is produced")
L.append("")
L.append("```bash")
L.append("scripts/gen_third_party_licenses.sh           # regenerate this file")
L.append("scripts/gen_third_party_licenses.sh --check   # fail if it is out of date")
L.append("```")
L.append("")
L.append(
    "It is generated from `cargo metadata --format-version 1 --locked`, walking the "
    "`resolve` graph from the `runenote` crate so the list always matches `Cargo.lock`. "
    "The graph is **not** filtered by platform, so Linux-, macOS- and Windows-only "
    "dependencies are all listed. Output is sorted and contains no timestamps, so a "
    "re-run only produces a diff when dependencies actually change — `--check` is safe "
    "to use in CI."
)
L.append("")
L.append("The `License` column is the verbatim SPDX expression from each crate's "
         "`Cargo.toml` (`license` field). When a crate offers a choice (`A OR B`), "
         "RuneNote uses it under any of the listed licenses.")
L.append("")
L.append("## Summary")
L.append("")
L.append(f"- Root crate: `{root_pkg['name']} {root_pkg['version']}`")
L.append(f"- Third-party crates: **{len(rows)}**")
L.append(f"- Distinct license expressions: {len(license_counts)}")
L.append("")
L.append("| License expression | Crates |")
L.append("|---|---:|")
for expr, count in sorted(license_counts.items(), key=lambda kv: (-kv[1], kv[0])):
    L.append(f"| {expr} | {count} |")
L.append("")
if git_sources:
    L.append("Git dependencies (pinned, not from crates.io):")
    L.append("")
    for s in git_sources:
        n = sum(1 for r in rows if r[3] == s)
        L.append(f"- `{s}` — {n} crates (Rune + Rune Kit framework crates)")
    L.append("")
L.append("## Crates")
L.append("")
L.append("| Crate | Version | License | Source |")
L.append("|---|---|---|---|")
for name, version, lic, src in rows:
    L.append(f"| `{name}` | {version} | {lic} | {src} |")
L.append("")
L.append("## Where the full license texts live")
L.append("")
L.append(
    "This file is an inventory, not the license texts themselves. Each crate ships its "
    "own `LICENSE`/`LICENSE-*` file, and they are all present locally once the "
    "dependencies are fetched:"
)
L.append("")
L.append("- crates.io packages: `~/.cargo/registry/src/<registry>/<crate>-<version>/`")
L.append("- git packages (Rune / Rune Kit): `~/.cargo/git/checkouts/`")
L.append("")
L.append(
    "Referencing the upstream license files keeps this document short and avoids "
    "reproducing texts incorrectly. If you redistribute a binary built from this repo, "
    "ship these texts (and the MIT `LICENSE` for RuneNote) alongside it."
)
L.append("")
L.append(
    "If `scripts/gen_third_party_licenses.sh` ever fails with "
    "`no license field for <crate>`, that crate is missing SPDX metadata: check its "
    "license by hand, record the finding here, and file an upstream issue. Do not "
    "silently drop the crate from the inventory."
)
L.append("")
sys.stdout.write("\n".join(L))
PY

if [ "$CHECK" = "1" ]; then
  if diff -u "$ROOT/$OUT" "$TARGET" >/dev/null 2>&1; then
    echo "$OUT is up to date"
  else
    echo "$OUT is out of date — run scripts/gen_third_party_licenses.sh" >&2
    diff -u "$ROOT/$OUT" "$TARGET" >&2 || true
    exit 1
  fi
else
  echo "wrote $OUT"
fi
