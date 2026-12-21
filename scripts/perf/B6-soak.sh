#!/usr/bin/env bash
# Phase1 lane B6-soak — RuneNote 0.4.2 长稳/压力/泄漏与边界测试
#
# 红线遵守：
#   - 只读真实库（~/notes/Obsidian）；所有写入/临时产物在 /tmp
#   - vault 副本：cp -a 到 /tmp/perf-b6-vault，不 hardlink 到真库
#   - 临时 app 目录：RUNENOTE_APP_DIR=/tmp/perf-b6-app
#   - 只动 release 二进制 target/release/runenote（0.4.2），不动 src/
#   - 不 commit / 不 push；不联网付费模型（本测不涉及模型调用）
#
# 用法: ./scripts/perf/B6-soak.sh [循环次数，默认 40]
set -uo pipefail

REPO="/home/solider245/AlmaProjects/runenote"
B="$REPO/target/release/runenote"            # release 0.4.2 二进制
APP_DIR="/tmp/perf-b6-app"
VAULT="/tmp/perf-b6-vault"                    # cp -a 的真实库只读副本
EMPTY_VAULT="/tmp/perf-b6-empty-vault"
BAD_APP="/tmp/perf-b6-bad-app"
OUT="/tmp/perf-b6"
N="${1:-40}"

mkdir -p "$OUT"
export RUNENOTE_APP_DIR="$APP_DIR"

echo "[B6-soak] binary: $B ($($B --version 2>/dev/null))"
echo "[B6-soak] app_dir: $APP_DIR  vault: $VAULT ($(find "$VAULT" -name '*.md' | wc -l) 篇 md)"
echo "[B6-soak] 循环次数: $N"

# ---- 采样辅助：对给定 pid，每 50ms 采一次 RSS/Threads/FD，直到进程退出 ----
sample_proc() {
  local pid="$1" file="$2"
  while kill -0 "$pid" 2>/dev/null; do
    if [ -d "/proc/$pid" ]; then
      local rss threads fds
      rss=$(awk '/VmRSS:/{print $2}' "/proc/$pid/status" 2>/dev/null)
      threads=$(awk '/Threads:/{print $2}' "/proc/$pid/status" 2>/dev/null)
      fds=$(ls "/proc/$pid/fd" 2>/dev/null | wc -l)
      printf '%s %s %s %s\n' "$(date +%s%N)" "${rss:-0}" "${threads:-0}" "${fds:-0}" >> "$file"
    fi
    sleep 0.05
  done
}

# ---- 运行一条命令并采样：输出 desc|wall_ms|peak_rss_kb|peak_threads|peak_fds|exit ----
run_cmd() {
  local desc="$1"; shift
  local sample="$OUT/sample-$$-$RANDOM.tsv"; : > "$sample"
  local start end wall
  start=$(date +%s%N)
  timeout 30s "$@" > "$OUT/stdout.log" 2> "$OUT/stderr.log" &
  local pid=$!
  sample_proc "$pid" "$sample" &
  local spid=$!
  wait "$pid"; local exit=$?
  wait "$spid" 2>/dev/null || true
  end=$(date +%s%N)
  wall=$(( (end - start) / 1000000 ))
  local peak_rss peak_thr peak_fds
  peak_rss=$(awk 'NF>=2 && $2+0>m{m=$2+0} END{print m+0}' "$sample")
  peak_thr=$(awk 'NF>=3 && $3+0>m{m=$3+0} END{print m+0}' "$sample")
  peak_fds=$(awk 'NF>=4 && $4+0>m{m=$4+0} END{print m+0}' "$sample")
  rm -f "$sample"
  printf '%s|%s|%s|%s|%s|%s\n' "$desc" "$wall" "$peak_rss" "$peak_thr" "$peak_fds" "$exit"
}

# ================= 阶段 A：循环压力（真实库只读，release 二进制）=================
CSV="$OUT/loop.csv"
echo "iter,desc,wall_ms,peak_rss_kb,peak_threads,peak_fds,exit" > "$CSV"
echo "== 阶段 A：循环压力 (check-note --all / ai-config --check / layout --list) x $N =="
for i in $(seq 1 "$N"); do
  run_cmd "iter$i.check-note-all"   "$B" check-note --all --vault "$VAULT" --json >> "$CSV"
  run_cmd "iter$i.ai-config-check"  "$B" ai-config --check --json >> "$CSV"
  run_cmd "iter$i.layout-list"      "$B" layout --list --json >> "$CSV"
done

awk -F, 'NR>1{
  desc=$2; wall[desc]+=$3; n[desc]++; if($3+0>wmax[desc]) wmax[desc]=$3+0;
  rss[desc]+=$4; if($4+0>rmax[desc]) rmax[desc]=$4+0;
  thr[desc]+=$5; if($5+0>tmax[desc]) tmax[desc]=$5+0;
  fds[desc]+=$6; if($6+0>fmax[desc]) fmax[desc]=$6+0;
  exits[desc]=exits[desc] ($7+0!="0" ? "E" : ".")
}
END{
  printf "\n%-26s %6s %7s %7s %7s %7s %7s %s\n","desc","n","P50wall","P95wall","maxRSS","maxThr","maxFD","exits"
  # 近似 P50/P95：此处按累计/最大值口径；精确百分位见下文 sort 统计
}' "$CSV" | head -0

echo "--- per-command 壁时（ms）P50/P95/最大，峰值 RSS/KB 与异常退出 ---"
for cmd in check-note-all ai-config-check layout-list; do
  grep ",iter.*\.${cmd}," "$CSV" | awk -F, '{print $3}' | sort -n > "$OUT/wall-$cmd.txt"
  grep ",iter.*\.${cmd}," "$CSV" | awk -F, '{print $4}' | sort -n > "$OUT/rss-$cmd.txt"
  wc -l < "$OUT/wall-$cmd.txt" >/dev/null
  n=$(wc -l < "$OUT/wall-$cmd.txt")
  p50=$(awk -v k=$(($n*50/100+1)) 'NR==k{print}' "$OUT/wall-$cmd.txt")
  p95=$(awk -v k=$(($n*95/100+1)) 'NR==k{print}' "$OUT/wall-$cmd.txt")
  maxw=$(tail -1 "$OUT/wall-$cmd.txt")
  maxr=$(tail -1 "$OUT/rss-$cmd.txt")
  bad=$(grep ",iter.*\.${cmd}," "$CSV" | awk -F, '$7+0!=0{c++} END{print c+0}')
  printf '%-24s n=%-3d wall_ms P50=%-6s P95=%-6s max=%-6s  peakRSS_KB=%-8s  nonzero_exits=%s\n' \
    "$cmd" "$n" "$p50" "$p95" "$maxw" "$maxr" "$bad"
done

# RSS 趋势：首 3 次 vs 末 3 次的最大 RSS（单命令汇总，看是否有上升趋势）
echo "--- RSS 趋势（首3次最大RSS vs 末3次最大RSS，KB）---"
for cmd in check-note-all ai-config-check layout-list; do
  head -3 "$CSV" | grep ",iter.*\.${cmd}," | awk -F, '{s+=$4} END{printf "%s head3_avg=%.0f ", $0, s/3}' >/dev/null
  h=$(head -3 "$CSV" | grep ",iter.*\.${cmd}," | awk -F, '{s+=$4; c++} END{printf "%.0f", s/c}')
  t=$(tail -3 "$CSV" | grep ",iter.*\.${cmd}," | awk -F, '{s+=$4; c++} END{printf "%.0f", s/c}')
  printf '%-24s head3_avgRSS=%s KB  tail3_avgRSS=%s KB  delta=%s KB\n' "$cmd" "$h" "$t" "$((t-h))"
done

# ================= 阶段 B：写场景边界（临时副本 /tmp/perf-b6-vault，不碰真库）=====
echo "== 阶段 B：边界坏输入（临时副本，timeout 30s）=="

# B1: 空库
mkdir -p "$EMPTY_VAULT"
run_cmd "empty-vault.check-note-all" "$B" check-note --all --vault "$EMPTY_VAULT" --json

# B2: 超大文件（副本内追加 250MB 单一文件，检查是否卡死/OOM/长时间阻塞）
BIG="$VAULT/00-超大文件.md"
if [ ! -f "$BIG" ]; then
  head -c 262144000 /dev/zero | tr '\0' 'A' > "$BIG"  # 250MB ASCII，副本内，真库不动
fi
run_cmd "big-file.check-note-all" "$B" check-note --all --vault "$VAULT" --json

# B3: 非 UTF-8 文件（副本内）
BADUTF="$VAULT/00-非utf8.md"
printf '\xff\xfe\x00bad' > "$BADUTF"
run_cmd "non-utf8.check-note-all" "$B" check-note --all --vault "$VAULT" --json

# B4: 缺失文件
run_cmd "missing-file.check-note" "$B" check-note --vault "$VAULT" --json 不存在/this-note.md

# B5: 坏 config JSON（临时 app_dir，不会把坏配置写进真实配置）
mkdir -p "$BAD_APP"
printf '{ "ai": { "base_url": ' > "$BAD_APP/config.json"
run_cmd "bad-config.ai-config-check" env RUNENOTE_APP_DIR="$BAD_APP" "$B" ai-config --check --json
run_cmd "bad-config.layout-list" env RUNENOTE_APP_DIR="$BAD_APP" "$B" layout --list --json

# B6: 坏 layouts.json（临时 app_dir）
printf '{ not valid json' > "$APP_DIR/layouts.json.bak-b6" 2>/dev/null || true
cp "$APP_DIR/layouts.json" "$APP_DIR/layouts.json.bak-b6" 2>/dev/null || true
printf '{ "broken": }' > "$APP_DIR/layouts.json"
run_cmd "bad-layouts.layout-list" "$B" layout --list --json
cp "$APP_DIR/layouts.json.bak-b6" "$APP_DIR/layouts.json" 2>/dev/null || rm -f "$APP_DIR/layouts.json"

# B7: scan 受保护：check-note --all 在副本上连续 10 次，看是否有卡死/退码变异
echo "--- scan 连续 10 次（副本，看卡死/退码）---"
for i in $(seq 1 10); do
  run_cmd "scan-repeat$i" "$B" check-note --all --vault "$VAULT" --json
done

echo
echo "[B6-soak] 产出：$OUT/loop.csv , $OUT/wall-*.txt , $OUT/rss-*.txt"
echo "[B6-soak] 完成"
