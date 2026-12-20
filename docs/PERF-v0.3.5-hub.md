# PERF v0.3.5 · Hub 大 vault 写入（500 / 2,000 篇）

> Lane L2 `hub-scaling` · 基线 `main@1f0dc42`（v0.3.4）· 只改 `src/hub.rs`
> 机器与 `docs/BENCH-v0.3.4.md` 相同：Omarchy / Linux 7.2.15（KVM），Xeon E5-2698B v3 8 vCPU，
> 约 12.4 GB 内存，无 GPU；全部为 **debug** 构建。测量日期 2026-12-20。

## 1. 结论（TL;DR）

- 旧的 `HubStore` 每处理一篇 `PUT` 都把整个 `.runenote/state.json` 重新序列化并原子重写，成本
  O(已有篇数)，所以首推随篇数超线性增长；另外 accept 循环每 20 ms 轮询一次，每个 HTTP 请求
  都要等下一次轮询（实测见 §2 第 5 点）。
- 现在每次 `PUT`/`DELETE` 只追加一行 journal（O(1)），每 256 条记录（`SNAPSHOT_EVERY`）或
  clean shutdown 时才折叠成一次 `state.json` 快照；history prune 从「每次扫描整个 history 目录」
  改为「只删刚滑出窗口的那一个目录」。
- 同一个 `scripts/bench-vault.py`、同一个 seed、500 篇首推：**31.6 s → 6.5–7.0 s（4.5–4.9×）**；
  2,000 篇首推：**200.8 s → 24.7–30.9 s（6.5–8.1×）**（after 各跑了两次，保留波动范围）。
  每篇成本从 63→13–14 ms（500 篇）与 100→12–15 ms（2,000 篇），不再随篇数增长。
- 协议、`/health`、`since`、冲突、金标字段、history 布局、SSE 全部不变；旧客户端不需要任何改动。
- 已确认的 `PUT` 在返回前先落 journal（append + flush），进程崩溃/重启后重放 journal 恢复
  notes/seq；`state.json` 仍是原来的 `{seq, files}` 快照格式。

## 2. 定位（先测后改）

旧实现的每篇 `PUT` 关键路径：

1. 写笔记文件（原子 rename）。
2. 写 `history/<seq>/<rel>` 与 `history/<seq>/event.json`（各自原子写）。
3. `serde_json::to_string_pretty(&HubStore)` 序列化**全部**路径 + 元数据，原子重写 `state.json`。
4. `prune_history`：`read_dir(history/)` 全扫描（seq > 200 之后每次）。

第 3 步是 O(N)/篇 → 首推 O(N²)；第 4 步是常数但每篇都有；HTTP 层还有第 5 项：

5. `accept_loop` 把 listener 设为 nonblocking，`WouldBlock` 时 `sleep(20ms)`：每个请求都要等
   下一次轮询。在 journal 改造已完成、accept 仍轮询时实测（进程内同步基准，500+2,000 篇）：
   合计 85.9 s；只把 accept 改为阻塞 + 唤醒后：**11.5 s**（500 篇 17.9→2.2 s，2,000 篇
   68.0→9.3 s）。

基线数字（v0.3.4 二进制，500 篇）：31.6 s / 500 = **63 ms/篇**；2,000 篇：200.8 s / 2,000 =
**100 ms/篇**。每篇成本随总数线性上涨，正是 `state.json` 全量重写的特征。

## 3. 实现（`src/hub.rs`）

### 3.1 Append-only journal + 周期快照

```
<data>/.runenote/state.json    快照（内容格式不变：{seq, files:{path:{seq,mtime,deleted,sha256,size}}})
<data>/.runenote/journal.log   每行一个 JSON 记录
  {"kind":"snapshot","store":{...}}                 快照基线
  {"kind":"entry","seq":N,"path":"...","file":{...}} 一次 PUT/DELETE
<data>/.runenote/history/<seq>/...                   与旧版完全一样
```

- 每次成功写入：笔记/附件文件 → history 快照 → 在同一个 mutex 内追加一行 journal 并 flush
  → 才返回 HTTP 200。**确认返回前记录已离开进程内存**。
- 每 256 条记录、`open` 时和 clean shutdown 时执行一次折叠：先原子写 `state.json`，再把 journal
  原子重写为单行 `snapshot`。崩溃恰好发生在两步之间也安全：重放会跳过已被快照覆盖的记录。
- `state.json` 的 schema 与 history 布局未变，外部工具/备份仍能按原格式读取。

### 3.2 恢复策略

启动时：读 `state.json`（可选）→ 按顺序重放 `journal.log`（`snapshot` 覆盖基线，`entry` 只在
`seq > 当前 seq` 时应用，旧的重复记录跳过）。

- 尾部半行（append 中途崩溃）：忽略——那次写入从未被确认。
- 中间行损坏 / seq 断档且后面还有有效行：**拒绝启动**并报错，不猜测。
- `state.json` 缺失或损坏：只要 journal 有完整基线（首行 snapshot 或从 seq 1 开始的 entry）就恢复。
- `state.json` 与 journal 都无法恢复、但数据目录里还有笔记：**拒绝启动**并提示从备份恢复，
  而不是静默从空状态开始（那会让笔记变成孤儿）。
- 空目录/空状态：正常启动为空 Hub。
- 写入失败：先截断可能写坏的尾部；若快照也失败则回滚内存 seq 并把 journal 标记为 broken，
  在下一次成功快照前拒绝新写入，避免产生 journal 空洞。

### 3.3 History prune

稳态下每次写入只新建一个 history 目录，因此只需 `remove_dir_all(history/<seq-200>)`（O(1)）。
`open` 时仍做一次全量扫描，清理旧版本或中断运行留下的目录。保留窗口仍是最近 200 个 seq。

### 3.4 Accept 循环

改为阻塞 `accept()`；`shutdown()` 向监听地址发起一次一次性连接来唤醒循环。消除了每请求
最多 20 ms 的轮询等待，且不再空转轮询。`ServerHandle::stop()`/`Drop` 的语义不变。

### 3.5 客户端 delta 读取

`HubClient::delta` 原来用 `ureq::Response::into_string()`，它拒绝 > 10 MiB 的响应；大 vault 的
首次增量会把每篇正文内联，2,000 篇即超过限制（旧实测报
`/api/notes 读取失败: response too big for into_string`）。现在改为按流读取再解析 JSON，
线上协议与 JSON 结构不变，只是不再有 10 MiB 的客户端上限。

## 4. 兼容性与数据安全

- **协议不变**：`/health`、`/api/notes?since=`（含 `include_assets`）、`/api/note` 的
  GET/PUT/DELETE、`/events` SSE、`seq` 单调语义、冲突字段、墓碑、附件、history 快照布局均未改。
  旧客户端不需要新参数；新客户端对旧 Hub 的行为也不变。
- **确认语义**：`PUT`/`DELETE` 的 200 只在 journal 已 flush 后返回；`seq` 在同一个锁内分配，
  并发写入不会重复。
- **持久化级别与旧版相同**：rename/append 到页缓存，不做 `fsync`（旧版同样不 fsync）。
  进程崩溃、重启、`kill -9` 后可恢复；整机断电仍取决于文件系统，若要抗断电需要额外 fsync，
  本次没有为此牺牲写入速度。journal 相比旧版反而让「已确认但尚未快照」的窗口可重放。

## 5. 测试

命令：

```bash
RUSTUP_TOOLCHAIN=1.99.1 CARGO_TARGET_DIR=$PWD/target cargo check
RUSTUP_TOOLCHAIN=1.99.1 CARGO_TARGET_DIR=$PWD/target cargo test hub::
```

结果：`cargo check` 0 warnings / 0 errors；`cargo test hub::` **51 passed, 1 ignored**
（ignored 的是计时基准 `bench_hub_first_push`）。原有 Hub 测试（401/PUT/GET/DELETE/seq、路径
穿越、since、history、SSE、重启、双 vault 往返、冲突、附件、ignore、serve 参数解析等）全部保持通过。

新增覆盖（`src/hub.rs` 的 `mod tests`）：

| 测试 | 覆盖点 |
|---|---|
| `acknowledged_puts_are_journaled_and_replay_after_a_crash` | 跨过一次快照后，最后一条确认已在 journal；崩溃副本重启后 notes/seq 完整、seq 无空洞继续 |
| `corrupt_or_missing_state_recovers_from_the_journal` | `state.json` 损坏 / 缺失两种恢复 |
| `unrecoverable_metadata_is_a_safe_error_not_silent_data_loss` | 无法恢复且磁盘有笔记 → 明确报错且不删文件；无笔记 → 可空启动 |
| `a_torn_journal_tail_is_ignored_but_a_corrupt_middle_is_rejected` | 尾部半行容错 vs 中间损坏拒绝 |
| `a_clean_shutdown_folds_the_journal_into_state_json` | shutdown 后 `state.json` 为最新、journal 只剩一行 snapshot、重开 seq 不变 |
| `journal_replay_preserves_tombstones_attachments_and_history` | 墓碑、附件二进制、可回滚的 history 在重放后一致 |
| `state_and_note_files_can_diverge_without_losing_data` | state 与磁盘不一致：不崩溃、不删除、不吞并未跟踪文件 |
| `history_prune_keeps_exactly_the_newest_window` | 205 次写入后恰好保留 seq 6..205，旧目录内容确实删除 |
| `concurrent_puts_get_unique_seqs_and_replay_exactly` | 8 线程 × 25 并发写：seq 1..200 唯一，重放一致 |
| `first_push_of_500_notes_is_correct_and_snapshot_bounded` | 真实 `sync_hub_vault` 500 篇：uploaded/skipped、delta 字段、快照次数 ≤ 2、崩溃副本重启一致 |
| `sanity_2000_direct_puts_and_restart` | 2,000 篇：seq/notes、快照次数上界、delta 顺序、重启一致 |
| `bench_hub_first_push`（`#[ignore]`） | 计时用，不做断言门槛 |

## 6. 实测

### 6.1 命令

```bash
# before：v0.3.4 二进制（/tmp/opencode/runenote-v034-before，RuneNote 0.3.4）
./scripts/bench-vault.py --notes 500 --skip-scenes --runs 1 --workdir /tmp/opencode \
  --bin /tmp/opencode/runenote-v034-before --out /tmp/opencode/hub-before-500.json
./scripts/bench-vault.py --notes 2000 --skip-scenes --runs 1 --sync-timeout 2400 \
  --workdir /tmp/opencode --bin /tmp/opencode/runenote-v034-before \
  --out /tmp/opencode/hub-before-2000.json

# after：本 lane 的 target/debug/runenote（同一台机器、同一 seed 20261220）
RUSTUP_TOOLCHAIN=1.99.1 CARGO_TARGET_DIR=$PWD/target cargo build --bin runenote
./scripts/bench-vault.py --notes 500 --skip-scenes --runs 1 --workdir /tmp/opencode \
  --bin $PWD/target/debug/runenote --out /tmp/opencode/hub-after-500-final.json
./scripts/bench-vault.py --notes 2000 --skip-scenes --runs 1 --sync-timeout 600 \
  --workdir /tmp/opencode --bin $PWD/target/debug/runenote \
  --out /tmp/opencode/hub-after-2000-final.json
```

脚本每次都新建临时 vault、app dir、Hub 数据目录和随机空闲端口（不使用 8787/8790），结束后删除。
`duration_ms` 是 Rust 内部耗时；wall 是进程整体耗时。

### 6.2 500 篇（vault 500 notes / 5.27 MiB）

| 阶段 | before `duration_ms`（wall） | after `duration_ms`（wall） | 变化 |
|---|---:|---:|---:|
| **首推（L2 指标）** | **31,561**（31,909.8） | **6,469**（6,482.9） | **4.9×** |
| 增量 no-op | 3,167（3,416.1） | 100（126.4） | 见 §7 注 |
| 首次拉取到空 vault | 2,845（3,098.4） | 2,204（2,216.7） | 1.3× |
| 增量推送（改 5 篇） | 5,798（5,820.4） | 105（126.0） | 见 §7 注 |
| 增量拉取（5 篇） | 3,081（3,456.8） | 78（99.5） | 见 §7 注 |
| 结束 `/health` | `notes 500, seq 505` | `notes 500, seq 505` | 一致 |
| Hub 数据目录 | 7,889,923 B | 7,934,791 B | +journal 基线 |
| serve 峰值 RSS（VmHWM） | 49,660 KB | 53,344 KB | +3.7 MB |

首推每篇成本：63.1 ms → **12.9 ms**（另一次 after 运行为 6,981 ms / 14.0 ms）。拉取校验
`equal: true`（500/500 篇、字节数一致）。

### 6.3 2,000 篇（vault 2,000 notes / 20.9 MiB）

| 阶段 | before | after |
|---|---:|---:|
| **首推（L2 指标）** | **200,827 ms wall**（见下） | **30,917 ms `duration_ms` / 30,967 ms wall** |
| 首推（after 另一次运行） | — | 24,691 ms `duration_ms` / 24,912 ms wall |
| 每篇成本 | 100.4 ms | **12.3–15.5 ms** |
| 结束 `/health` | `notes 2000, seq 2000` | `notes 2000, seq 2005` |
| Hub 数据目录 | 24,484,098 B | 24,813,602 B |
| serve 峰值 RSS（VmHWM） | 100,748 KB | 104,340 KB |
| 拉取校验 | `equal: false`（客户端读不了 delta） | `equal: true`（2000/2000 篇、字节数一致） |

before 的 2,000 篇首推在 200.8 s 后由客户端在最后的 delta 读取处报
`/api/notes 读取失败: response too big for into_string`（§3.5 的 10 MiB 上限）。**2,000 次 PUT
已经全部落地**：结束时 `/health` 为 `notes 2000, seq 2000`。因此 200.8 s 是有效的旧版首推时长，
但那一轮 `sync` 退出码为 1、后续阶段都因 manifest 未推进而失败；after 一整轮全部成功。
after 数字包含了同一轮最后的 22 MB delta 读取与解析，比只算 PUT 更保守。

### 6.4 补充：进程内首推基准（after）

```bash
RUSTUP_TOOLCHAIN=1.99.1 CARGO_TARGET_DIR=$PWD/target \
  cargo test --bin runenote bench_hub_first_push -- --ignored --nocapture
# hub-first-push notes=500  ms=2222  uploaded=500  skipped=500  snapshots=1
# hub-first-push notes=2000 ms=9261  uploaded=2000 skipped=2000 snapshots=7
```

500 篇 1 次快照、2,000 篇 7 次（= floor(2000/256)），确认写入次数与篇数成线性、与总状态大小无关。
该基准没有在原始基线上跑过（只在改造过程中跑过），**不用于上面的前后对比**，只作为线性度证据。

## 7. 限制

- 单机、共享 KVM、debug 构建；`docs/BENCH-v0.3.4.md` 已记录同一场景 20–40% 的波动。除首推给了
  两次 after 结果外，其余阶段均为单次运行；看数量级/比例即可，不要当成精确常数。
- 工作区是多 lane 并行共享的（同一个 `target/`）。after 二进制还包含其它 lane 未提交的
  `sync.rs`/`search.rs` 等改动。首推的主要成本在 Hub 的 PUT 循环（本 lane），但 no-op /
  增量推送等行也受客户端增量哈希改动影响，**不能全部归因于 Hub**；表中只把首推标为 L2 指标。
- before 的 2,000 篇一轮以客户端 10 MiB 读取错误结束（§6.3），2,000 篇 before 只有首推时长可比。
- 没有 release 构建、没有冷页面缓存、没有 8,000 篇 Hub 实测（按 2,000 篇 12 ms/篇外推约为
  百秒级，但那是外推，不是实测）。
- 持久化级别与旧版相同（不 fsync）；见 §4。

## 8. 清理

所有临时 vault / app dir / Hub 数据都在 `/tmp/opencode` 下由脚本 `finally` 删除；运行后确认没有
残留的 `runenote serve`/`bench-vault` 进程，也没有 8787/8790 监听。未触碰生产 8787 与测试 8790。
