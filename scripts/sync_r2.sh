#!/bin/sh
# Upload one packed RuneNote release (the dist/ directory produced by pack_release.py)
# to the public R2 mirror bucket used as `update.url`.
#
# Usage:
#   scripts/sync_r2.sh <dist-dir> [bucket]
#
# Requires `wrangler` and CLOUDFLARE_API_TOKEN / CLOUDFLARE_ACCOUNT_ID in the environment.
set -eu

DIST="${1:?usage: scripts/sync_r2.sh <dist-dir> [bucket]}"
BUCKET="${2:-runenote-release}"

if [ ! -f "$DIST/latest.json" ]; then
  echo "missing $DIST/latest.json — run scripts/pack_release.py first" >&2
  exit 1
fi

for f in "$DIST"/*; do
  [ -f "$f" ] || continue
  name="$(basename "$f")"
  case "$name" in
    *.json) ct=application/json ;;
    *.txt) ct=text/plain ;;
    *) ct=application/octet-stream ;;
  esac
  echo "uploading $name -> r2://$BUCKET/$name"
  wrangler r2 object put "$BUCKET/$name" --file "$f" --remote --content-type "$ct" >/dev/null
done
echo "done: $(ls "$DIST" | wc -l | tr -d ' ') object(s) in $BUCKET"
