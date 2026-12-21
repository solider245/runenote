# B4 AI 面板与双确认性能（2026-12-21）

> Lane `B4-ai-confirm`。只写本文件 + `scripts/perf/B4-probe.rs`（可选复现探针）；主工作树 `src/` 未改，未 commit/push，未写真实 vault/config，未打印任何 key。
> 依据：`docs/PLAN-PERF-2026-12-21.md`、`docs/AI-ROLES-MODELS-2026-12-20.md`、`src/ai.rs`、`src/ai_confirm.rs`、`src/ai_vision.rs`、`src/view/right_panel.rs`、`src/state.rs`、`src/app.rs`。

## 0. 环境与口径

| 项 | 值 |
|---|---|
| 机器 | omarchy；Intel Xeon E5-2698B v3，8 vCPU，11 GiB RAM |
| 基线 | HEAD `79e923012c73bb2af8b014fd9da9b28eeeea760c`（v0.4.2 之后） |
| 构建 | release（`cargo test --release`），`opt-level` 默认 release |
| 方法 | repo 只读复制到 `/tmp/perf-b4/repo`，注入 `#[cfg(test)] mod perf_b4_probe`；测试二进制里挂计数分配器（alloc 次数/字节/峰值 live），并用 `/proc/self/status` 的 VmRSS/VmHWM 复核 |
| 数据 | 全部临时 vault（`/tmp/perf-b4-*`，测完删除）；1 MiB 笔记 = 10,486 行 × 100 B |
| 网络 | 文本/vision 大部分用本地 mock SSE（计数命中）；真实网关只发 **2 次免费 chat**（模型 `bj-magpie/usa-magpie/generativelanguage-googleapis/gemini-2.5-flash-lite`），无 429 |

耗时取两轮 `--test-threads=1` 的中位数（ms 级场景轮间波动约 10–40%，已按中位数报告）。`alloc` 是场景内累计分配字节，`峰值` 是分配器记录的 live 峰值；RSS 是进程级、受前面场景影响，仅作数量级复核。

## 1. 一句话结论

- **暂存/取消本身很便宜**：1 MiB 整篇改写暂存 0.56 ms、取消 0.00 ms，确认前零网络（mock 命中 0）已实测。
- **真正的同步阻塞点在「显示」和「长回复」**：1 MiB AI 回复每帧重渲染约 **51 ms**；4 MB 流式回复时 UI 轮询每帧平均 **8.3 ms**，写线程约 **1.0 s**（O(n²) 克隆 + 与 UI 共用同一把锁）；每次回复结束 `flush_ai_chat` 重写整个 `ai-chats.json`（4 MB 历史约 **11 ms**）。
- **Vision 的贵在 UI 线程**：2 张 4 MiB 图片 `load_images` 约 56 ms，随后 data URI/JSON/请求体再约 56 ms（合计 ~110 ms）且瞬时分配 ~56 MB；这些都在 `confirm_pending_ai` 里同步完成，网络线程还没启动。
- **网关**（与本地处理分开）：app 流式路径 1264 ms，curl 非流式 643 ms；两者都返回 `OK`。

## 2. 结果表

### 2.1 预发送暂存与 pending 摘要（零网络）

| 场景 | 输入 | 耗时 | 分配 | 峰值 live | 请求次数 |
|---|---|---:|---:|---:|---:|
| `stage_rewrite_whole_1MB` | 1 MiB 笔记，整篇改写 | 0.56 ms | 3.15 MB | 3.15 MB | 0 |
| `stage_summarize_selection_100KB` | 100 KiB 选区 | 0.09 ms | 0.30 MB | 0.30 MB | 0 |
| `stage_check_note_1MB` | 1 MiB 检查笔记 | 0.67 ms | 4.20 MB | 2.10 MB | 0 |
| `pending_summary_1MB` ×10 | 1 MiB prompt 生成摘要 | **3.76 ms/次**（10 次 37.6 ms） | 2.10 MB/次 | 2.10 MB | 0 |
| `cancel_pending_1MB` | 丢弃草稿 | 0.00 ms | 0 | 0 | 0 |

> `stage_rewrite` 分配约 3× 笔记大小（选区正文 clone → prompt `format!` → `trim().to_string()`）；`stage_check_note` 峰值 2.1 MB（`tab.full_text()` + 规则提示）。
> `pending_ai_summary()` 在 `src/state.rs:5954` 每次调用都重建整段摘要；`ai_confirm.rs:184` 的 `preview_text` 先把**整个 prompt** 逐字符展平成新 String，再截到 80 字符。

### 2.2 `confirm_pending_ai` 与流式轮询（mock SSE，1 次 mock 请求/场景）

| 场景 | 写线程耗时 | UI poll CPU | 帧数 | 每帧 poll | 备注 |
|---|---:|---:|---:|---:|---|
| 10 KB（10×1 KB，间隔 1 ms） | 12 ms（含 10 ms 人为延时） | 0.2 ms | 2 | 0.11 ms | 基线 ~0 |
| 100 KB（100×1 KB，间隔 1 ms） | 117 ms（含 100 ms 延时） | 0.9 ms | 9 | 0.10 ms | |
| 1 MB（1000×1 KB，间隔 1 ms） | 1176 ms（含 1000 ms 延时） | 12.7 ms | 73 | 0.17 ms | |
| **4 MB（4000×1 KB，无延时）** | **1033 ms** | **363 ms** | 43–44 | **8.3 ms** | 越到后面单帧越贵 |
| `confirm_pending_4MB_history` | — | — | — | — | **22.9 ms**，分配 16.3 MB |
| `history_budget_4MB` | — | — | — | — | 0.19 ms，分配 0.13 MB |

> 写线程在 `src/ai.rs:738`（增量）和 `:756`（结束）每来一段就 `t.delta = full.clone()`，总拷贝量 O(n²)；`src/app.rs:544-562` 每帧在**持锁状态下**克隆完整 delta、再与消息内容比较/赋值，所以 UI 线程和网络线程会互相等锁。4 MB 时 poll CPU 相对 1 MB 增长约 28 倍（4 倍数据），已明显超线性。
> `src/state.rs:6260` 在裁剪历史前先把整个会话 `to_vec()` 克隆一遍（4 MB 历史 = 16.3 MB 分配）。

### 2.3 应用前 diff（1 MiB 笔记，纯本地）

| 场景 | 耗时 | 分配 | 峰值 live | 备注 |
|---|---:|---:|---:|---|
| 追加 100 KB 回答 | 7.5 ms | 6.35 MB | 5.70 MB | diff 11,490 行 |
| 追加 1 MB 回答 | 6.2 ms | 8.95 MB | 6.92 MB | diff 20,490 行 |
| 替换 800×800 行（640k 单元，LCS 生效） | 10.0 ms | 8.05 MB | 5.80 MB | |
| 替换 990×990 行（980k 单元，临界） | **11.8 ms** | 9.42 MB | 7.19 MB | |
| 替换 1200×1200 行（1.44M 单元，超限） | **2.95 ms** | 5.51 MB | 4.91 MB | 退化为全删+全加 |
| 整篇替换 10k×10k 行 | 3.9 ms | 6.09 MB | 5.57 MB | diff 10,487 行 |
| apply 卡片渲染（每帧） | 1.4–2.4 ms | 1.2 MB | 1.1 MB | 空面板基线 1.35 ms |
| `diff_text()` 全量 | 1.27 ms | 1.64 MB | 1.64 MB | UI 未用，仅测试/导出 |
| 确认应用（含原子写盘） | 7.0 ms | 3.15 MB | 2.10 MB | |
| 过期预览确认（1 MiB 比较失败） | 0.73 ms | 1.05 MB | 1.05 MB | 不写盘 |
| 丢弃预览 | 0.91 ms | 0 | 0 | |

> `LCS_CELL_LIMIT = 1_000_000`（`src/ai_confirm.rs:547`），DP 表是 `u32`，上限约 4 MB；临界点以内约 12 ms，超过后立刻降到 ~3 ms。卡片渲染只显示 120 行（`DIFF_LINES_LIMIT`，`right_panel.rs:16/685`），`diff_excerpt` 每次仍会扫完整 diff 并先构造 changed 索引表，但整体只占约 0.1–1 ms，可接受。
> 取消/确认语义在 1 MiB 规模复测通过：预览阶段草稿与文件字节不变；取消后文件仍 byte-identical；确认后文件等于 `proposed()`；预览后外部改动会被拒绝且不写盘。

### 2.4 AI 面板渲染（每帧，`right_panel::build` + 丢弃）

| 场景 | 耗时 | 分配 | 峰值 live |
|---|---:|---:|---:|
| 空面板 | 1.35 ms | 1.14 MB | 1.08 MB |
| 10 条 ×10 KB 消息 | **7.98 ms** | 3.02 MB | 1.07 MB |
| 1 条 ×100 KB 消息 | **6.81 ms** | 2.71 MB | 1.07 MB |
| 1 条 ×1 MB 消息 | **50.9 ms** | 15.75 MB | 8.28 MB |
| pending 卡片 + 1 MiB prompt | **5.97 ms** | 3.22 MB | 2.15 MB |

> `src/view/right_panel.rs:306` 每帧对每条消息 `wikilinks_to_markdown(&m.content)`（整段复制）再 `Markdown::new(...).build(k)`；成本随会话总字符数线性增长。默认 `max_tokens=4096` 时单条回复很小，但会话不设上限地累积，且 1 MiB 回复（用户调大 max_tokens 后可达）已超过 3 个 16 ms 帧预算。
> pending 卡片在基线之上多出的 ~4.6 ms 几乎全是 `summary_lines()`（见 2.1）。

### 2.5 `flush_ai_chat`（每次回复完成 / 切换笔记）

| 场景 | 耗时 | 分配 | 峰值 live | 落盘 |
|---|---:|---:|---:|---:|
| 40 段会话 ×100 KB（4 MB 数据） | **10.9 ms** | 8.03 MB | 7.93 MB | `ai-chats.json` 3.9 MB |

> `src/state.rs:3331-3347` 克隆整个会话 map → `save_ai_chats`（`:898`）再逐段 `messages.clone()` + sanitize + pretty JSON，然后在 UI 线程同步写盘。成本随该 vault 全部 AI 会话总量增长，且每次回复都全量重写。

### 2.6 Vision（4 MiB 图片，mock 计数）

| 场景 | 耗时 | 分配 | 峰值 live | 常驻 | 请求次数 |
|---|---:|---:|---:|---:|---:|
| `load_images` 1×4 MB | 22.1 ms | 15.4 MB | 15.4 MB | 9.8 MB | 0 |
| `load_images` 2×4 MB | 56.2 ms | 30.8 MB | 25.2 MB | 19.6 MB | 0 |
| `to_base64` 4 MB | 19.3 ms | 5.59 MB | 5.59 MB | 5.59 MB | 0 |
| `content_parts` 2×4 MB | 9.2 ms | 11.2 MB | 11.2 MB | 11.2 MB | 0 |
| `serde_json::to_value(parts)` | 9.2 ms | 11.2 MB | 11.2 MB | 11.2 MB | 0 |
| 请求体 `to_string()` | 37.3 ms | 33.6 MB | 33.6 MB | 22.4 MB | 0 |
| `confirm_pending_ai` 1×4 MB（UI 线程） | **33.1 ms** | 26.6 MB | 21.0 MB | 5.6 MB | 1（mock） |
| 暂存 pending | 0.03 ms | ~0 | ~0 | — | **0** |
| 确认时文件已删除 | 0.09 ms | ~0 | ~0 | — | **0** |

> 确认前零网络已用 mock 命中计数验证：暂存后命中 0；把图片删掉再确认会在读图阶段失败、仍命中 0。真正发送时 1×4 MB 图片的请求体 5.59 MB。
> `src/ai_vision.rs:382-441` 同时保留原始 `bytes` 和 base64 `data_uri`（约 1.33×），`content_parts`/`to_value`/`to_string` 又各复制一份；`src/state.rs:6240-6280` 在 `confirm_pending_ai` 内同步完成读图与请求体构建，2 张图约 ~110 ms、瞬时 ~56 MB。RSS 复核：2 张图后进程 RSS 增加约 34 MB。

### 2.7 真实网关（2 次免费 chat，与本地处理分开）

| 请求 | 路径 | 耗时 | 结果 | usage |
|---|---|---:|---|---|
| `GET /v1/models` | 仅检查清单（不算 chat） | 812 ms | HTTP 200，29 个模型 | — |
| 1 | app `chat_stream_with_agent`（流式） | **1264 ms** | `OK` | 无（SSE 未回 usage） |
| 2 | curl 非流式 | **643 ms** | `OK` | 8（7 prompt + 1 completion） |

> 同一模型、同样短 prompt；app 路径多出的时间主要是流式读取与网关转发，本地解析可忽略（见 2.2：10 KB 流式 poll 0.2 ms）。流式响应没有 usage 块，底部 stats 行拿不到 token 数（非流式 curl 有），仅影响信息展示。

## 3. 问题分级

**P0：无。**（没有崩溃、数据丢失或确定卡死；最重的是下面的 P1-1/P1-2，在 1 MiB 级回复时接近卡顿。）

| 级别 | 问题 | 证据 | 位置 | 建议 |
|---|---|---|---|---|
| **P1-1** | 每条 AI 消息每帧全量重渲染 Markdown；会话越长越贵 | 10×10 KB = 8.0 ms/帧；100 KB = 6.8 ms；1 MB = **50.9 ms**；线性于总字符数 | `view/right_panel.rs:306`（消息循环） | 按消息内容/revision 缓存渲染结果；流式时只渲染末尾一条并限长；长消息折叠/分页 |
| **P1-2** | 流式 delta 每段全量 `clone`，且 UI 与写线程共用一把锁 | 4 MB 无延时流：写线程 **1033 ms**、poll CPU **363 ms/43 帧≈8.3 ms/帧**；1 MB：176 ms 额外写线程 + 0.17 ms/帧 | `ai.rs:738,756`；`app.rs:544-562` | delta 用 `Arc<str>`/追加式缓冲；轮询只在有变化时取增量；缩短持锁区 |
| **P1-3** | 每次回复完成/切笔记都重写整个 `ai-chats.json`（克隆 + pretty JSON + 同步写盘） | 4 MB 会话 = **10.9 ms**，分配 8 MB，写 3.9 MB；随历史无界增长 | `state.rs:3331-3347`；`state.rs:898` | 按会话分文件或只写变更段；写盘移到后台线程/去抖 |
| **P1-4** | Vision 发送前的读图、base64、JSON、请求体全在 UI 线程 | 2×4 MB：load 56 ms + parts/value/body 56 ms ≈ **110 ms**，瞬时 ~56 MB；1 张图 confirm 已 33 ms | `state.rs:6240-6280`；`ai_vision.rs:382-441` | 把读图与 body 构建移到网络线程；`PreparedImage` 只留 data URI 或只留 bytes；减少中间 JSON 副本 |
| **P2-1** | pending 摘要每帧重建，并先把整个 prompt 展平 | 1 MiB prompt：**3.76 ms/次**、2.1 MB/次；pending 卡片渲染比空面板多 ~4.6 ms/帧 | `state.rs:5954`；`ai_confirm.rs:184,216` | 摘要只在 pending 变化时生成一次并缓存；`preview_text` 只扫描前 N 个字符 |
| **P2-2** | 发送前把完整历史克隆一遍再裁剪 | 4 MB 历史：confirm **22.9 ms**、分配 16.3 MB | `state.rs:6260` | 先按引用裁剪（或 `retain`/`truncate`）再只克隆保留的消息 |
| **P2-3** | LCS 临界点成本 12 ms/9.4 MB 分配，超过上限则退化 | 990×990 = 11.8 ms；1200×1200 = 2.95 ms | `ai_confirm.rs:547,593,629` | 可接受；若要更稳可下调 `LCS_CELL_LIMIT` 或按字节预算 |
| **P2-4** | 网关 SSE 未回 usage，流式回复缺少 token 统计 | app 流式 usage=None；非流式 curl 有 usage | `ai.rs` usage 解析 | 网关侧问题，记录即可 |
| **P2-5** | Vision 内存多份副本：bytes + data URI + parts + JSON + body | 2×4 MB 峰值 25 MB（load）→ 33.6 MB（body），常驻 19.6 MB | `ai_vision.rs:60-62,436`；`state.rs:6272-6275` | 与 P1-4 一起处理 |

## 4. 复现

探针源码：`scripts/perf/B4-probe.rs`（766 行，sha256 `13b4b337…`）。它是 `src/state.rs` 的子模块，所以只能在临时副本里注入，主工作树不动：

```bash
# 1) 只读复制 repo（不带 target / .git）
rm -rf /tmp/perf-b4/repo && mkdir -p /tmp/perf-b4
rsync -a --exclude target --exclude .git /path/to/runenote/ /tmp/perf-b4/repo/

# 2) 注入探针
cp scripts/perf/B4-probe.rs /tmp/perf-b4/repo/src/perf_b4_probe.rs
cat >> /tmp/perf-b4/repo/src/state.rs <<'EOF'

#[cfg(test)]
#[path = "perf_b4_probe.rs"]
mod perf_b4_probe;
EOF

# 3) release 跑全部探针（单线程，便于分配器计数）
cd /tmp/perf-b4/repo
cargo test --release perf_b4 -- --nocapture --test-threads=1
#   输出行格式：PERF|<场景>|<ms>ms|allocs=…|alloc_bytes=…|peak_live=…|rss_kb=…|hwm_kb=…

# 4) 可选的 1 次真实免费 chat（需要网关在 127.0.0.1:3435）
PERF_B4_GATEWAY=1 cargo test --release perf_b4_gateway_smoke -- --nocapture
```

网关核对（key 用环境变量，不写进命令历史/文档）：

```bash
curl -s http://127.0.0.1:3435/v1/models -H "Authorization: Bearer ${PERF_GW_KEY}" | head -c 400
curl -sS -o /dev/null -w 'HTTP %{http_code} total=%{time_total}s\n' \
  http://127.0.0.1:3435/v1/chat/completions \
  -H 'Content-Type: application/json' -H "Authorization: Bearer ${PERF_GW_KEY}" \
  -d '{"model":"bj-magpie/usa-magpie/generativelanguage-googleapis/gemini-2.5-flash-lite","messages":[{"role":"user","content":"只回复两个字：OK"}],"max_tokens":32,"temperature":0}'
```

构建复用说明：本 lane 把仓库已有的 `target/release` 以 reflink 复制到独立 `CARGO_TARGET_DIR`，避免整棵依赖重编；复现时直接用默认 target 即可（首次会多花几分钟编译）。

## 5. 限制

- 单机单次：omarchy / Xeon E5-2698B v3 / 8 vCPU；每个场景 2 轮取中位数，ms 级结果有 10–40% 波动，绝对值不可直接与其他机器比较，但相对量级和超线性趋势稳定。
- 流式场景用本地 mock SSE（可控 delta 大小/间隔），不是真实网关；真实网关只做了 2 次短请求（1 次 app 流式 + 1 次 curl 非流式），未测长回复的网络表现。
- “4 MiB PNG”是带合法 PNG 魔数的填充数据，不是可解码图片；本 lane 只测应用的读文件/校验/编码/请求体路径（应用本身不解码图片），真实图片的差异在网关侧。
- 分配器计数会给每次分配加原子操作，绝对耗时略偏高；RSS 是进程级，且多个场景共享同一测试进程，所以内存结论以分配器峰值为主、VmHWM 为复核。
- 未测 embedding / 付费模型 / 全库索引（按任务与额度红线）；未写真实 vault 或配置。
- 测试期间 `/tmp/perf-b4-*` 为临时目录；`scripts/perf/B4-probe.rs` 是唯一保留的探针源码。
