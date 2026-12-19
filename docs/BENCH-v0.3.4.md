# BENCH v0.3.4 — 8000 篇规模基准（2026-12-20）

> Lane L1 `vault-bench` · 基线 `4d1b08b` · 脚本 [`scripts/bench-vault.py`](../scripts/bench-vault.py)（Python 3 标准库）· 只读真实 vault，不碰生产 Hub 8787。

## 1. 结论（TL;DR）

- 8000 篇 / 82.8 MiB 的 vault：headless `home` 场景首帧 **7.6–9.4 s**、整进程 **14.2–17.5 s**；空 vault 基线首帧 3.85 s。与 vault 相关的增量约 **5.3 s**。
- `search` 场景首帧 **9.6–12.7 s**、整进程 **17.2–21.0 s**，峰值 RSS **361 MB**（home 为 192 MB）：正文搜索时每个 body 都被克隆出缓存，峰值多出约 169 MB。
- `check-note --all`（完整扫描 + 读全部笔记 + 检查）中位 **6.36 s**、峰值 RSS 35.4 MB；`template list --json --vault` 中位 **27 ms**。
- 本地 Hub：500 篇首推 **29.7–38.1 s**（59–76 ms/篇；100 篇时为 41 ms/篇，明显超线性），增量 no-op 2.1 s、拉取 3.4 s。**8000 篇的 Hub 同步本次标记 skipped**（预算原因，见 §5.4）。
- 最明显的瓶颈依次是：无 GPU 的 CPU 渲染（环境）、搜索的 body 克隆内存、Hub 每篇 PUT 都全量保存 `state.json`、每轮 sync 全量重哈希。vault 扫描本身没有单独暴露的计时点。

## 2. 机器与二进制

| 项 | 值 |
|---|---|
| 主机 / 内核 | Omarchy · Linux 7.2.15-1-omarchy（KVM 虚拟机） |
| CPU | Intel Xeon E5-2698B v3 @ 2.00 GHz，8 vCPU |
| 内存 | 约 12.4 GB（`MemTotal`） |
| GPU | 无可用适配器（Vulkan 不可用），Rune 回退 **CpuPainter** |
| 二进制 | `target/debug/runenote`，871,611,024 B（831 MiB，debug，未 strip），mtime 2026-12-20 04:00:31 |
| 版本 | `RuneNote 0.3.3` |
| 工具链 | `rust-toolchain.toml` 固定 1.99.1；本基准使用已构建的 debug 二进制 |
| Python | 3.14.8 |
| 临时目录 | `tempfile.gettempdir()` = `/home/solider245/.config/alma/scratch`（本次 `TMPDIR`） |

`/usr/bin/time` 在本机不存在，因此峰值 RSS 用 Python `os.wait4()` 的 `ru_maxrss`（每个子进程单独统计）和 `serve` 进程的 `/proc/<pid>/status` `VmHWM` 采集；耗时用 `time.perf_counter()`。

## 3. 合成 vault

由脚本确定性生成（seed `20261220`），位于临时目录，结束后删除：

| 指标 | 值 |
|---|---:|
| 笔记数 | 8000 |
| 总大小 | 86,824,753 B（82.8 MiB） |
| 单篇 min / avg / median / max | 1,025 / 10,853 / 10,845 / 20,477 B |
| 目录数（含根） | 11（10 个子目录，最深 3 层） |
| 带 frontmatter 的笔记 | 7,176 |
| wikilink 总数 | 15,811 |
| 生成耗时 | 2.52 s |

内容特点：全中文文件名与目录（`学习/编程/Rust`、`工作/会议`、`生活/日记/2026` …），frontmatter（`title` / `kind` / `tags` / `created`），中文段落、标题、列表、代码块，1–3 个 `[[wikilink]]`，大小在 1–20 KB 之间随机。`欢迎.md` 固定在根目录，保证 home 场景有确定的打开目标；关键词「紫水晶」只出现在极少数笔记里，使正文搜索必须读完全部笔记而不是在 100 条命中上限处提前停止。

## 4. 方法与实际命令

```bash
# 主基准（8000 篇，场景 + CLI，Hub 同步跳过）
./scripts/bench-vault.py --notes 8000 --skip-sync --runs 3 \
  --out /tmp/runenote-bench-8k.json

# Hub 同步补充基准（500 篇；--skip-scenes 只跑 CLI + Hub）
./scripts/bench-vault.py --notes 500 --skip-scenes --runs 1 \
  --out /tmp/runenote-bench-sync500.json

# 100 篇 Hub 冒烟（更早一次，用于观察每篇成本）
./scripts/bench-vault.py --notes 100 --skip-scenes --runs 1 \
  --out /tmp/rn-bench-probe/smoke-sync.json
```

- 每个进程都带独立的 `RUNENOTE_APP_DIR`（临时目录），并使用 `--vault <临时 vault>`；脚本从环境里清掉 `RUNENOTE_VAULT` / `RUNENOTE_HUB_TOKEN` / `RUNENOTE_HUB_DATA`。
- 场景各跑两次（首次 / 二次），CLI 跑 3 次（500 篇补充跑 1 次）。页面缓存是热的（vault 刚写完），所以「首次」指首个进程调用，不是冷盘。
- 场景的「首帧」从 Rune stderr 的 `first frame N ms` 行解析；「整进程」含二进制加载、字体/布局、PNG 编码与退出。
- 脚本没有单独测「纯扫描」：headless 场景与 CLI 都不写 `scan N notes in M ms` 日志（`record_scan` 在 headless 下跳过），因此没有该行可引用，报告里也不编造。

## 5. 结果

### 5.1 headless 场景（8000 篇）

| 场景 / 轮次 | 整进程 wall | 首帧 | 峰值 RSS | 输出 PNG |
|---|---:|---:|---:|---:|
| home · 空 vault 基线 | 8.90 s | 3.85 s | 181,180 KB | 136 KB |
| home · 第 1 次 | 14.18 s | 7.63 s | 192,280 KB | 787 KB |
| home · 第 2 次 | 17.49 s | 9.39 s | 191,664 KB | 787 KB |
| search · 第 1 次 | 17.19 s | 9.60 s | 361,208 KB | 731 KB |
| search · 第 2 次 | 20.97 s | 12.70 s | 361,372 KB | 730 KB |

推算（单次相减，噪声大，**不是纯扫描**）：

- `home` 相对空 vault：wall **+5.28 s**，首帧 +3.79 s。
- `search` 相对空 vault：wall **+8.29 s**，首帧 +5.75 s。

观察：

- 空 vault 也要约 3.85 s 首帧、8.9 s 整进程：在这台无 GPU 的机器上，CPU 光栅化 + 进程启动本身就是大头；8000 篇带来的增量约 5 s。
- 第二次不一定更快（home 14.2 → 17.5 s），这台共享 VM 的波动约 20–40%；两次都保留，不取平均掩盖。
- `search` 的峰值 RSS 从 192 MB 涨到 361 MB，是本次最明显的单点内存问题（见 §6）。

### 5.2 CLI（8000 篇）

| 命令 | min | 中位 | max | 峰值 RSS | 备注 |
|---|---:|---:|---:|---:|---|
| `template list --json --vault` | 12.4 ms | **27.2 ms** | 748.3 ms | 28.9 MB | 9 个模板；max 是离群值（CPU 时间仅约 17 ms，wall 主要在等 I/O/调度） |
| `check-note --all --json --vault` | 6,181.9 ms | **6,362.0 ms** | 13,284.6 ms | 35.4 MB | 检查 8000 个文件，5,787 条 hint |

`check-note` 的 max 一轮 13.3 s（CPU 6.4 s user + 1.3 s sys）说明墙钟包含了明显的等待/抢占；中位与最小值更接近真实计算成本。`template list` 本身不扫描 vault，是 CLI 启动基线（约 12–27 ms）。

### 5.3 扫描 / 搜索 evidence

| 证据 | 值 | 说明 |
|---|---:|---|
| `scan N notes in M ms` 日志行 | 无 | headless 场景不写日志；不引用不存在的数字 |
| `check-note --all` 中位 | 6.36 s | 完整 walk + 读全部 82.8 MiB + 检查 |
| home 场景相对空 vault（wall） | +5.28 s | 含扫描、打开笔记、树/编辑器布局 |
| `template list` 中位 | 27 ms | 不扫描 vault，作为进程基线 |

从 8000 篇 / 82.8 MiB 在 `check-note` 上约 6.4 s 看，扫描 + 全量读取的吞吐约 13 MB/s（debug 构建）。真正的扫描占比无法在不改代码的情况下拆开。

### 5.4 本地 Hub 同步（500 篇补充；8000 篇 skipped）

500 篇 / 5.27 MiB，`serve` 临时端口，`sync --json`（`duration_ms` 为 Rust 内部耗时）：

| 阶段 | `duration_ms` | wall | 峰值 RSS | 计数 |
|---|---:|---:|---:|---|
| 首轮推送（500 篇） | 29,722 | 29.74 s | 47.0 MB | uploaded 500 |
| 增量 no-op | 2,127 | 2.14 s | 36.1 MB | skipped 500 |
| 首次拉取到空 vault | 3,359 | 3.37 s | 43.1 MB | downloaded 500 |
| 增量推送（改 5 篇） | 3,590 | 3.61 s | 35.8 MB | uploaded 5，skipped 500 |
| 增量拉取（5 篇） | 2,561 | 2.63 s | 36.9 MB | downloaded 5，skipped 495 |

- `serve` 进程峰值 RSS（`VmHWM`）52.5 MB；Hub 数据目录 7.89 MB；结束时 `/health` = `notes 500, seq 505`。
- 拉取后与最终两次校验：vault B 与源 vault 的笔记数、总字节数都相等（`equal: true`）。
- 每篇首推成本：100 篇 41 ms/篇 → 500 篇 **59–76 ms/篇**（两次 500 篇运行分别为 29.7 s / 38.1 s）。这是超线性的，符合 Hub 每处理一篇 PUT 都重写整个 `.runenote/state.json` 并写 history 的实现。
- **8000 篇 Hub 同步本次 skipped**：按上面的每篇成本外推至少 8–10 分钟，且 state.json 随篇数增大还会更慢，超出本次 2–5 分钟的基准预算。主基准命令里显式传了 `--skip-sync`，JSON 中记录为 `{"skipped": true, "reason": "--skip-sync"}`。要实测可运行：
  ```bash
  ./scripts/bench-vault.py --notes 8000 --skip-scenes --sync-timeout 1800 \
    --out /tmp/runenote-bench-sync8k.json
  ```

## 6. 发现与建议（均未改动 `src/`）

1. **搜索峰值内存翻倍（高优先级，低风险修法）**：`cached_bodies()` 把缓存里的每个 body `clone()` 进 `Vec<(String, String)>` 再交给 `search_body`，缓存本身仍持有全部内容，8000 篇时峰值 361 MB（home 192 MB）。建议让搜索按引用遍历缓存（或缓存 `Arc<str>` / 返回 `&str` 切片），避免整库复制；同时可考虑给 body cache 加 LRU 上限。改动点在 `src/state.rs`，不在本 lane 的文件范围。
2. **Hub 首推超线性（高优先级）**：`HubStore::put_note` 每篇都 `save_store()` 重写完整 `state.json` 并写 history，500 篇已 30–38 s。建议按同步轮次批量落盘（或 append-only journal + 周期压缩），客户端侧也可并发 PUT（S3 路径已有 4 并发，Hub 路径目前串行）。改动点在 `src/hub.rs`。
3. **增量 sync 每轮全量重哈希（中优先级）**：no-op 一轮 500 篇仍要 2.1 s，因为 `local_map()` 读每个文件并算 sha256。manifest 里已有 sha/mtime，可先用 mtime+size 命中再决定是否哈希，8k 时能省掉大部分 I/O。改动点在 `src/sync.rs` / `src/hub.rs`。
4. **场景耗时主要来自 CPU 渲染，而非 vault（环境限制）**：无 GPU 时空 vault 首帧也要 3.85 s。做 UI 规模测试应换有 GPU 的机器；若只想量扫描/搜索，可考虑给 headless 增加一个「扫描后即退出」的模式（需要改代码，本 lane 未做）。
5. **debug 构建**：以上全部是 871 MB 的 debug 二进制；release 数字会明显不同。对外引用前应用同一脚本重跑 release 版本。
6. **波动**：共享 KVM 上同一场景两次可差 20–40%，`template list` 出现 748 ms 离群值。建议看中位/最小值，或在专用机器上复跑。

## 7. 复现与清理

- 所有临时 vault、app dir、Hub 数据都在 `tempfile.mkdtemp(prefix="runenote-bench-")` 下，脚本 `finally` 删除（`--keep` 可保留并打印路径）；`serve` 进程在 `finally` 中停止。本次运行结束后没有残留进程或目录。
- 二进制缺失时脚本会打印构建方式并退出码 2：
  ```bash
  RUSTUP_TOOLCHAIN=1.99.1 CARGO_TARGET_DIR=/home/solider245/AlmaProjects/runenote/target \
    cargo build --bin runenote
  ```
- 其它选项：`--notes N`、`--seed`、`--runs`、`--bin`、`--workdir`、`--skip-scenes`、`--skip-sync`、`--out`。

## 8. 限制

单机、热页面缓存、debug 构建、无 GPU；没有冷启动、release、Windows/macOS 数据；没有单独的纯扫描计时；Hub 只实测到 500 篇，8000 篇为明确标记的 skipped，外推数字不是实测。
