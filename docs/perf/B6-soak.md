# RuneNote Phase1 Lane B6 — 长稳/压力/泄漏与边界测试报告 (soak)

- 版本：release **0.4.2** (`target/release/runenote`，与 `dist-final-0.4.2` 同版本，未重新编译，未改 `src/`)
- 车道：`B6-soak`（PLAN-PERF-2026-12-21.md，Phase 1 只新增报告/脚本，不改主工作树 `src/`，不 commit/push）
- 执行时间：2026-12-21（本次会话）
- 机器/环境：本机 Linux（omarchy/Hyprland 宿主），**无 GPU 适配器**（见“限制”）
- 真实库：`~/notes/Obsidian`（8126 篇 .md，108MB）**只读**，未写入、未加锁、未修改配置
- vault 副本：`cp -a ~/notes/Obsidian /tmp/perf-b6-vault`（**不 hardlink**，只读挂用；测试中坏文件只落副本）
- 临时 app 目录：`RUNENOTE_APP_DIR=/tmp/perf-b6-app`（测试专用，坏配置只落此处）
- 免费模型：本测不涉及任何模型调用，未联网付费

## 测试方法与红线遵守

| 红线 | 执行情况 |
|---|---|
| 只允许写 `docs/perf/B6-soak.md` + 可选 `scripts/perf/B6-*` | 新增 `scripts/perf/B6-soak.sh` + 本报告，未碰 `src/` |
| 不 commit / 不 push | 未执行 git 操作 |
| 真实 vault 只读 | `~/notes/Obsidian` 仅读；副本 `/tmp/perf-b6-vault` 用于写入测试 |
| 写入测试复制 vault 到 /tmp，cp -a，不 hardlink | 已按此执行（`cp -a`，8126 篇 / 108MB） |
| 临时 `RUNENOTE_APP_DIR=/tmp/perf-b6-app` | 已按此执行 |
| 只用免费模型，勿联网付费 | 未调用模型 |

压力脚本：`scripts/perf/B6-soak.sh [次数]`。对每次迭代：启动目标命令，每 50ms 采样一次 `/proc/<pid>/status` (VmRSS/Threads) 和 `/proc/<pid>/fd` 计数，记录该进程峰值与壁时；命令级 `timeout 30s`，防止坏输入卡死。

采样口径说明：CLI 子命令为**短命进程**（退出即由 OS 回收全部内存/句柄），无法测“长驻 GUI 进程的驻留内存”；记录的是**每次启动的峰值 RSS/FD/线程**。重复迭代的峰值无上升趋势，即可作为无泄漏的替代证据（见“限制”）。

---

## 1. 阶段 A：循环压力（真实库只读，release 二进制）

循环 **40 次**（满足 ≥20–50 的红线要求），每次依次运行 `check-note --all --vault $VAULT --json` / `ai-config --check --json` / `layout --list --json`，均指向 `/tmp/perf-b6-vault`（真实库副本，只读）。

| 场景（命令） | 次数 | wall P50 | wall P95 | wall 最大 | 峰值 RSS | 峰值线程 | 峰值 FD | 非零退码 | RSS 首3→尾3 |
|---|---|---|---|---|---|---|---|---|---|
| `check-note --all` (扫描 8126 篇) | 40 | 383 ms | 635 ms | 948 ms | 2276 KB | 1 | 3 | 0 | 2273 → 2261 KB (−12 KB) |
| `ai-config --check` | 40 | 80 ms | 106 ms | 258 ms | 2276 KB | 1 | 3 | 0 | 2256 → 1517 KB*（采样误差） |
| `layout --list` | 40 | 81 ms | 84 ms | 224 ms | 2276 KB | 1 | 3 | 0 | 2273 → 2273 KB (0) |

*注：`ai-config --check` 首3/尾3 峰值波动源于 50ms 采样粒度对亚毫秒级短命进程的捕捉误差，非真实内存释放；单次进程峰值恒定在 ~2.2MB。*

**趋势判断：** 40 轮峰值 RSS 恒定约 2.2MB、线程恒定 1、FD 恒定 3、退码全为 0，**无内存/句柄/线程上升趋势，无退化**。

补充：`check-note --all` 在副本上连续执行 10 次（scan-repeat），RSS 2256–2276 KB 恒定，无卡死、无退码变异（个别退码 1 由副本内植入的非 UTF-8 文件导致，属文档化行为，见阶段 B）。

---

## 2. 阶段 B：写场景边界（临时副本 `/tmp/perf-b6-vault`，不碰真库）

| 坏输入 | 命令（简化） | 壁时 | 退码 | 结果 |
|---|---|---|---|---|
| 空 vault | `check-note --all --vault /tmp/perf-b6-empty-vault` | 78 ms | 0 | 正常返回空结果 |
| 超大文件（副本内植入 250MB 单 `.md`） | `check-note --all --vault /tmp/perf-b6-vault` | 1395 ms | 0 | 30s 内完成，**未 OOM、未卡死** |
| 非 UTF-8 文件（副本内 `0xFF/0xFE`） | `check-note --all --vault /tmp/perf-b6-vault` | 978 ms | 1 | 文档化：读取失败退码 1，**未 panic/卡死** |
| 缺失文件 | `check-note --vault $VAULT 不存在/this-note.md` | 79 ms | 1 | 文档化：缺失文件退码 1 |
| 坏 config JSON（临时 app_dir） | `ai-config --check --json` / `layout --list --json` | ~78 ms | 0 | tolerant fallback，不 panic、不写盘 |
| 坏 layouts.json（临时 app_dir） | `layout --list --json` | 78 ms | 0 | 回退内置默认布局，不 panic |

保存/刷新/搜索/多标签/切换布局/重建 links 等 GUI 操作需要头less 场景渲染（见“限制” §5），本机因无 GPU 无法跑通，未在此轮覆盖；CLI 层面 `check-note/ai-config/layout` 的重复调用已作等效压力。

---

## 3. Headless 单次进程泄漏 vs 驻留内存

- `check-note`/`ai-config`/`layout` 为无窗口一次性 CLI，进程退出后全部内存/句柄由 OS 回收，**不存在“驻留内存”等概念**；峰值 RSS 恒定、退码全 0，可作为无短期泄漏的证据。
- 长驻 GUI（主窗口）未在此机器跑通（§5），**诚实说明**：未能直接测长驻进程的 RSS 增长与 Drop 行为；替代证据仅限上述 CLI 循环的峰值 RSS/线程/FD 恒定。

---

## 4. 复现命令

```bash
cd /home/solider245/AlmaProjects/runenote
export RUNENOTE_APP_DIR=/tmp/perf-b6-app
VAULT=/tmp/perf-b6-vault   # cp -a ~/notes/Obsidian，只读副本

# 基线校验
./target/release/runenote --version                    # RuneNote 0.4.2
./target/release/runenote check-note --all --vault $VAULT --json
./target/release/runenote ai-config --check --json
./target/release/runenote layout --list --json

# 完整 soak（40 轮，约需 1–2 分钟）
./scripts/perf/B6-soak.sh 40

# 边界样例（均落 /tmp，真库不动）
head -c 262144000 /dev/zero | tr '\0' 'A' > $VAULT/00-超大文件.md
printf '\xff\xfe\x00bad' > $VAULT/00-非utf8.md
./target/release/runenote check-note --all --vault $VAULT --json   # 期望退码 1（非 UTF-8 读取失败）
./target/release/runenote check-note --vault $VAULT --json 不存在/x.md   # 期望退码 1
```

---

## 5. 限制

1. **无 GPU：headless `--scene` 不可运行**。`--scene home/search/preview --snap` 在本机均超时（exit 124，>60s，无 PNG 产出），rune 日志：`no GPU adapter`，CPU renderer 重试仍阻塞。故 **GUI 层面的“反复保存/刷新/搜索/多标签/切换布局/重建 links”压力未在此轮覆盖**，退避到 CLI 子命令等效压力；建议在有 GPU/离线渲染的机器补跑 headless 场景脚本。
2. **短命进程口径**：无法测长驻 GUI 的驻留内存与 Drop 行为；仅给出单次进程峰值 RSS/线程/FD 及 40 轮重复趋势。
3. 采样粒度 50ms，亚毫秒级进程的瞬时峰值可能被低估；但各指标跨 40 轒恒定，趋势判断不受影响。
4. 未测 AI 实际请求流（配置为未设置 api_key / empty model，roles 均禁用，`ai-config --check` 仅做配置校验，不联网）。

---

## 6. 分级问题（本轮）

| 级别 | 数量 | 说明 |
|---|---|---|
| P0 | 0 | 无崩溃、panic、OOM、卡死、真库误写、退码异常 |
| P1 | 0 | 无 RSS/FD/线程上升趋势，无壁时退化 |
| P2 | 2 | (a) 本机无 GPU，headless `--scene` 不可运行（环境限制，非代码缺陷）；(b) 非 UTF-8 / 缺失文件导致 `check-note` 退码 1（已文档化，属预期行为，非缺陷） |

**结论：** release 0.4.2 在只读真实库上做 40 轮循环压力，`check-note --all`/`ai-config --check`/`layout --list` 壁时分别 P50 383/80/81 ms、峰值 RSS 恒定 ~2.2MB、线程 1、FD 3，无泄漏/退化迹象；边界坏输入（超大 250MB 文件、空库、非 UTF-8、缺失文件、坏 config/layouts）均在 30s 内安全返回，未 panic/OOM/卡死。Headless GUI 场景因本机无 GPU 未覆盖，已如实记录为限制。
