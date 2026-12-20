# BENCH 真实语料（v0.3.7 L2 `real-bench`，2026-12-20）

> 语料：`~/notes` 只读镜像（hardlink）到 `~/AlmaProjects/runenote-bench/vault`。
> 二进制：已安装 release `~/.config/runenote/bin/runenote-0.3.5`；另用 `target/debug/runenote`（0.3.6）做场景交叉验证并明确标注。
> 脚本：[`scripts/bench-real-vault.py`](../scripts/bench-real-vault.py)（纯 Python 标准库）。
> 本报告所有数字都来自本次真实运行，没有估算或编造；失败和跳过项如实写明。

## 1. 结论（TL;DR）

- 8314 篇 / 92,681,629 B（88.4 MiB）的 `.md` 全部以 hardlink 镜像成功：**8314/8314 inode 一致，nlink 均为 2**，镜像 1.29 s；源文件签名（大小 + mtime，8314 个）运行前后完全一致。
- **release 0.3.5 的 headless 场景在本机无法完成**：`home` / `search` 各跑 2 次，全部在 60 s 超时被杀（exit -9），没有 PNG、没有 `first frame`。空 vault、release 0.3.4、多种环境变量都复现，而同一 vault 上 debug 0.3.6 正常出图。这是本次最重要的限制，见 §5.1。
- release 0.3.5 的 `check-note --all`：8314 个文件、0 条 hint，两次 372.7 ms / 7,093.3 ms（方差极大），峰值 RSS 54.4 MB。
- 本地临时 Hub：首轮 **8314 篇全部上传，57.4 s**（内部 `duration_ms` 57,385）；无变更第二轮 **1.07 s**。`serve` 峰值 RSS 292.4 MB，Hub 数据 94.7 MiB。
- AI HTTP 冒烟：免费模型 `...intellect-4:free` 返回 **HTTP 200，9.57 s**，正文 `1+1等于2。` 非空；没有 429。这只是 HTTP 冒烟，不等于 GUI 全链路。

## 2. 机器与二进制

| 项 | 值 |
|---|---|
| 主机 / 系统 | `omarchy` · Omarchy · Linux 7.2.15-1-omarchy · x86_64 |
| CPU | Intel Xeon E5-2698B v3 @ 2.00 GHz，8 vCPU |
| 内存 | 12,435,533,824 B（约 11.6 GiB） |
| 显示环境 | Wayland（Hyprland，`WAYLAND_DISPLAY=wayland-1`），无可用 GPU，Rune 回退 CPU 渲染 |
| 基准二进制 | `~/.config/runenote/bin/runenote-0.3.5`，55,905,088 B（53.3 MiB），mtime 2026-12-20 11:56:38 +0800，`RuneNote 0.3.5` |
| 交叉验证二进制 | `target/debug/runenote`，873,636,736 B（833.2 MiB），`RuneNote 0.3.6` |
| Python | 3.14.8 |
| 临时目录 | `tempfile.gettempdir()` = `/home/solider245/.config/alma/scratch` |

`/usr/bin/time` 在本机不存在，因此脚本用 `os.wait4()` 的 `ru_maxrss` 采集每个子进程的峰值 RSS，用 `time.perf_counter()` 计墙钟；长驻 `serve` 进程用 `/proc/<pid>/status` 的 `VmHWM`。

## 3. 语料与镜像

### 3.1 源语料（只读）

| 指标 | 值 |
|---|---:|
| `.md` 文件 | **8,314** |
| `.md` 总字节 | **92,681,629 B（88.4 MiB）** |
| 目录（含隐藏） | 184（非隐藏 169） |
| `du -sh ~/notes` | 119 M（按磁盘块） |
| `du -sb ~/notes` | 105,855,034 B（含非 `.md` 文件与目录项） |
| 符号链接 | 0（没有需要跟随或跳过的链接） |
| 被跳过的隐藏/忽略条目 | 4（`.assets`、`.quiet`、`.stfolder` 等；与 `vault::is_ignored_component` 规则一致） |

任务给的“8314 md / 119MB”已确认：篇数准确；119 M 是 `du` 的块统计，`.md` 内容本身是 88.4 MiB。

### 3.2 镜像验证

命令（由脚本执行，默认参数）：

```bash
python3 scripts/bench-real-vault.py \
  --bin /home/solider245/.config/runenote/bin/runenote-0.3.5 \
  --bench-dir /home/solider245/AlmaProjects/runenote-bench
```

| 指标 | 值 |
|---|---:|
| 镜像文件 | 8,314 |
| 方式 | `hardlink` 8314 / 8314（无 copy 回退） |
| inode 一致 | **8314 / 8314** |
| nlink 分布 | `{2: 8314}`（源 + bench 各一个链接） |
| 镜像耗时 | **1,289.6 ms** |
| vault 内 `.md` | 8,314 个 / 92,681,629 B |
| vault 内不同父目录 | 111 |
| 读取错误 | 0 |

`~/notes` 与 `~/AlmaProjects` 在同一设备上，因此全部成功硬链接。`du -sh ~/AlmaProjects/runenote-bench` 显示约 106 M 只是按路径重复统计同一批 inode；vault 没有复制任何内容，实际新增只有 `app/` 与 `README.md` 的几 KB。

**只读风险**：hardlink 与源文件共享 inode，在 bench vault 里编辑、删除或改权限都会直接作用到 `~/notes`。本次所有操作都是只读（场景、check-note、sync 只读本地文件），并且脚本在运行前后对 8314 个源文件做了大小 + mtime 签名比对：**added 0 / removed 0 / changed 0**。需要可写副本时应使用 `--mode copy`。

## 4. 方法与命令

- 每个子进程都带独立的 `RUNENOTE_APP_DIR=~/AlmaProjects/runenote-bench/app`，并用 `--vault ~/AlmaProjects/runenote-bench/vault`；脚本从环境里清掉 `RUNENOTE_VAULT` / `RUNENOTE_HUB_TOKEN` / `RUNENOTE_HUB_DATA` / `RUNENOTE_BENCH_AI_KEY`，不会读写 `~/.config/runenote` 的配置。
- 场景：`RUNENOTE_APP_DIR=<bench app> <bin> --vault <bench vault> --scene home|search --snap <tmp>/<scene>.png`，每个场景跑 2 次。`--scene search` 在源码里固定查询“紫水晶”（`src/app.rs`），CLI 没有暴露查询参数，因此按原样测量。
- CLI：`<bin> check-note --all --json --vault <bench vault>`，跑 2 次。
- Hub：`<bin> serve --bind 127.0.0.1:34975 --data <bench>/hub-tmp --token bench-token`（随机回环端口，本次 34975；脚本拒绝 8787/8790），临时 app 配置指向该 Hub 且 `sync.enabled=true`，然后 `sync --vault <bench vault> --json` 跑首轮和无变更第二轮；结束后停进程并删除 `hub-tmp`。
- AI：直接向 `http://127.0.0.1:3435/v1/chat/completions` 发一次短请求（`max_tokens=1024`，免费模型），不打印、不写 key。

## 5. 结果

### 5.1 headless 场景（release 0.3.5 失败；debug 0.3.6 交叉验证）

release 0.3.5，每个场景 2 次，60 s 超时：

| 场景 / 轮次 | 墙钟 | 超时 | 退出码 | 峰值 RSS | 首帧 | PNG |
|---|---:|---|---:|---:|---:|---|
| home · 1 | 60,008.2 ms | 是 | -9 | 80,056 KB | 无 | 无 |
| home · 2 | 60,083.4 ms | 是 | -9 | 80,316 KB | 无 | 无 |
| search · 1 | 60,008.9 ms | 是 | -9 | 79,356 KB | 无 | 无 |
| search · 2 | 60,008.9 ms | 是 | -9 | 79,724 KB | 无 | 无 |

stderr 只到 `no GPU ... the window stays on the CPU renderer for now (try N of 3)`，没有 `first frame`，也没有生成 PNG。为排除语料因素，另外做了隔离探测（均在独立 app dir）：

- release 0.3.5 + **空 vault**：240 s 仍未完成，无 PNG；
- release **0.3.4** + 空 vault：30 s 内未完成；
- `RUNE_GPU_BACKEND=noop`、`RUNE_CPU_FIRST=1`、`RUNE_PRESENT_MODE=immediate`、`RUNE_VSYNC=0`、`RUNE_UNIX_BACKEND=x11`、`RUNE_DISABLE_A11Y=1`、`--until-idle`、`--settle`、`--max-duration`、`--cpu-boot` 等尝试都没有改变结果；
- 把场景窗口聚焦后仍不完成；
- 同一 vault、同一命令，**debug 0.3.6 正常完成**（见下表）。

因此这不是 8k 语料造成的，而是本机上 release 二进制的 headless `--scene/--snap` 路径无法完成（可能与该二进制/环境的 GPU 回退有关，未改源码，未定论）。GUI 是否正常未测。

交叉验证：debug 0.3.6（**不是已安装的 release**）。

| 场景 / 轮次 | 墙钟 | 首帧 | 峰值 RSS | 输出 PNG |
|---|---:|---:|---:|---:|
| home · 1 | 10,073.2 ms | 4,895.74 ms | 184,820 KB | 332,874 B |
| home · 2 | 9,959.1 ms | 4,634.71 ms | 185,248 KB | 332,900 B |
| search · 1 | 14,486.6 ms | 7,062.13 ms | 285,672 KB | 313,902 B |
| search · 2 | 13,427.7 ms | 6,066.58 ms | 285,596 KB | 314,050 B |

debug 场景均回退 CpuPainter；search 的峰值 RSS 比 home 高约 100 MB。

### 5.2 `check-note --all`

release 0.3.5，2 次：

| 指标 | 值 |
|---|---:|
| 墙钟 | 372.7 ms / **7,093.3 ms**（两次；中位 7,093.3 ms） |
| 峰值 RSS | 54,412 KB |
| 检查文件 | 8,314 |
| hints | 0 |
| `ok` | true |

两次相差约 19 倍，只有两个样本，不取平均；慢的一次可能是 I/O / 调度抖动。debug 0.3.6 交叉验证为 972.6 / 1,112.8 ms，峰值 RSS 40,492 KB，同样 8314 个文件、0 hints。

### 5.3 本地 Hub 同步

临时 Hub 在 `127.0.0.1:34975`，数据目录 `<bench>/hub-tmp`，令牌 `bench-token`：

| 阶段 | `duration_ms` | 墙钟 | 峰值 RSS | 计数 |
|---|---:|---:|---:|---|
| 首轮推送 | 57,385 | **57,405.1 ms** | 206,928 KB | uploaded 8314，skipped 8314，seq 8314 |
| 无变更第二轮 | 1,074 | **1,113.4 ms** | 54,412 KB | uploaded 0，skipped 8314，seq 8314 |

- 首轮 JSON 摘要：`同步: ↑8314 ↓0 ~8314 ⚠0`；第二轮：`同步: ↑0 ↓0 ~8314 ⚠0`。`skipped` 是 CLI 原样报告的字段（首轮同时报告 uploaded 和 skipped 各 8314），这里不做额外解释。
- `serve` 进程峰值 RSS（`VmHWM`）**292.4 MB**；Hub 数据目录 99,265,143 B（94.7 MiB）；结束时 `/health` = `{notes: 8314, seq: 8314, ok: true, version: "0.3.5"}`。
- bench vault 只镜像了 `.md`，没有 assets，所以本轮实际是 8314 篇笔记、0 个附件。
- 只测了从 bench vault 推送和无变更轮；没有测拉取、第二客户端或改文件后的增量。

### 5.4 AI HTTP 冒烟

| 项 | 值 |
|---|---|
| 端点 | `http://127.0.0.1:3435/v1/chat/completions` |
| 模型 | `bj-magpie/usa-magpie/openrouter/prime-intellect/intellect-4:free`（免费；`/v1/models` 中存在） |
| key | `local` 占位（未设置 `RUNENOTE_BENCH_AI_KEY`；未打印/写入真实 key） |
| HTTP | **200**（1 次尝试，无 429） |
| 耗时 | **9,573.1 ms**（总 9,573.5 ms） |
| 正文 | `1+1等于2。`（7 字符，非空） |
| reasoning | 240 字符；completion 142 tokens，其中 reasoning 131 |
| usage | prompt 29 / completion 142 / total 171；cost 0 |
| finish_reason | `stop` |

`max_tokens=1024`：reasoning 吃掉了大部分 token，正文只剩 7 字符；这与“64 可能 content=None”的经验一致。此结果只说明本地 gateway 上该免费模型能正常返回，不经过 RuneNote 的 AI 面板，因此不等于 GUI 全链路。

## 6. 安全与清理

- 源目录 `~/notes`：运行前后 8314 个 `.md` 的 (size, mtime_ns) 完全一致（0 added / 0 removed / 0 changed）；脚本只创建硬链接，从未写源文件。
- 未触碰 `~/Documents/RuneVault`（脚本对 source/bench 路径做重叠拒绝）。
- 未触碰生产 Hub 8787 / 8790（脚本拒绝这些端口，本次使用随机端口 34975）。
- 临时 Hub 进程已停止；`<bench>/hub-tmp` 已删除；没有残留 `runenote` 进程。
- 保留 `~/AlmaProjects/runenote-bench/{vault,app,README.md}`。最终 `app/config.json`：`vault_path` 指向 bench vault，`sync.enabled=false`、`hub_url`/`hub_token` 为空，AI 为 `http://127.0.0.1:3435/v1` + 免费模型 + `api_key: "local"`，`update.enabled=false`，并带 `sync.ignore` 示例。同步测试使用的是临时 app 目录，结束后持久配置被重写回上述安全状态。
- 未 commit / push。

## 7. 限制与未做项

- **release 场景没有数字**：0.3.5 的 headless 场景在本机不完成（§5.1），表里的场景数字来自 debug 0.3.6。没有 GUI 截图/交互测试，无法判断 GUI 是否正常。
- hardlink 是只读共享：本次已验证源未变，但这依赖使用方式；误编辑 bench vault 会改源。没有做全量 `--mode copy` 运行。
- 只镜像 `.md`，没有 assets/图片；源里没有符号链接，内部/外部链接规则只在小规模 smoke 中验证过逻辑。
- 页面缓存是热的（刚 stat/链接过 8314 个文件），没有冷启动数据；单机单次运行，共享 VM 上会有波动。
- Hub 只测了本地临时实例的首推和无变更轮，没有拉取、增量修改、冲突、删除传播，也没有 S3/R2 或生产 Hub。
- AI 只是直接 HTTP 冒烟，没有经过 RuneNote AI 面板；免费模型端点的延迟/配额会随时间变化。
- `check-note` 0 hints 只表示没有协议提示，不代表笔记内容正确。

## 8. 复现

```bash
# 完整真实语料基准（release）
python3 scripts/bench-real-vault.py \
  --bin ~/.config/runenote/bin/runenote-0.3.5 \
  --bench-dir ~/AlmaProjects/runenote-bench \
  --scene-timeout 60 --check-timeout 300 --sync-timeout 1200 --ai-timeout 180 \
  --out /tmp/opencode/bench-real-results.json

# 场景交叉验证（debug 0.3.6，复用已镜像 vault）
python3 scripts/bench-real-vault.py --reuse-vault --skip-sync --skip-ai \
  --bin target/debug/runenote --scene-timeout 90 --check-timeout 120 \
  --out /tmp/opencode/bench-debug-results.json
```

脚本选项：`--source`、`--bench-dir`、`--mode hardlink|copy`、`--limit`、`--bin`、`--skip-sync`、`--skip-ai`、`--reuse-vault`、`--out`、`--scene-timeout`、`--check-timeout`、`--sync-timeout`、`--ai-timeout`、`--ai-base`、`--ai-model`、`--help`。


## 9. 追加说明（2026-12-20 14:3x）

- 初版报告的 bench app `config.json` 少了 top-level 字段，RuneNote 会反序列化失败并回退默认配置（AI 模型/落盘会被默认覆盖）。`scripts/bench-real-vault.py` 已改为输出完整 Config schema；omarchy 与 P16 的 bench app config 已同步更新。基准数字不受影响（脚本场景/CLI 直接传 `--vault` + `RUNENOTE_APP_DIR`），但用 bench app 打开 GUI 时 AI 配置现在才真正生效。
