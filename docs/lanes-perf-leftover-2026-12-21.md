# RuneNote 性能遗留清理 lanes（2026-12-21）

基线：`HEAD=942c2c2`（main，本地 ahead 5，未 push），`cargo test` 986 passed / 7 ignored，`cargo check --tests` 0 warnings，`git` clean。回退 tag：`rollback/pre-perf-leftover-2026-12-21`。
范围：`docs/PERF-FIX-2026-12-21.md §3` 仍未做的性能项。**不做**：发版/部署/push、改真实 vault/配置、装依赖、重构无关 UI、改其他 lane 文件、动 `docs/perf` 旧报告。
测试约束：测试/验收统一在 `wow` 机器（`ssh wow`，Windows WOW-TEST）跑真实应用；代码单测可在 omarchy 跑 `cargo test`，不碰 P16、不调用鼠标/computer-use。

## 所有权（互斥）
- **L1 (savant)**：`src/state.rs`, `src/vault.rs`, `src/view/sidebar.rs`, `src/view/right_panel.rs`（可加这些文件内测试）。
- **L2 (savant)**：`src/view/editor.rs`, `src/app.rs`（可加这些文件内测试）。
- **L3 (nv-light)**：`scripts/wow-smoke.sh`, `docs/WOW-SMOKE-2026-12-21.md`。
- 主线：集成、文档更新、最终测试/验收/commit；`docs/lanes-*` 由主线维护。
- 只读，谁都不许改：`src/agent_tools.rs`, `src/mcp_server.rs`, `src/search.rs`, `src/views.rs`, `src/ai.rs`, `src/embed.rs`, `src/links.rs`, `Cargo.toml`。

## L1 任务
1. **P1-3 侧栏树/Recent**：`tree_rows_page` 每帧重建两个 `BTreeMap`（8k 库 ≥8126 个父路径 String）并 `TreeSort::Recent` 对每篇 `fs::metadata`。改为派生索引/缓存（可在 `Vault` 或 `AppState` 加字段，但必须处理新建/删除/重命名/刷新/切库后的失效；所有 `Vault { .. }` 字面量只能改 L1 文件里的 5 处）；Recent 直接用 `NoteMeta.mtime`；`tree_rows_page` 公共签名/测试兼容。目标是空闲帧无文件 stat、8k 库构建分配 O(可见行数) 量级；加回归测试（可在测试里用临时文件/计数或等价结构断言，确保 Recent 排序仍正确）。
2. **P1-6 链接页语义/相关缓存**：`view/right_panel.rs` 每帧 `semantic_related_view` 调 `search_top_k` + 重建 `titles` HashMap；`links`/`related` 也每帧重建。按 `(active_rel, embed index generation/内容版本, vault generation, link graph generation)` 缓存结果（`view` 只有 `&AppState`，可用内部可变缓存 / 版本号字段；必须在 embed 索引构建/重载、vault 刷新/切库、保存笔记、链接图重建时失效；不能返回过期 rel）。无索引/索引空时走原逻辑；切笔记后结果与旧逻辑一致。加缓存命中/失效测试（可统计 search_top_k 调用或等价）。
3. **B4 P1-1 AI 长回复每帧渲染**：`right_panel.rs` 每条消息每帧 `wikilinks_to_markdown` + `Markdown::new(...).build(k)`（1MiB 50.9ms）。实现安全缓存（按内容 hash+len+主题/字体/宽度等渲染 key 缓存 `El`；`El` 是 Rc-backed clone；注意链接 handler 行为 `handle_ai_link` 与 `追加到笔记` 按钮仍正常），流式时只重新渲染变化的末尾消息/限制重渲染频率；必要时对超长消息提供折叠/截断提示但不要破坏“追加到笔记”。基线不回归普通消息/错误消息/空回复/链接点击测试；加测试或探针证明重复帧不重复 Markdown build。
4. **P1-10 查找栏**：`find_matches`/`find_at` ASCII 快路径（BMH/windows + eq_ignore_ascii_case；非 ASCII 先按首字符定位候选）；`find_poll` 不克隆整份 `tab.draft`，直接借用；长度相同但内容改动的问题若可安全修（如 dirty/版本/hash）一并处理。1MB 无命中目标 <5ms；结果与现有 `find_matches_*` 测试逐项一致，补 1MB 性能/正确性测试。
5. **P2 pending 摘要 / flush_ai_chat**：`state.rs` pending 摘要（`summary_lines` 每帧）如能安全缓存则缓存；`flush_ai_chat` 4MB 10.9ms 可安全减轻则不破坏原子写/内容/测试。不要把 `switch_vault` 改成大重写；若有余力可去掉 `refresh_vault` 重复 `scan_signature` 全量遍历（安全才做并说明）。
6. 验收：`RUSTUP_TOOLCHAIN=1.99.1 CARGO_TARGET_DIR=/home/solider245/AlmaProjects/runenote/target cargo check --bin runenote --tests` 0 warnings；`cargo test --bin runenote state::` / `view::` 及全量受影响测试通过（最终主线复跑全量）；不 commit/push；回 3 行（改了什么/证据/遗留）。

## L2 任务
1. **B3 P1-3 预览 key 每帧全量哈希**：`view/editor.rs::preview_key` 对完整 `tab.draft` 调 `preview_source_hash`（5MB 12.1ms/帧）。只哈希实际渲染的 `preview_source(&tab.draft, s.preview_full)` 切片（≤200KB；未展开时）并把总长度混入 key/或 `PreviewKey` 增加总长度字段（保持 `PreviewCache::get(key, source)` 的精确 source 比较与全部现有预览缓存测试）；`expanded=true` 时哈希全量。目标 5MB 未展开预览 key <1ms；CI/测试验证截断外尾部同长度改动命中缓存且 source 正确、总长度变化失效、展开后变化失效。
2. **大笔记 455KB 切编辑帧 799ms**：分析是否能在不改变编辑功能/不丢字/不引入新依赖前提下降低（例如大文本 editor 渲染策略、按需布局、避免每帧重复测量）；若风险大无法安全修，记录分析证据与可行方案，不要硬改坏编辑/选择/撤销/保存测试。
3. `src/app.rs` 内如有顺手且安全的小热点（如轮询全量 clone）可修；不碰 state.rs。
4. 验收：`cargo check --tests` 0 warnings；`cargo test --bin runenote view::` / `app::`（或相关全量）通过；不 commit/push；回 3 行含实测前后（preview hash/editor）。

## L3 任务（wow 测试）
- 在 `wow`（`ssh wow`，PowerShell：`powershell -NoProfile -Command "..."`，用户 `alma`，无 P16 操作）准备可重复冒烟脚本 `scripts/wow-smoke.sh <exe> [vault]`：
  1) scp `dist-final-0.4.2/runenote-0.4.2-windows-x64.exe`（或参数指定 exe）与临时 fixture vault 到 `C:\Users\alma\rn-wow-smoke\`（不要放真实 vault/凭据）。
  2) 通过 ssh 跑 CLI 冒烟：`--version`；`check-note --all --vault <temp> --json`；`mcp-serve --vault <temp> --access observe` 的 stdio 往返（initialize/tools/list/list_notes/write 拒绝、不落盘）；`mcp-serve --access allow-all` 在 temp vault 上 `write_note` 成功且文件存在；`layout --list --json`（临时 app dir）。PowerShell 下注意 UTF-8/引号/退出码，不打印 key。
  3) 记录结果到 `docs/WOW-SMOKE-2026-12-21.md`（wow 主机名、exe sha256、每个命令 exit/关键输出、耗时、限制）；脚本可复用于后续新 exe（如之后发版前）。
  4) **不要操作 GUI 鼠标**、不改 P16、不写真实 vault/config；跑完清理 wow 上的临时目录（保留脚本本身在仓库）。
- 验收：在 wow 上实际跑通并把真输出写进报告；不 commit/push；回 3 行（改了什么/证据/遗留）。

## 验收（主线）
- `cargo check --bin runenote --tests` 0 warnings；全量 `cargo test --bin runenote`；`scripts/guardrails.sh`；acceptance 全绿；最终用 L3 脚本在 wow 跑新 build/0.4.2 基线；主线程逐条复核数字；只本地 commit（暂不发版/不 push）。


## 结果（主线）
- L1/L2/L3 全部完成；数字与验收见 `docs/PERF-FIX-LEFTOVER-2026-12-21.md` 与 `docs/WOW-SMOKE-2026-12-21.md`。
- 全量 995 passed / 8 ignored，check 0 warnings，acceptance 247s，guardrails OK；只本地 commit，未 push/发版。
