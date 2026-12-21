# B8 跨机对比：omarchy / macmini / P16（2026-12-21）

> Lane `B8-cross-machine`，依据 `docs/PLAN-PERF-2026-12-21.md` §1、`docs/QA-REAL-v0.4.0-2026-12-20.md`、
> `docs/VAULT-ALIGN-2026-12-20.md`。
> 边界：只读真实 vault；所有命令用临时 `RUNENOTE_APP_DIR`（omarchy `/tmp/opencode/b8/omarchy-app`、
> mac `/tmp/b8-mac-app`、P16 `%TEMP%\b8-p16-app`），不读写三端真实配置；未启动/关闭任何 GUI，未杀用户已开进程；
> 只用免费模型、不跑付费网络；未改 `src/`，未 commit/push。仓库 HEAD `79e9230`。

## 1. 环境与二进制

| 机器 | OS / 内核 | CPU / 内存 | 0.4.2 二进制 | `--version` |
|---|---|---|---|---|
| omarchy | Linux 7.2.15-1-omarchy x86_64 | 8 核 / 11 GiB | `target/release/runenote`（56,216,832 B） | `RuneNote 0.4.2` |
| macmini | macOS 15.6.1（Darwin 24.6.0，arm64，Apple Silicon） | 10 核 / 16 GiB | `~/Library/Application Support/RuneNote/bin/runenote-0.4.2`（45,571,552 B） | `RuneNote 0.4.2` |
| P16 | Windows 11（NT 10.0.22631，x64） | 16 逻辑处理器 / 31.7 GiB | `C:\Users\xiebing\AppData\Roaming\RuneNote\bin\runenote-0.4.2.exe`（55,566,848 B） | `RuneNote 0.4.2` |

三机版本一致（0.4.2）。远程访问：mac `ssh macmini`；P16 `ssh p16` + PowerShell（CLI 子命令，无窗口）。

## 2. 真实库规模

| 机器 | vault | `.md` 数（精确大小写） | 备注 |
|---|---|---|---|
| omarchy | `~/notes/Obsidian` | 8,126 | 大小写不敏感计数 8,127（含 1 个 `.MD`） |
| macmini | `~/notes/Obsidian` | 8,126 | 路径集合与 omarchy 相同 |
| P16 | `C:\Users\xiebing\notes\Obsidian` | 8,129 | 90,316,557 B；Windows `-Filter *.md` 大小写不敏感，含 `.MD` |

## 3. `check-note --all --json`（只读真实库）

命令（各机临时 app_dir）：
`runenote check-note --vault <vault> --all --json`。每机 5 次，热态；P50 = 中位数，P95 = 5 样本的最近秩（即最大值）。
峰值 RSS：Linux 用 `getrusage(RUSAGE_CHILDREN).ru_maxrss`（本机无 `/usr/bin/time`）；mac 用 `/usr/bin/time -l` 的
`maximum resident set size`；P16 用 `System.Diagnostics.Process.PeakWorkingSet64`（30 ms 轮询取峰）。

| 机器 | 5 次耗时（s） | P50 | P95 | 峰值 RSS | 结果 |
|---|---|---|---|---|---|
| omarchy | 0.369 / 0.349 / 0.364 / 0.394 / 0.390 | **0.369 s** | 0.394 s | 13.2 MB | exit 0，`ok=true`，JSON 1,354,336 B |
| macmini | 0.34 / 0.33 / 0.34 / 0.33 / 0.29 | **0.33 s** | 0.34 s | 11.9–13.1 MB（冷启动首跑 1.37 s / 15.1 MB） | exit 0，8,126 文件 |
| P16 | 1.835 / 2.09 / 1.743 / 1.687 / 1.597 | **1.743 s** | 2.09 s | 12.1–14.3 MB | 成功，JSON 1,354,516 B（PowerShell 未回传 exit code，输出有效 JSON） |

说明：mac 首次运行 1.37 s 是冷启动（二进制从磁盘换入），之后稳定 ~0.33 s，与 omarchy 同量级；P16 明显更慢
（P50 约为另两机的 5 倍），但仍在 2 s 级。omarchy 用 release 二进制，故比 `QA-REAL-v0.4.0` 里 debug 的热态 1.058 s 更快，二者不可直接横向比较。

## 4. `ai-config --check` / `layout --list`（临时 app_dir）

三机均 exit 0、无错误：
- `ai-config --check`：chat/embedding/vision 三槽位读的是临时 `config.json`（空配置 → 仅 `chat` 有默认模型，key 未配置，embedding/vision 禁用并提示不会误发请求）；发送前确认=开。
- `layout --list`：均显示内置 `workbench / reading / studio`，当前 `workbench`，并提示临时目录下无 `layouts.json`、使用内置默认。
- 输出路径均为各自的临时 app_dir（`/tmp/...`、`C:\Users\xiebing\AppData\Local\Temp\b8-p16-app`），未触碰真实配置。

## 5. headless scene（`--scene home --snap`）

**三机均无法完成**（release 0.4.2，SSH 非交互上下文）：

| 机器 | 尝试 | 结果 |
|---|---|---|
| omarchy | 真实库 120 s、fixture 库 60 s，各 1 次 | 均超时，无 PNG；日志只有反复的 `no GPU … CPU renderer` 回退警告 |
| macmini | 真实库 1 次，60 s 看门狗后 kill | 超时（rc=143），无 PNG |
| P16 | 真实库 1 次，40 s 超时后 kill | 无 PNG；stderr：Dx12 `CreateSwapChainForHwnd` 校验失败 → 回退 `Microsoft Basic Render Driver (Dx12, Cpu)` |

结论：release 二进制的 `--scene` 在无显示/无 GPU 的远程会话里卡在软件渲染路径，无法产出快照，因此三机之间没有可比的 scene 耗时。
（`QA-REAL-v0.4.0` 里成功的 scene 用的是 debug 构建且有桌面会话。）按要求如实记录，未继续等待。

## 6. 免费模型 smoke（每机 ≤1 次短 prompt）

| 机器 | 网关 | 模型 id（网关实际广告） | HTTP | 耗时 | usage |
|---|---|---|---|---|---|
| omarchy | `127.0.0.1:3435` | `bj-magpie/usa-magpie/generativelanguage-googleapis/gemini-2.5-flash-lite` | **200** | **1.144 s** | prompt 8 / completion 1 / total 9 |
| macmini | `127.0.0.1:3435` | `auto/gemini-2.5-flash-lite` | **200** | **0.850 s** | 回复 `pong` |
| P16 | `192.168.1.214:3435` | — | **401**（`GET /v1/models`） | 0.068 s | **跳过**：网关要求 magpie caller key，本 lane 不读取/不暴露该 key |

本地网关为免鉴权，使用了一个假 bearer（`sk-local-smoke`），**未读取、未打印任何真实 key**，也未写入报告。
P16 因缺少（且不应暴露）caller key 而跳过，未做任何绕过。

## 7. 真实库只读指纹（操作前后）

| 机器 | 方法 | before | after | 结论 |
|---|---|---|---|---|
| omarchy | md 文件（相对路径+大小+mtime ns）+ 目录 mtime，排序后 sha256；期间跑 1 次 `check-note --all` | `1774c461…3000655` | `1774c461…3000655` | **不变** |
| macmini | 同上（mtime 秒级，mac BSD `stat`）；期间跑 1 次 `check-note --all` | `5b6c2e07…168217989` | `5b6c2e07…168217989` | **不变** |
| P16 | 只读计数：md 数 / 字节和 / 最大 LastWriteTime；期间跑 1 次 `check-note --all` | count=8129 bytes=90,316,557 maxLWT=2026-12-21T00:29:35 | 完全相同 | **不变** |

全部操作对真实 vault 只读，未新建/修改/删除任何文件或目录。

## 8. 三机库差异记录（8126 / 8126 / 8129）

- `VAULT-ALIGN-2026-12-20` 基线：三端各 8,126 篇。
- 本次实测：omarchy 8,126、macmini 8,126、P16 8,129。
- 拆解：
  1. `09-临时归档 (Temp/Archive)/技术探索/AI/目前主流垃圾佬PC配置.MD` 三机都在，但扩展名是大写 `.MD`。Linux/mac 的 `find -name '*.md'` 区分大小写不计入；Windows PowerShell `-Filter *.md` 不区分大小写计入 → P16 +1（omarchy 大小写不敏感计数为 8,127）。
  2. `daily/2026-12-20.md`、`daily/2026-12-21.md` 在 P16 存在，omarchy 当时不存在 → P16 另 +2（P16 本地/尚未同步，只读观察，未改动）。
- omarchy vs macmini 路径集合完全相同；仅 5 个文件名是 Unicode 规范化差异（mac 为 NFD、Linux 为 NFC），属同一批逻辑文件，不是内容差异。

## 9. 限制

1. 无显示/GPU，GUI 交互与 scene 截图无法在远程会话完成（见 §5）。
2. P16 的进程 exit code 未由 PowerShell 回传；RSS 为 30 ms 轮询峰值，可能略低估。
3. mac RSS 由 `/usr/bin/time -l` 给出（字节）；Linux 为 `ru_maxrss`（KB）；三机口径不完全一致，量级可用、不宜做小数点级对比。
4. 冷/热：仅 mac 明确区分冷启动（1.37 s）与热态（~0.33 s）；omarchy/P16 的 5 次均在预热后。
5. P16 未做逐文件全量指纹，只做最小的只读计数校验。
6. 单一版本（0.4.2 release）与单一库状态；P16 库当时比另两机多 2 篇 daily 笔记。
7. 未跑付费模型；P16 免费 smoke 因缺少 caller key 跳过。

## 10. 复现命令（要点）

```bash
# omarchy（临时 app_dir）
RUNENOTE_APP_DIR=/tmp/opencode/b8/omarchy-app ./target/release/runenote check-note --vault ~/notes/Obsidian --all --json
RUNENOTE_APP_DIR=/tmp/opencode/b8/omarchy-app ./target/release/runenote ai-config --check
RUNENOTE_APP_DIR=/tmp/opencode/b8/omarchy-app ./target/release/runenote layout --list

# macmini
ssh macmini 'export RUNENOTE_APP_DIR=/tmp/b8-mac-app; APP="$HOME/Library/Application Support/RuneNote/bin/runenote-0.4.2"; \
  /usr/bin/time -l "$APP" check-note --vault "$HOME/notes/Obsidian" --all --json >/dev/null'

# P16（PowerShell，无窗口 CLI）
ssh p16 'powershell -NoProfile -Command "$env:RUNENOTE_APP_DIR=\"$env:TEMP\b8-p16-app\"; \
  & \"C:\Users\xiebing\AppData\Roaming\RuneNote\bin\runenote-0.4.2.exe\" check-note --vault C:\Users\xiebing\notes\Obsidian --all --json"'

# 免费模型 smoke（假 bearer，本地免鉴权网关）
curl -s -m 60 -o /dev/null -w '%{http_code} %{time_total}\n' http://127.0.0.1:3435/v1/chat/completions \
  -H 'Content-Type: application/json' -H 'Authorization: Bearer sk-local-smoke' \
  -d '{"model":"<gateway 广告的 flash-lite 全 id>","messages":[{"role":"user","content":"Reply with the single word: pong"}],"max_tokens":8}'
```
