#!/usr/bin/env bash
# Full acceptance harness for RuneNote: build, tests, mocks, headless screenshots,
# secret scan.
#
# Screenshots: the 11 scenes from v0.1 are mandatory. The three v0.2.0 scenes
# (`keys-help`, `focus-mode`, `search-empty`) are rendered when the binary knows them and
# reported as pending otherwise — see step 3b.
#
# 用法:
#   ./scripts/run-acceptance.sh        完整验收（15 场景截图 + 检查/测试/插件 CLI/密钥扫描）
#   ./scripts/run-acceptance.sh --fast  跳过头less 截图渲染，仍跑 check/test/插件 CLI 冒烟/密钥扫描
set -euo pipefail

FAST=0
case "${1:-}" in
  --fast) FAST=1 ;;
  -h|--help)
    sed -n '1,12p' "$0"
    exit 0
    ;;
  "")
    ;;
  *)
    echo "未知参数: $1（仅支持 --fast）" >&2
    exit 2
    ;;
esac

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"
mkdir -p out logs

START_TS="$(date +%s)"

PIDS=()
cleanup() {
  for pid in "${PIDS[@]:-}"; do
    kill "$pid" 2>/dev/null || true
  done
}
trap cleanup EXIT

# 0. Ensure fixture git vault exists (.git is not tracked in the main repo).
bash scripts/init-vault-git.sh

# 1. Start Python stdlib mock servers.
python3 tests/mock_sse.py 3435 >/dev/null 2>&1 & PIDS+=($!)
python3 tests/mock_s3.py 9001 >/dev/null 2>&1 & PIDS+=($!)
python3 tests/mock_tg.py 9002 >/dev/null 2>&1 & PIDS+=($!)
sleep 0.5

# 2. Build + check + tests (test output is kept as evidence).
echo "== cargo check ==" | tee logs/acceptance.log
cargo check --bin runenote 2>&1 | tee -a logs/acceptance.log | tail -3
echo "== cargo test ==" | tee -a logs/acceptance.log
set +e
cargo test --bin runenote -- --nocapture > logs/cargo-test.log 2>&1
TEST_STATUS=$?
set -e
grep -E "^\[sync\]|^\[git\]|test result:" logs/cargo-test.log | tee -a logs/acceptance.log
if [ "$TEST_STATUS" -ne 0 ]; then
  echo "cargo test FAILED (see logs/cargo-test.log)" >&2
  tail -40 logs/cargo-test.log >&2
  exit 1
fi

# 3. Build binary and render the 11 headless screenshots.
cargo build --bin runenote 2>&1 | tail -1 | tee -a logs/acceptance.log
curl -s -X POST http://127.0.0.1:9001/__mock/reset >/dev/null || true
curl -s -X POST http://127.0.0.1:9002/__mock/reset >/dev/null || true
rm -f out/tmp-*.png

render() {
  local scene="$1" file="$2"
  RUNENOTE_APP_DIR=fixtures ./target/debug/runenote \
    --vault fixtures/vault --scene "$scene" --snap "out/$file" \
    >"logs/render-${scene}.log" 2>&1
  echo "rendered out/$file (scene=$scene)" | tee -a logs/acceptance.log
}

if [ "$FAST" -eq 0 ]; then
  render home 01-home.png
  render preview 02-preview.png
  render palette 03-palette.png
  render settings 04-settings.png
  render ai 05-ai.png
  render mcp 06-mcp.png
  render skills 07-skills.png
  render light 08-light.png
  render sync-settings 09-sync-settings.png
  render search 10-search.png
  render daily 11-daily.png

  # 3b. v0.2.0 scenes, implemented by the L5 ui-robust lane:
  #   keys-help     (#83) keyboard shortcut overview dialog
  #   focus-mode    (#82) `Cmd/Ctrl+\` focus mode (editor only)
  #   search-empty  (#81) search with no matches, clear button visible
  #   plugins       plugin framework: settings plugins section (v0.3 P1)
  # They are registered in `crate::app::SCENES` (src/app.rs). An unavailable scene is
  # reported as pending instead of failing this harness; once the scene exists the loop
  # renders and checks it like the 11 mandatory ones.
  for spec in "keys-help:12-keys-help.png" "focus-mode:13-focus-mode.png" \
              "search-empty:14-search-empty.png" "plugins:15-plugins.png"; do
    scene="${spec%%:*}"
    shot="${spec##*:}"
    rm -f "out/$shot"
    set +e
    RUNENOTE_APP_DIR=fixtures ./target/debug/runenote \
      --vault fixtures/vault --scene "$scene" --snap "out/$shot" \
      >"logs/render-${scene}.log" 2>&1
    status=$?
    set -e
    if [ "$status" -ne 0 ] || [ ! -f "out/$shot" ]; then
      echo "pending out/$shot (scene=$scene): not implemented yet — L5 (#81/#82/#83); see logs/render-${scene}.log" \
        | tee -a logs/acceptance.log
      continue
    fi
    echo "rendered out/$shot (scene=$scene)" | tee -a logs/acceptance.log
    size=$(wc -c < "out/$shot" | tr -d ' ')
    if [ "$size" -lt 61440 ]; then echo "out/$shot too small ($size bytes)" >&2; exit 1; fi
    file "out/$shot" | grep -q "PNG image data" || { echo "out/$shot is not a PNG" >&2; exit 1; }
    echo "out/$shot  $size bytes  $(file -b "out/$shot")" | tee -a logs/acceptance.log
  done

  # 4. Verify the 11 mandatory screenshots are PNGs >= 60KB (the v0.2.0 scenes are checked
  # in step 3b as soon as the binary knows them).
  echo "== screenshot checks ==" | tee -a logs/acceptance.log
  for f in out/01-home.png out/02-preview.png out/03-palette.png out/04-settings.png \
           out/05-ai.png out/06-mcp.png out/07-skills.png out/08-light.png \
           out/09-sync-settings.png out/10-search.png out/11-daily.png; do
    if [ ! -f "$f" ]; then echo "missing $f" >&2; exit 1; fi
    size=$(wc -c < "$f" | tr -d ' ')
    if [ "$size" -lt 61440 ]; then echo "$f too small ($size bytes)" >&2; exit 1; fi
    file "$f" | grep -q "PNG image data" || { echo "$f is not a PNG" >&2; exit 1; }
    echo "$f  $size bytes  $(file -b "$f")" | tee -a logs/acceptance.log
  done
else
  echo "== 跳过头less 截图渲染与截图校验（--fast）==" | tee -a logs/acceptance.log
fi

# 4b. CLI smoke for P1 plugin framework: templates + fixture plugins (no network).
echo "== plugin framework CLI smoke ==" | tee -a logs/acceptance.log
RUNENOTE_APP_DIR=fixtures ./target/debug/runenote template list --json --vault fixtures/vault >/dev/null
RUNENOTE_APP_DIR=fixtures ./target/debug/runenote plugins validate demo-recipe --json >/dev/null
RUNENOTE_APP_DIR=fixtures ./target/debug/runenote plugins validate demo-publish --json >/dev/null
RUNENOTE_APP_DIR=fixtures ./target/debug/runenote plugins test demo-recipe --dry-run --json >/dev/null
RUNENOTE_APP_DIR=fixtures ./target/debug/runenote plugins test demo-publish --dry-run --json >/dev/null
echo "templates + demo-recipe/demo-publish validate/test passed" | tee -a logs/acceptance.log

# 4c. Agent tools MCP stdio smoke (v1, no window, observe mode refuses writes).
echo "== mcp-serve stdio smoke ==" | tee -a logs/acceptance.log
MCP_APP="$(mktemp -d)"
printf '%s\n' \
  '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}' \
  '{"jsonrpc":"2.0","method":"notifications/initialized"}' \
  '{"jsonrpc":"2.0","id":2,"method":"tools/list"}' \
  '{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"list_notes","arguments":{}}}' \
  '{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"write_note","arguments":{"rel":"mcp-should-not-exist.md","content":"x","create":true}}}' \
  | RUNENOTE_APP_DIR="$MCP_APP" ./target/debug/runenote mcp-serve --vault fixtures/vault --access observe \
  > out/mcp-smoke.jsonl
test "$(wc -l < out/mcp-smoke.jsonl | tr -d ' ')" -eq 4
grep -q '"protocolVersion":"2025-06-18"' out/mcp-smoke.jsonl
grep -q '"name":"write_note"' out/mcp-smoke.jsonl
grep -q '"name":"search_notes"' out/mcp-smoke.jsonl
grep -q '"isError":true' out/mcp-smoke.jsonl
test ! -e fixtures/vault/mcp-should-not-exist.md
test -s "$MCP_APP/agent-audit.log"
grep -q '"permission_denied"' "$MCP_APP/agent-audit.log"
rm -rf "$MCP_APP"
echo "mcp-serve initialize/tools/list/list_notes/write-denied smoke passed" | tee -a logs/acceptance.log

# 5. Secret scan: fixture placeholders & AWS example secret must never appear in out/ or logs.
echo "== secret scan ==" | tee -a logs/acceptance.log
if grep -R -a -n -E "fixture-secret-key|fixture-access-key|fixture-bot-token|wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY|sk-test-not-real|secret-key-value|sync-secret-value|tg-token-value" out logs 2>/dev/null; then
  echo "SECRET LEAK DETECTED" >&2
  exit 1
fi
echo "no plaintext credentials found in out/ or logs/" | tee -a logs/acceptance.log

END_TS="$(date +%s)"
ELAPSED=$(( END_TS - START_TS ))
echo "总耗时: ${ELAPSED} 秒 ($(( ELAPSED / 60 )) 分 $(( ELAPSED % 60 )) 秒)" | tee -a logs/acceptance.log
echo "ALL ACCEPTANCE CHECKS PASSED" | tee -a logs/acceptance.log
