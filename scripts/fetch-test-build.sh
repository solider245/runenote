#!/usr/bin/env bash
# Fetch RuneNote multi-platform test builds from GitHub Actions.
#
# These come from the `test-build` workflow: no Release, no tag, no R2 upload,
# no version bump. Each artifact is named test-build-<platform>-<short-sha>.
#
# Requires the GitHub CLI (`gh`) authenticated for the repository. Uses your
# existing gh credentials; it never prints or stores a token.
#
# `gh run download` already extracts each artifact zip into
# <out>/<run-id>/<platform>/. GitHub Actions does not preserve the executable
# bit, so this script chmod +x the Unix binaries afterwards.
set -euo pipefail

DEFAULT_REPO="solider245/runenote"
WORKFLOW="test-build.yml"
ALL_PLATFORMS=(linux-x64 macos-arm64 windows-x64)

REPO="$DEFAULT_REPO"
RUN_ID=""
SHA=""
OUT="test-builds"
WANT=()
LIST=0

usage() {
  cat <<'EOF'
Usage: scripts/fetch-test-build.sh [options]

Download RuneNote test-build artifacts (three platforms) from GitHub Actions.
No token is printed or stored; it reuses your `gh` login.

Options:
  --run <run-id>       download a specific workflow run (default: latest
                       successful run on the test-build branch)
  --sha <commit>       pick the latest successful run for this commit
                       (ignored when --run is given)
  --platform <p>       linux-x64 | macos-arm64 | windows-x64 | all
                       (repeatable; default: all)
  --out <dir>          download directory (default: ./test-builds)
  --repo <owner/repo>  repository (default: solider245/runenote)
  --list               list recent test-build runs and exit
  -h, --help           show this help

Examples:
  scripts/fetch-test-build.sh                     # latest run, all platforms
  scripts/fetch-test-build.sh --platform linux-x64
  scripts/fetch-test-build.sh --sha 88f70cb
  scripts/fetch-test-build.sh --run 1234567890 --out /tmp/rn
EOF
}

die() { echo "error: $*" >&2; exit 2; }

add_platform() {
  case "$1" in
    all) WANT+=("${ALL_PLATFORMS[@]}") ;;
    linux-x64|macos-arm64|windows-x64) WANT+=("$1") ;;
    *) die "unknown platform '$1' (linux-x64|macos-arm64|windows-x64|all)" ;;
  esac
}

while [ $# -gt 0 ]; do
  case "$1" in
    --run) [ $# -ge 2 ] || die "--run needs a value"; RUN_ID="$2"; shift 2 ;;
    --run=*) RUN_ID="${1#*=}"; shift ;;
    --sha) [ $# -ge 2 ] || die "--sha needs a value"; SHA="$2"; shift 2 ;;
    --sha=*) SHA="${1#*=}"; shift ;;
    --platform) [ $# -ge 2 ] || die "--platform needs a value"; add_platform "$2"; shift 2 ;;
    --platform=*) add_platform "${1#*=}"; shift ;;
    --out) [ $# -ge 2 ] || die "--out needs a value"; OUT="$2"; shift 2 ;;
    --out=*) OUT="${1#*=}"; shift ;;
    --repo) [ $# -ge 2 ] || die "--repo needs a value"; REPO="$2"; shift 2 ;;
    --repo=*) REPO="${1#*=}"; shift ;;
    --list) LIST=1; shift ;;
    -h|--help) usage; exit 0 ;;
    *) die "unknown argument '$1' (see --help)" ;;
  esac
done

command -v gh >/dev/null 2>&1 || die "gh (GitHub CLI) not found"

if [ "$LIST" = 1 ]; then
  rows="$(gh run list -R "$REPO" -w "$WORKFLOW" --limit 20 \
    --json databaseId,headSha,status,conclusion,createdAt \
    --jq '.[] | [.databaseId, (.headSha[0:7]), .status, (.conclusion // "-"), .createdAt] | @tsv')"
  if command -v column >/dev/null 2>&1; then
    printf '%s\n' "$rows" | column -t -s $'\t'
  else
    printf '%s\n' "$rows"
  fi
  exit 0
fi

if [ ${#WANT[@]} -eq 0 ]; then
  WANT=("${ALL_PLATFORMS[@]}")
fi

if [ -z "$RUN_ID" ]; then
  run_fields="databaseId,headSha,status,conclusion,createdAt"
  list_args=(run list -R "$REPO" -w "$WORKFLOW" --limit 30 --json "$run_fields")
  if [ -n "$SHA" ]; then
    list_args+=(--commit "$SHA")
  else
    list_args+=(--branch test-build)
  fi
  RUN_ID="$(gh "${list_args[@]}" --jq \
    '[.[] | select(.status == "completed" and .conclusion == "success")][0].databaseId // empty')"
  [ -n "$RUN_ID" ] || die "no successful $WORKFLOW run found (try --list, or pass --run)"
  echo "using run $RUN_ID"
fi

SHA_FULL="$(gh run view "$RUN_ID" -R "$REPO" --json headSha --jq '.headSha')"
[ -n "$SHA_FULL" ] || die "could not resolve headSha for run $RUN_ID"
SHORT="${SHA_FULL:0:7}"
STATUS="$(gh run view "$RUN_ID" -R "$REPO" --json status,conclusion --jq '"\(.status)/\(.conclusion // "-")"')"
echo "run $RUN_ID  commit $SHA_FULL  status $STATUS"

DEST="$OUT/$RUN_ID"
mkdir -p "$DEST"

got=0
for p in "${WANT[@]}"; do
  name="test-build-${p}-${SHORT}"
  echo "downloading $name"
  if gh run download "$RUN_ID" -R "$REPO" -n "$name" -D "$DEST/$p"; then
    got=$((got + 1))
  else
    echo "warning: artifact $name not found in run $RUN_ID" >&2
  fi
done

[ "$got" -gt 0 ] || die "no requested artifacts were downloaded"

# upload-artifact drops the executable bit; restore it for Unix binaries.
find "$DEST" -type f -name runenote -exec chmod +x {} + 2>/dev/null || true

echo
echo "downloaded $got artifact(s) to $DEST:"
find "$DEST" -maxdepth 2 -type f | sort
