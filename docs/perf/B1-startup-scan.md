# B1 · 启动 / 冷热扫描 / CLI / 内存 / 首场景（2026-12-21）

- 机器：omarchy（Linux，Hyprland 会话在跑），Intel Xeon E5-2698B v3 @ 2.00GHz，8 vCPU，11.8GB RAM，无 Vulkan 驱动（无 GPU）。
- 版本：RuneNote 0.4.2，基线 commit `38fec09`（main，工作区 HEAD `79e9230` 仅多 performance 计划文档）。
- 二进制：`target/release/runenote`（54MB，5 个动态库）。
- 真实库：`~/notes/Obsidian`，`check-note --all --json` 与 `find` 均为 **8126 篇 .md**（86.1MB），vault 共 8256 个文件 / 108MB，21 个顶层目录；md 大小 p50 7.4KB / p95 30.3KB / p99 69.3KB / max 455KB。
- 测量工具：`scripts/perf/B1-measure.py`（本 lane 新增）：`os.wait4` 取每次子进程 wall / CPU / `ru_maxrss`，`{run}` 占位符让每次重复用独立 app dir 与日志。
- 统一环境：`RUNENOTE_APP_DIR=/tmp/perf-b1-*/app`（临时配置，`update.enabled=false`、`sync.enabled=false`、`git.auto_commit=false`），真实 vault 只传 `--vault`。

## 结论摘要

### P0（阻断）
无。没有崩溃、数据风险或完全不可用的核心路径。

### P1（高影响）
1. **冷读取全库是热缓存的 ~12 倍：`check-note --all` 冷 4.1–4.3s vs 热 0.34–0.36s。** 冷跑 CPU 只有 ~1.2s，其余 ~2.9s 在等 I/O；8126 个文件被整篇读取（strace：8289 次 `openat`、16259 次 `read`、16540 次 `statx`）。`check-note` 只为看 frontmatter `kind` 却读完整正文，这是任何“读正文”的启动/首开路径的冷启动下限。
2. **GUI 启动到扫描完成约 0.87–2.86s（真实库，5 次），空库也要 0.86–1.66s。** 空库扫描 0ms，说明这段时间主要是窗口/CPU 软件渲染/帧调度，而不是扫描。8k 篇时日志中的 scan 仅 0.23–1.21s。该机器没有 GPU，实际用户机器（有 GPU）会不同，但本机启动地板 ~1s 是真实的。
3. **headless 场景模式在无 GPU 环境不可用**：`--scene home --snap` 跑 120s 超时、`--scene search --snap` 跑 20s 超时，均无 PNG；stderr 反复 `no GPU: No suitable graphics adapter found; noop not requested, vulkan drivers/libraries could not be loaded ...`，随后停留在 CPU renderer。CI/无人值守基准会卡住。

### P2（中低）
1. **`scan N notes in M ms` 不是纯扫描耗时**：`state.rs:2898-2933` 在增量扫描（每帧 budget）完成时才记录，从开始到安装的 wall 时间含等帧；冷跑（fadvise）反而比热跑快（中位 425ms vs 837ms），空库 wall ~1s 而 scan 0ms，均证明此点。建议日志分列“纯 scan CPU”和“到安装的 wall”。
2. **启动路径重复遍历 vault**：`step_vault_scan` 完成后先 `scan_signature(root)` 再 `refresh_search()`；`scan_signature` 又完整 `read_dir` + `metadata` 每个 .md（`state.rs:7686-7723`），等于同一批元数据再 stat 一遍。可直接复用扫描结果。
3. **CLI 启动地板 ~20.8ms / 17.5MB RSS**（`--version`、`ai-config --check`、`layout --list --json` 都一样；CPU 仅 2–5ms）。对 CLI 可接受，但 54MB 二进制 + 动态链接的固定成本值得留意。
4. GUI 启动 RSS：空库 p50 63.6MB → 8126 篇 77.6MB（最大 81MB）；`check-note` 恒为 17.5–18.0MB。当前无泄漏证据，交给 B6 长稳复核。

## 测量结果

### 1) CLI 启动（n=10，临时 app_dir）

| 命令 | wall min / p50 / p95 / max (ms) | CPU p50 (ms) | 峰值 RSS |
|---|---|---|---|
| `--version` | 20.5 / 21.1 / 162.9 / 162.9 | 3.2 | 17.5MB |
| `ai-config --check` | 20.6 / 20.7 / 93.7 / 93.7 | 4.8 | 17.7MB |
| `layout --list --json` | 20.7 / 20.9 / 280.5 / 280.5 | 2.0 | 17.5MB |

n=10 时 p95 被主机负载（load average ~3，其他用户进程）拉出 87–280ms 的调度离群值；CPU 时间始终 2–5ms，中位 wall 稳定在 ~21ms。

### 2) 真实库 `check-note --all`（8126 篇，只读）

| 场景 | 各次 wall (ms) | 中位 | CPU 中位 | 峰值 RSS |
|---|---|---|---|---|
| 首次（未知缓存） | 4059.9 | 4059.9 | 1296 | 17.4MB |
| 热（随后 2 次） | 364.2 / 344.5 | 354 | 357 | 17.5MB |
| 冷（`posix_fadvise(DONTNEED)` 后，3 次） | 4079.7 / 4143.4 / 4344.1 | 4143 | 1207 | 18.0MB |
| 热 + stdout 到 /dev/null | 324.7 / 353.4 / 362.1 | 353 | 333 | 17.8MB |

- 冷/热差 12 倍；热跑 CPU ~357ms（≈240MB/s 单线程处理 86MB）。
- 输出 8126 行到文件 vs /dev/null 只差 ~10ms：写日志不是瓶颈。
- 冷跑用 fadvise 定向逐文件丢干净页缓存（无 sudo，未执行 `drop_caches`）。目录项/inode 仍可能缓存，因此真实“开机后首次”只会更差。

### 3) GUI 启动（真实库，临时 app_dir，截到 `scan ...` 日志行）

| 场景 | wall min / p50 / max (ms) | 日志 scan (ms) | 峰值 RSS |
|---|---|---|---|
| 真实库 热（5 次） | 871.8 / 1250.1 / 2862.5 | 837, 571, 1060, 1207, 813 | 76.9–81.0MB |
| 真实库 冷（fadvise，5 次） | 494.3 / 897.7 / 1582.3 | 1053, 800, 425, 231, 229 | 75.8–77.2MB |
| 空 vault（2 次） | 858.5 / 1258.8 / 1659.1 | 0, 0 | 62.3–65.0MB |

日志证据（`/tmp/perf-b1-work/app-gui-*/runenote.log`）：

```
2026-12-21 02:06:09 启动 RuneNote 0.4.2 (pid 1173491)，应用目录 /tmp/perf-b1-work/app-gui-0
2026-12-21 02:06:10 scan 8126 notes in 996 ms
2026-12-21 02:06:41 scan 8126 notes in 837 ms
2026-12-21 02:07:15 scan 8126 notes in 229 ms
```

- 冷跑不比热跑慢：扫描只 walk 目录 + stat，不读正文，fadvise 丢正文页缓存对它无效；数值波动来自帧调度和主机负载。
- 日志 scan 是“scan_started → 安装”的 wall（含分帧等待），不是纯 CPU；见 P2-1。
- 空库 floor：扫描 0ms 时 wall 仍 0.86–1.66s，是窗口/CPU 渲染/首帧成本。

### 4) 临时 vault 扩展曲线（100 / 1000 / 8000 篇，真实库副本，/tmp = tmpfs）

| 篇数 | `check-note --all` 各次 wall (ms) | GUI 日志 scan (ms) | GUI wall 到日志 (ms) | GUI RSS |
|---|---|---|---|---|
| 0 | – | 0 / 0 | 858.5 / 1659.1 | 62.3–65.0MB |
| 100 | 300.0 / 21.1 / 21.4 | 0 / 0 | 819.8 / 1213.8 | 69.8–73.7MB |
| 1000 | 83.1 / 61.6 / 81.3 | 23 / 9 | 429.1 / 865.0 | 65.2–68.0MB |
| 8000 | 678.5 / 506.5 / 1152.5 | 897 / 675 | 1701.5 / 1794.1 | 77.2–77.4MB |

- `check-note` CPU 约 0.04ms/篇，近似线性（8000 篇 CPU 中位 326ms，与真实 8126 篇热跑的 357ms 一致）。
- 100 篇的首次 300ms 疑似 inode/目录冷（未单独取证）；随后 21ms 就是进程启动地板。
- **限制**：`/tmp` 是 tmpfs（RAM），fadvise 无法模拟磁盘冷读，所以这张表只代表解析/扫描的 CPU 曲线；真实磁盘冷热见第 2、3 节。8000 篇 wall 抖动大（506–1152ms），CPU 稳定。

### 5) 场景 / 首场景（被环境阻塞）

| 命令（临时 app_dir，`--vault` 指向 /tmp 副本） | 结果 |
|---|---|
| `--scene home --snap /tmp/perf-b1-smoke/snap/home.png` | 120s 超时（exit 124），无 PNG |
| `--scene search --snap /tmp/perf-b1-work/snap/search.png` | 20s 超时（exit 124），无 PNG |

stderr：`rune: no GPU: no GPU adapter: No suitable graphics adapter found; noop not requested, vulkan drivers/libraries could not be loaded, metal not requested, dx12 not requested, gl not requested, webgpu not requested` → `the window stays on the CPU renderer for now (try N of 3)`。普通 GUI 在 CPU renderer 上能跑（第 3 节），但 headless 截图路径要求 GPU device，无 GPU 时不完成。首场景耗时/RSS 因此无法在本机测得，需在有 GPU 的机器（B8）补测。

## 只读安全证明

测量前后对真实库做全量指纹（相对路径 + size + mtime）：

```
find ~/notes/Obsidian -type f -printf '%P\t%s\t%T@\n' | sort | sha256sum
before: e3b596100340478d5c80d4392238f58c3661e448c8e80dc09fb3371fd76c7edf
after:  e3b596100340478d5c80d4392238f58c3661e448c8e80dc09fb3371fd76c7edf   (diff 为空)
```

- 真实 `~/.config/runenote` 在 01:55 之后没有任何文件被修改（`find ~/.config/runenote -newermt ...` 为空）。
- 所有 GUI/CLI 跑次均显式 `RUNENOTE_APP_DIR=/tmp/perf-b1-*`；GUI 在临时 app dir 写入 `config.json`、`lock`、`runenote.log`（已核对），未触碰真实配置。
- 未执行 sudo / `drop_caches`；未写真实 vault；未 commit / push。

## 复现

```bash
cd /home/solider245/AlmaProjects/runenote
# 1) 临时 app 配置（update/sync/git 全关）+ 真实库指纹
find ~/notes/Obsidian -type f -printf '%P\t%s\t%T@\n' | sort | sha256sum

# 2) CLI 启动（10 次）
RUNENOTE_APP_DIR=/tmp/perf-b1-work/app-cli \
  python3 scripts/perf/B1-measure.py --label cli-version --repeats 10 -- ./target/release/runenote --version

# 3) 真实库 check-note：热跑
RUNENOTE_APP_DIR=/tmp/perf-b1-work/app-cn \
  python3 scripts/perf/B1-measure.py --label check-note-all-warm --repeats 3 --timeout 300 -- \
  bash -c 'exec ./target/release/runenote check-note --all --vault /home/solider245/notes/Obsidian > /tmp/perf-b1-work/out/cn-warm.txt 2>&1'

# 4) 真实库 check-note：冷跑（fadvise 丢页缓存，无 sudo）
RUNENOTE_APP_DIR=/tmp/perf-b1-work/app-cn \
  python3 scripts/perf/B1-measure.py --label check-note-all-cold --repeats 3 --timeout 300 \
  --drop-cache /home/solider245/notes/Obsidian -- \
  bash -c 'exec ./target/release/runenote check-note --all --vault /home/solider245/notes/Obsidian > /tmp/perf-b1-work/out/cn-cold.txt 2>&1'

# 5) GUI 启动扫描（截日志行后终止；每次独立 app dir）
python3 scripts/perf/B1-measure.py --label gui-real-warm --repeats 5 --timeout 90 \
  --until-file '/tmp/perf-b1-work/app-gui-{run}/runenote.log' --until-regex 'scan [0-9]+ notes in' -- \
  bash -c 'd=/tmp/perf-b1-work/app-gui-{run}; rm -rf "$d"; mkdir -p "$d"; cp /tmp/perf-b1-work/app-template/config.json "$d"/; export RUNENOTE_APP_DIR="$d"; exec ./target/release/runenote --vault /home/solider245/notes/Obsidian > /tmp/perf-b1-work/out/gui-{run}.out 2>&1'

# 6) 临时 vault 副本（100/1000/8000）见 /tmp/perf-b1-work/vaults；场景复现：
RUNENOTE_APP_DIR=/tmp/perf-b1-work/app-scene timeout 20 ./target/release/runenote \
  --vault /tmp/perf-b1-work/vaults/v100 --scene search --snap /tmp/perf-b1-work/snap/search.png
```

原始 JSON：`/tmp/perf-b1-work/out/*.json`；GUI 日志：`/tmp/perf-b1-work/app-*/runenote.log`。

## 限制

- 无 `/usr/bin/time`，用 `os.wait4`（wall、utime+stime、`ru_maxrss`）替代 `time -v`。
- 无 GPU/Vulkan，场景截图全部阻塞；首场景耗时/内存缺失。
- `/tmp` 为 tmpfs，临时 vault 曲线不能代表磁盘冷读；真实库的冷/热数据来自 fadvise 定向丢页缓存（非 sudo drop_caches）。
- 主机 load average ~3 且用户会话在跑，wall 的抖动（尤其 GUI）很大；n=3–5 时 P95 近似 max，报告以中位/区间为主。
- 单次 GUI 测量需在真实显示会话短暂开窗（只读真实库），已按 ~1–3s 截断。
- 跨机复核（有 GPU 的 macmini / P16）留给 B8。
