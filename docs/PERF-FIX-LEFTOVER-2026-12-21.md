# RuneNote 性能遗留清理结果（2026-12-21）

> 基线 `942c2c2`（+ 契约 `b47bd43`），回退 tag `rollback/pre-perf-leftover-2026-12-21`。3 条免费线程（Alma thread：`mxwv99lb05kgtspgsni` / `mxwv9akqfpkg11krjkp` / `mxwvaxichl7s2z1kcmt`，全 Savant）并行；主线复核、集成、测试、提交。未 push、未发版、未部署。

## 1. 修复与实测

| Lane | 文件（互斥） | 修复 | 实测（debug 口径，lane 临时探针） |
|---|---|---|---|
| L1 | `src/state.rs`, `src/vault.rs`, `src/view/right_panel.rs` | **P1-3 侧栏树**：`Vault` 加惰性 `TreeIndex`（`OnceLock`，手动 Clone 重置），预排序目录/名称/Recent；`tree_rows_page` 只遍历可见行，Recent 用 `NoteMeta.mtime`，不再每帧建 `BTreeMap`/`fs::metadata`。**P1-6 链接页**：`RightPanelCache` 按 rel/索引指针+长度/查询向量哈希/vault generation/图指针+签名缓存 semantic/links/related；`links/rp` 不再每帧 `search_top_k` + titles HashMap。**B4 P1-1**：AI 消息渲染 `El` 按槽位+长度+精确内容+调色板/字体/宽度签名缓存，流式末尾消息不入缓存。**P1-10 查找**：ASCII BMH、非 ASCII 首字符候选；`find_poll` 不克隆 draft，内容哈希兜住同长度改动。**P2**：`flush_ai_chat` 未变化提前返回。 | 8k 树：Name **13.2ms→0.084ms**、Recent **12.0ms→0.068ms**（首次 26ms 一次）；1MiB 无命中查找 **473.5ms→18.0ms**；1.5MiB AI 回复 **7882ms→29ms**（clone El 28ms 为下限）；8k×768 语义相关 **147.7ms→0.16ms** |
| L2 | `src/view/editor.rs`, `src/app.rs` | **B3 P1-3**：`preview_key_hash` 只对 `preview_source()` 实际渲染切片（未展开≤200KB；展开仍全量）做 FNV+总长度，`PreviewCache::get` 精确 source 比较保留；`app.rs` poll 去无意义 toast clone、draft 同步用 `clone_from` | 5MB 未展开 preview key **11.07ms→0.422ms**（约 26×，B3 基线 12.1ms）；`PreviewCache` 语义测试保留 |
| L3 | `scripts/wow-smoke.sh`, `docs/WOW-SMOKE-2026-12-21.md` | wow 可复用 CLI/MCP 冒烟脚本（`<exe> [vault]`，自动探测 `mcp-serve`，临时目录 trap 清理，ProcessStartInfo 读取 GUI exe 输出/exit） | wow WOW-TEST + 0.4.2 exe：`--version`/`check-note`（3 files）/`layout` 全 PASS，`SUMMARY|fail=0`；MCP 两步 SKIP（0.4.2 无 `mcp-serve`，报文已在本机 HEAD debug 旁证）；主线复跑同结果 |

## 2. 未安全修 / 留作下轮
- **455KB 切编辑首帧 ~0.8–3s**：瓶颈在 rune 依赖内 TextArea 全量文本 shaping/layout（`TextEdit::new` 0.36ms、`set_mode` 0.13ms、视图构建 0.54ms，首帧 3.03s 合成密集中文；次帧 52ms；`max_height`/`animate_edit_layout` 路径无收益已回滚）。不改编辑/选择/撤销/保存语义无安全修法；需上游视口级 shaping/分页或换大笔记编辑策略。
- 未做：pending 摘要缓存（`summary_lines` 仅短字符串，缓存失效风险>收益）；`refresh_vault` 第二次 `scan_signature` 全遍历（签名必须与外部变更检测逐位一致，重构风险不对等）；`El` 深拷贝是框架下限（1.5MiB 28ms），进一步需 rune `memo` 占位，留候选。
- L3 限制：wow 上 0.4.2 无 `mcp-serve`；后续带 `mcp-serve` 的新 Windows exe 直接重跑 `./scripts/wow-smoke.sh <exe>` 即可（当前 omarchy 无 Windows 交叉工具链，本地未编新 Windows exe）。

## 3. 验收（主线）
- `cargo check --bin runenote --tests`：0 warnings。
- `cargo test --bin runenote`：**995 passed / 8 ignored / 0 failed**（90.03s）。
- `scripts/run-acceptance.sh`：**ALL ACCEPTANCE CHECKS PASSED**（247 秒）。
- `scripts/guardrails.sh`：OK（README/AGENTS 测试数更新 995）。
- wow 基线复跑：`./scripts/wow-smoke.sh dist-final-0.4.2/runenote-0.4.2-windows-x64.exe` → `SUMMARY|fail=0`。
- 并行模型备注：Savant 3 条 Alma thread 并行成功；尝试把 `nv-light` 派给 L3 时 Alma thread 模型被静默回退成 `opencode-go/deepseek-v4.1-flash`（非目标免费模型），已立即删除并换 Savant，未让它继续跑。
