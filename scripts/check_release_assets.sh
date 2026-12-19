#!/usr/bin/env bash
# Check that a published RuneNote release is actually usable by the updater.
#
# Usage: bash scripts/check_release_assets.sh <version> [base-url]
#
#   <version>   release version, with or without the leading v (e.g. 0.2.1)
#   [base-url]  where the release assets are served; defaults to the GitHub
#               Release download URL for that version:
#               https://github.com/solider245/runenote/releases/download/v<version>
#
# Anonymous, read-only checks (no token, no writes):
#   1. checksums.txt and latest.json are downloadable;
#   2. latest.json is for <version> and has url + sha256 for the three updater
#      platforms (linux-x64, macos-arm64, windows-x64);
#   3. every platform asset is reachable (HEAD, falling back to GET Range 0-0;
#      HTTP 200/206 accepted, short timeouts);
#   4. checksums.txt agrees with latest.json on every sha256.
#
# Requires: curl, python3.
# Exit status: 0 when everything passes, 1 on any failure, 2 on usage errors.
#
# Examples:
#   bash scripts/check_release_assets.sh 0.2.1
#   bash scripts/check_release_assets.sh v0.2.1 https://mirror.example.com/runenote
set -euo pipefail

DEFAULT_REPO="solider245/runenote"
PLATFORMS=(linux-x64 macos-arm64 windows-x64)

usage() {
  cat <<'EOF'
Usage: bash scripts/check_release_assets.sh <version> [base-url]

Verify, anonymously and read-only, that a published RuneNote release can be
consumed by the updater: checksums.txt + latest.json exist, latest.json is for
<version> with url+sha256 for linux-x64/macos-arm64/windows-x64, the three
assets are reachable (HTTP 200/206), and checksums.txt matches latest.json.

Arguments:
  <version>   release version, with or without the leading v (e.g. 0.2.1)
  [base-url]  asset prefix; defaults to the GitHub Release for that version:
              https://github.com/solider245/runenote/releases/download/v<version>

Requires curl and python3. Makes no writes and sends no credentials.
Exit status: 0 all checks pass, 1 a check failed, 2 usage error.
EOF
}

case "${1:-}" in
  -h|--help) usage; exit 0 ;;
esac

if [ $# -lt 1 ] || [ $# -gt 2 ]; then
  usage >&2
  exit 2
fi

VERSION="${1#v}"
if [ -z "$VERSION" ]; then
  echo "error: empty version" >&2
  exit 2
fi
BASE_URL="${2:-https://github.com/${DEFAULT_REPO}/releases/download/v${VERSION}}"
BASE_URL="${BASE_URL%/}"

for cmd in curl python3; do
  command -v "$cmd" >/dev/null 2>&1 || { echo "error: $cmd is required" >&2; exit 1; }
done

TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

FAILED=0
fail() { echo "FAIL $*" >&2; FAILED=$((FAILED + 1)); }
ok() { echo "ok   $*"; }

# Short timeouts: this is a smoke check, not a bulk download.
CURL=(curl -sS -L --connect-timeout 5 --max-time 15)

http_status() { # <url> <head|range>
  local url="$1" mode="$2"
  if [ "$mode" = head ]; then
    "${CURL[@]}" -o /dev/null -w '%{http_code}' -I "$url" || true
  else
    "${CURL[@]}" -o /dev/null -w '%{http_code}' -r 0-0 "$url" || true
  fi
}

require_reachable() { # <url> <label>
  local url="$1" label="$2" code
  code="$(http_status "$url" head)"
  case "$code" in
    200|206) ok "$label ($code HEAD)"; return 0 ;;
  esac
  # Some object stores reject HEAD; a one-byte ranged GET is the fallback.
  code="$(http_status "$url" range)"
  case "$code" in
    200|206) ok "$label ($code GET 0-0)"; return 0 ;;
  esac
  fail "$label unreachable: $url (HTTP ${code:-no response})"
  return 1
}

echo "checking RuneNote v$VERSION at $BASE_URL"

CHECKSUMS_OK=0
if "${CURL[@]}" -f -o "$TMP/checksums.txt" "$BASE_URL/checksums.txt"; then
  ok "checksums.txt"
  CHECKSUMS_OK=1
else
  fail "cannot download $BASE_URL/checksums.txt"
fi

MANIFEST_OK=0
if "${CURL[@]}" -f -o "$TMP/latest.json" "$BASE_URL/latest.json"; then
  ok "latest.json"
  MANIFEST_OK=1
else
  fail "cannot download $BASE_URL/latest.json"
fi

if [ "$MANIFEST_OK" -eq 1 ]; then
  # Emit "platform<TAB>filename<TAB>sha256" for the three updater platforms.
  if python3 - "$VERSION" "$TMP/latest.json" "${PLATFORMS[@]}" > "$TMP/assets.tsv" <<'PY'; then
import json
import sys

version = sys.argv[1].lstrip("v")
manifest_path = sys.argv[2]
platforms = sys.argv[3:]

try:
    with open(manifest_path, encoding="utf-8") as f:
        manifest = json.load(f)
except (OSError, ValueError) as exc:
    sys.exit(f"cannot read {manifest_path}: {exc}")

releases = manifest.get("releases") or []
if not releases:
    sys.exit("latest.json has no releases")
release = releases[0]
manifest_version = str(release.get("version", "")).lstrip("v")
if manifest_version != version:
    sys.exit(f"latest.json version {manifest_version!r} != requested {version!r}")

assets = release.get("assets") or {}
problems = []
for platform in platforms:
    asset = assets.get(platform) or {}
    url = str(asset.get("url") or "")
    sha = str(asset.get("sha256") or "")
    if not url.startswith(("http://", "https://")):
        problems.append(f"{platform}: missing/invalid url")
        continue
    if len(sha) != 64 or any(c not in "0123456789abcdef" for c in sha.lower()):
        problems.append(f"{platform}: missing/invalid sha256")
        continue
    print(f"{platform}\t{url.rsplit('/', 1)[-1]}\t{sha.lower()}")

if problems:
    sys.exit("; ".join(problems))
PY
    ok "latest.json version is $VERSION and lists the 3 platform assets"
    while IFS=$'\t' read -r platform name sha; do
      [ -n "$platform" ] || continue
      require_reachable "$BASE_URL/$name" "$platform asset ($name)" || true
      if [ "$CHECKSUMS_OK" -eq 1 ]; then
        csum="$(awk -v n="$name" '
          { f = $2; sub(/^\*/, "", f); if (f == n) { print $1; exit } }
        ' "$TMP/checksums.txt")"
        if [ -z "$csum" ]; then
          fail "$platform: $name is missing from checksums.txt"
        elif [ "$csum" != "$sha" ]; then
          fail "$platform: sha256 mismatch for $name (checksums.txt $csum != latest.json $sha)"
        else
          ok "$platform sha256 matches latest.json ($name)"
        fi
      fi
    done < "$TMP/assets.tsv"
  else
    fail "latest.json is invalid for v$VERSION (see message above)"
  fi
fi

if [ "$FAILED" -ne 0 ]; then
  echo "$FAILED check(s) failed for v$VERSION" >&2
  exit 1
fi
echo "all release asset checks passed for v$VERSION"
