# Lane D · AI 遗留收口（2026-12-22）

分支 `feat/v22-ai-leftovers`，worktree `runenote-wt-v22-ai`，基线 `main@f40cb21`
（夜间并行计划 lane D）。目标来自多笔记 P1 的两条遗留：

1. 自动附相关笔记**每问一次就全库校验一次**；
2. 正文检索只有关键词 **AND**，两个词分居两篇时零命中。

## 1. 自动附带的节流 / 缓存

- `AiState` 新增 `auto_cache: Option<AutoAttachCache>`（`sig` / `vault_generation` / `at` /
  `hits` / `related`）。
- `auto_related_for` 先算签名：提问原文 + `ai_search` 的 scope、top_k、snippet_chars、
  total_chars + `search.max_hits` + 是否包含当前笔记 + 当前笔记 rel。
- 签名相同、`vault_generation` 相同、距上次计算 < `AUTO_ATTACH_CACHE_TTL`（30 秒）→
  直接返回缓存（零命中也缓存），**不调用** `ensure_body_cache` / 检索。
- 以下情况自然失效：换提问或设置（签名变）、任何 vault 安装 / rescan / 切换
  （`vault_generation` +1）、超过 TTL。保存笔记本身会删掉该笔记的 body 缓存条目，
  叠加 30 秒 TTL 上限，不会长期返回旧结果。
- 日志仍只记元数据，末尾新增 `cached=true|false`；命中缓存时 `search_ms=0`。

## 2. 检索 AND 无命中回退 OR

- `search::search_body` 保持先走原 AND 路径（同一行包含全部词）。
- 仅当 AND **零命中**且查询词 ≥ 2 时，调用 `search_body_any`：
  - 任一词出现即命中；
  - 排序分 = 命中词种数 × 100 + 标题命中词种数 × 50 + 出现次数（上限 20），
    同分按 rel / 行号稳定排序，最后截到 `max_hits`；
  - 片段围绕该行第一个命中的词。
- AND 有命中时结果与旧版逐字节相同（有专门回归测试）。

## 测试

- `search::tests`：OR 回退、AND 有命中不放宽、OR 排序（多词 > 标题加分）、上限。
- `state::multi_note_p1_tests`：签名缓存（第二次零 stat、换提问/rescan/TTL 失效）；
  检索回退（分居两篇可捞到，出现整行 AND 命中后只返回它）。

## 验收

- `RUSTUP_TOOLCHAIN=1.99.1 CARGO_TARGET_DIR=$PWD/target cargo check --bin runenote --tests`：0 warnings。
- 全量 `cargo test --bin runenote`。
- `git diff --check`。

## 遗留 / 合并点

- 只改了 `src/search.rs`、`src/state.rs` 的 AI 检索区（`AiState` + `auto_related_for`）、
  本文档与 `CHANGELOG.md` 一行；`src/ai.rs` 无需改动。
- 缓存基于 `vault_generation`：若其他 lane 之后在保存路径上提升代次，缓存会更早失效
  （行为更保守，无冲突）。本 lane 未 commit / 未推远端。
