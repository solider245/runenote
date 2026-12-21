# Lane E · embed-index CLI（2026-12-22）

总计划：`docs/PLAN-2026-12-22-overnight.md`（Lane E）。

## 目标

给整库 embedding 索引一个可断点续跑、可限量、默认不联网的 CLI：

```text
runenote embed-index [--status | --dry-run | --apply] [--limit N] [--batch N] [--json] [--vault <path>]
```

用途：对着大库（如 8128 篇）分多次、少量地建索引，随时中断、随时续跑，不烧额度。

## 行为契约

| 参数 | 含义 |
|---|---|
| `--status` | 只读状态：索引文件状态、模型/维度/向量条数、笔记数、已建/待建、陈旧条目、请求估算。不发请求。 |
| `--dry-run` | 只读计划，与 `--status` 走同一条只读路径；`mode` 字段不同。**默认（不带 `--apply`）就是它**。 |
| `--apply` | 真正发送 embedding 请求（唯一会联网的开关）。与 `--status` / `--dry-run` 互斥。 |
| `--limit N` | 本次最多尝试 N 次请求（失败也计入）。不传 = 不限。只读模式下只影响「本次计划」。 |
| `--batch N` | 断点粒度：每 N 条成功就落盘一次（默认 100）。接口本身是单条请求，不做 HTTP 批处理。 |
| `--json` | 机器可读输出（失败时为 `{"ok":false,"error":"..."}`）。 |
| `--vault <path>` | vault 目录；缺省依次取 `RUNENOTE_VAULT`、`config.json` 的 `vault_path`。 |

退出码：`0` 正常；`1` 运行期错误（vault 不存在、索引保存失败）；`2` 参数/配置错误
（未知参数、`--limit 0`、embedding 角色未配置却 `--apply`）。

## 数据与安全

- 只读 vault；唯一写入是 `app_dir/ai-index/<vault-key>/`（`manifest.json` + `vectors.bin`，
  0600 原子写）。不写笔记、不写 config。
- 断点续跑靠已有的增量语义：`(rel, sha256)` 未变就不请求。中断后重跑只补未建/变更的笔记。
- `--batch` 每 N 条成功保存一次，避免跑到一半崩溃丢掉全部已花的请求。
- 连续失败 3 次（`state::EMBED_MAX_CONSECUTIVE_FAILURES`）自动停，防止对坏端点白烧额度。
- **key 永不打印**：输出只有 `KeyStatus`（是否配置 + 长度）；错误信息沿用 `embed.rs` 的脱敏。
- 模型与索引里记录的不同：`--apply` 时按现有应用语义重建（旧向量不可比），只读模式给出警告。

## 文件所有权

- 新增 `src/embed_cli.rs`：参数解析、只读计划、`--apply` 循环、JSON/文本输出、单测（含 mock HTTP）。
- `src/embed.rs`：只加 `EmbedIndex::update_capped`（限量 + 检查点 + 连续失败停止，不清除不在本次输入里的旧条目）及其单测。
- `src/main.rs`：`mod embed_cli;`、help 一行、`embed-index` 分发。
- 本文档与 `CHANGELOG.md` 一行。

## 验收

1. `RUSTUP_TOOLCHAIN=1.99.1 CARGO_TARGET_DIR=$PWD/target cargo check --bin runenote --tests`：0 warnings。
2. 全量 `cargo test --bin runenote` 通过。
3. `git diff --check` 干净。
4. mock HTTP 单测覆盖：只读不发请求、`--limit` 截断、`--batch` 落盘后增量续跑、连续失败停止、key 不出现在文本/JSON 输出。
5. 不实际请求 8128 次免费额度；测试只用本地 mock 或必然拒绝连接的地址。

## 回滚

独立 worktree/branch（`runenote-wt-v22-embed` / `feat/v22-embed-cli`），未合入可直接丢弃；
合入后 revert 对应 commit 即可。索引是派生缓存，删掉 `ai-index/<vault-key>/` 可重建。
