# v0.4.0 验收评估报告（Wave 3 · evaluator）

> 日期：2026-12-20 · 分支：`main` · 基线：`3489f8f`（wave2b）
> 计划：[`PLAN-v0.4.0-ai-model-links-layout-2026-12-20.md`](PLAN-v0.4.0-ai-model-links-layout-2026-12-20.md) §3/§4
> 结论：**全部新增测试通过；全量 927 passed / 4 ignored；未发现功能性产品 bug**，
> 只记录 1 条低严重度的 Rune debug 告警（见「发现的问题」）。

## 1. 本次新增的测试

| 位置 | 数量 | 说明 |
|---|---|---|
| `src/v0_4_eval_tests.rs`（新文件） | **44** | 纯模块黑盒/负面 + State/UI harness（无 HTTP 的部分） |
| `src/acceptance_tests.rs`（追加） | **3** | 复用 `MockServer` / `EmbedMock` 的端到端确认与 vision 角色测试 |
| 合计 | **47** | 全部通过 |

`src/main.rs` 只增加了一行 `mod v0_4_eval_tests;`（文件自身以 `#![cfg(test)]` 包住，
非 test 构建不编译任何内容）。没有改动其他生产代码、配置或视图文件。

## 2. 执行命令与结果

```bash
RUSTUP_TOOLCHAIN=1.99.1 CARGO_TARGET_DIR=/home/solider245/AlmaProjects/runenote/target \
  cargo check --bin runenote --tests      # 0 errors, 0 warnings
RUSTUP_TOOLCHAIN=1.99.1 CARGO_TARGET_DIR=/home/solider245/AlmaProjects/runenote/target \
  cargo test --bin runenote              # 927 passed, 4 ignored, 0 failed (87.90s)
```

新增测试单独运行：`v0_4_eval_tests` 44 passed；3 条 acceptance 测试各自 1 passed。

## 3. 覆盖矩阵（要求 → 测试 → 结果）

### 3.1 AI 三槽位配置

| 要求 | 测试 | 结果 |
|---|---|---|
| 一个地址 + 三 model 继承 | `ai_config_one_address_three_models_inherit_address_and_key` | ✅ base_url/key 均继承顶层，model 各自独立，`FieldSource` 正确 |
| 三地址三 key 独立 | `ai_config_three_addresses_three_keys_stay_independent` | ✅ 三角色地址/key/model 互不串用（chat 来源为顶层） |
| 混合继承 | `ai_config_mixed_inheritance_per_field` | ✅ embedding 继承地址/独立 key；vision 独立地址/继承 key |
| 旧 config 兼容 | `ai_config_legacy_json_is_compatible_and_disables_new_roles` | ✅ 旧 JSON 可解析，`confirm_before_send=true`，embedding/vision 因无 model 禁用 |
| 坏类型容错 | `ai_config_wrong_field_types_fall_back_safely` | ✅ 逐字段回退安全默认；整值非对象 → 默认；未知字段忽略 |
| 校验/收敛 | `ai_config_validation_reports_errors_and_clamps_without_keys` | ✅ 非法 URL 为 error，坏 model 为空为 warning，clamp 生效，文本无 key |
| `ai-config --json/--check` 不输出 key、坏配置非零 | `ai_config_cli_json_and_check_never_print_any_role_key`（另 `main.rs` 既有单测） | ✅ 三角色 key 均不出现在 JSON/文本；坏类型仍 exit 0（仅有 warning）；非法配置 `--check` exit 1；`--json` 单独 exit 0 |
| `/v1/chat/completions` 按 role 用 base/model/key | chat：既有 `ai_streaming_e2e_uses_enabled_skills_and_note`；embedding：既有 `embedding_index_builds_from_the_embedding_role_and_is_incremental`；vision：新增 `ai_vision_uses_vision_role_and_attaches_image_only_after_confirm` | ✅ 三者分别验证了各自 role 的 key/model/地址 |

### 3.2 双确认

| 要求 | 测试 | 结果 |
|---|---|---|
| 默认 confirm=true，改写/总结/翻译/检查笔记不立即发 HTTP | `ai_pre_send_ui_stages_every_action_cancels_and_sends_once` | ✅ 四个动作逐个点击，mock 请求计数始终 0 |
| 出现 pending 且可 cancel（仍 0、消息不变） | 同上 + `ai_confirm_cancel_sends_no_http_and_confirm_uses_the_chat_role`（既有） | ✅ `ai-pending-cancel` 后 pending 清空、消息为空、0 请求 |
| 点 `ai-pending-send` 才发（恰好一次） | `ai_pre_send_ui_stages_every_action_cancels_and_sends_once` | ✅ 1 次请求，Bearer chat key + chat model |
| `ai-append-{i}` 只生成 `pending_apply` | `apply_ui_card_cancel_copy_and_confirm` / `apply_confirm_cancel_and_copy_write_only_on_confirm` | ✅ 生成预览时磁盘字节不变 |
| `ai-apply-cancel` 后磁盘字节不变、无 dirty | 同上 | ✅ 字节级相等 + `dirty == false` |
| `ai-apply-confirm` 后才保存且内容/diff 一致 | `apply_ui_card_cancel_copy_and_confirm` + `apply_preview_append_diff_matches_the_final_text` | ✅ 落盘内容 == `preview.proposed()`；diff 的 Same+Add / Same+Del 可精确重建新旧文本 |
| `ai-apply-copy` 不写盘 | `apply_ui_card_cancel_copy_and_confirm` | ✅ 只出现「已复制」toast（clipboard 由 poll 取走），文件不变 |
| 关闭 confirm_before_send：动作直接发，应用确认仍保留 | `ai_confirm_off_sends_directly_but_apply_confirmation_stays` | ✅ 无 pending、直接 1 次请求；`ai-append` 仍生成预览，取消不写 |
| 选区替换取消不写 / 确认正确 | `replace_selection_preview_cancel_and_confirm` | ✅ 取消后文件字节不变；确认后内容 == 预览且选区被替换 |
| 空/错误/越界拒绝 | `apply_preview_state_rejects_empty_error_and_out_of_range` | ✅ 越界 index、空回答、错误气泡、user 消息、越界 range、空链接目标全部返回 false 且无预览 |
| 链接预览取消/确认 | `insert_link_preview_writes_only_after_confirmation_and_never_creates_target` + `links_panel_renders_four_sections_and_converts_a_mention_after_confirm` | ✅ UI 路径：取消字节不变；确认后写入 `[[Alpha.md]]` |

### 3.3 链接

| 要求 | 测试 | 结果 |
|---|---|---|
| 出链/反链 | `link_graph_outgoing_backlinks_aliases_and_case_insensitive_mentions` | ✅ `[[Beta\|bee]]` 解析、首个出现行号、反链来源 |
| 未链接提及：别名/大小写 | 同上 | ✅ frontmatter alias 与大小写不敏感匹配 |
| 阈值（ASCII ≥3、CJK ≥2）与词边界 | `link_graph_mention_thresholds_and_word_boundaries` | ✅ `AB` 不命中、`水星` 命中、`Long` 不匹配 `Longer` |
| 代码块排除 | `link_graph_skips_fenced_and_inline_code_for_mentions` | ✅ 只有普通行命中（行号 5） |
| 相关（语义优先/关键词回退/去重/limit） | `link_graph_related_falls_back_to_keywords_and_prefers_semantic` | ✅ 入链得分最高；同 rel 语义项优先；limit 0 为空 |
| 不存在的链接不创建文件 | `link_graph_building_never_creates_notes`、`insert_link_preview_writes_only_after_confirmation_and_never_creates_target` | ✅ 目录清单前后一致，`Ghost.md` 不存在 |
| `links` 面板四段渲染与打开 | `links_panel_renders_four_sections_and_converts_a_mention_after_confirm` | ✅ `links-panel` + 出链/反链/未提及/相关条目；点出链切换到目标笔记 |
| `preview_insert_link` 确认/取消 | 同上 + `insert_link_preview_...` | ✅ 取消不写；确认后写入 |
| 未链接提及转为链接 UI | `links_panel_renders_four_sections_and_converts_a_mention_after_confirm` | ✅ 可测并已测：`links-mention-link-0` → diff → 取消/确认 |

### 3.4 Embedding / Vision

| 要求 | 测试 | 结果 |
|---|---|---|
| 禁用 role 不发 HTTP | 既有 `embedding_index_builds_from_the_embedding_role_and_is_incremental`；`vision_role_disabled_stages_nothing_and_confirmation_reads_no_image` | ✅ 两者都断言 0 请求 / 不生成 pending |
| embedding 增量（未变不重算） | `embed_index_update_is_incremental_and_drops_deleted_notes` | ✅ 第二次 update 回调 0 次；改 hash 只重算 1 篇；删除的条目被移除 |
| 坏索引回退 | `embed_index_damaged_files_fall_back_to_empty_index`、`damaged_embedding_index_falls_back_to_keyword_related` | ✅ 坏 manifest/版本不符 → `Damaged` + 空索引；相关笔记退回关键词，不 panic |
| 失败保留旧向量 / 维度校验 | `embed_index_keeps_old_vector_on_failure_and_rejects_bad_vectors` | ✅ 失败保留旧 sha/vector；维度不一致与空向量记为失败 |
| 模型切换重置 | `embed_index_model_change_resets_and_search_skips_bad_queries` | ✅ 换 model 清空；坏查询（维度不符/空/NaN 类）安全返回空 |
| 后台重建只写 app_dir/ai-index、不改 vault | 既有 `embedding_index_builds_from_the_embedding_role_and_is_incremental` | ✅ manifest/vectors 在 `app_dir/ai-index/<vault-key>/`，vault 无 `.runenote` |
| vision 图片上限 | `vision_rejects_too_many_images_and_bad_extensions` | ✅ 3 张 → `TooManyImages`；`.txt` → 不支持 |
| 路径穿越/绝对/隐藏/URL 拒绝 | `vision_rejects_traversal_absolute_hidden_and_url_paths` | ✅ `../`、绝对路径、`.` 开头目录、URL 全部拒绝；缺失文件 → NotFound |
| 大小/空/魔术数 | `vision_enforces_size_non_empty_and_image_magic` | ✅ >4 MiB、空文件、伪后缀拒绝；合法 PNG 的 data URI 可解码回原字节 |
| 禁用/确认前不发图 | `vision_role_disabled_stages_nothing_and_confirmation_reads_no_image`、`ai_vision_uses_vision_role_and_attaches_image_only_after_confirm` | ✅ 禁用时无 pending；确认前 mock 0 请求；确认后附带 image_url content part |
| 请求体构造 | `vision_request_body_puts_text_first_then_images` | ✅ 文本在前、图片在后，model/stream/max_tokens/temperature 正确 |

### 3.5 布局 / 视图 / 默认预览

| 要求 | 测试 | 结果 |
|---|---|---|
| 三预设 `set_layout` | `layout_three_presets_have_distinct_shells`、`layout_switch_through_state_persists_and_syncs_panel_widths` | ✅ 三套显隐/宽度/中栏模式不同；切换落盘并同步 `left_width/right_width` |
| `layouts.json` 自定义 / clamp / 坏 JSON / 无效名 | `layout_custom_json_overrides_clamps_and_repairs`、`layout_bad_json_falls_back_to_builtins_with_a_note`、`layout_roundtrip_persists_custom_and_migrates_legacy_widths` | ✅ 自定义布局保留；宽度/比例/阅读列 clamp；重复 tab 去重、activeTab 修复；坏 JSON 回退内置并有诊断；无效名不改 active |
| shell 显隐/宽度（state effective） | `layout_three_presets_have_distinct_shells`、`layout_switch_through_state_persists_and_syncs_panel_widths` | ✅ 以 `effective_layout()` + 状态宽度验证（像素级截图留给 qa-real-vault） |
| 默认已有笔记 preview、空白/新建 edit | `opening_existing_note_defaults_to_preview_without_writing` | ✅ 含 `open_existing_in_preview=false` 的旧行为与每日笔记 |
| `open_note` 读预览不改文件 | 同上 | ✅ 字节级相等 |
| `views.json` roundtrip/查询 | `views_store_roundtrip_queries_and_leaves_notes_untouched`、`saved_views_state_queries_bad_json_and_keeps_vault_files` | ✅ 保存/重载；关键词+文件夹+标签过滤；大小写不敏感并集 |
| 坏 JSON 回退 | `views_bad_json_and_duplicate_names_fall_back_safely`、`saved_views_state_queries_bad_json_and_keeps_vault_files` | ✅ 坏文件 → 空视图集；重复/空名被跳过 |
| 不改变 vault 文件清单 | `views_store_roundtrip_queries_and_leaves_notes_untouched` | ✅ 扫描笔记列表不变，`.runenote` 不参与扫描/同步 |
| settings 新控件键存在 & 切换 layout 生效 | `settings_layout_and_ai_controls_are_wired` | ✅ 三张预设卡、左右显隐/宽度、中栏模式、views 计数、AI 三角色字段与发送前确认键都存在；点 `layout-preset-reading` 立即生效并落盘 |
| CLI `layout --list/--use/--json` 退出码 | `layout_cli_with_bad_json_falls_back_and_exit_codes_hold`（另 `main.rs` 既有单测） | ✅ 坏 JSON 下 list/json 仍 0；未知名 1；缺名字 2；合法名 0 且重写有效文件 |

### 3.6 安全 / 工程

| 要求 | 证据 | 结果 |
|---|---|---|
| 日志/错误/CLI 不含真实或假 key | `ai_config_cli_json_and_check_never_print_any_role_key`、`pending_action_summary_redacts_keys_and_validates_ranges`、`embedding_response_parser_and_client_redaction`，以及既有 embedding 测试对日志的断言 | ✅ 三角色 key、prompt/URL/query 中的 key、EmbeddingClient Debug 均被隐藏 |
| `#![deny(unsafe_code)]` 无违背 | crate 根已有该属性；`cargo check --bin runenote --tests` 在 deny 下通过，新文件不含 `unsafe` | ✅ |
| `cargo check --tests` 0 warnings | 见 §2 | ✅ |
| 全量 `cargo test --bin runenote` | 见 §2 | ✅ 927 passed / 4 ignored |

## 4. 失败与缺口

**失败：无。** 47 条新增测试全部通过，全量测试 0 失败。

**未覆盖 / 由其他 lane 覆盖（如实说明）：**

- **真实网关 smoke**（文字/embedding/vision 实际请求）未跑：本 lane 不允许写真实 key，也没有可用网关；由 `eval-roles-models` 文档与发布前 smoke 覆盖。
- **8126 篇真实库性能/截图**：由 `qa-real-vault` lane 负责；本 lane 只验证逻辑正确性与状态层。
- **像素级 shell 显隐**：`Runtime` 树能验证控件存在与状态生效，但不做逐像素布局断言；三套布局截图属于 qa-real-vault。
- **`ai-config`/`layout` 二进制进程级退出码**：在 `--bin` 单元测试里没有 `CARGO_BIN_EXE_*`，因此直接调用同一套 CLI 函数（`ai_config_cli` / `layout_cli`）验证退出码；`main.rs` 既有单测同样如此。
- **不存在的出链点击**：链接面板对未解析出链只显示「未找到」，本来就没有点击处理器（设计如此），因此没有「点击后建文件」的 UI 路径可测；用「构建/预览前后目录清单不变」验证不创建文件。
- **日志 redaction 的更多错误路径**：已有 `log` 模块单测 + 既有 embedding 日志断言覆盖，本 lane 未重复。

## 5. 发现的问题

| 严重级别 | 问题 | 证据 |
|---|---|---|
| **低** | 设置页切换分区时 Rune 报 unkeyed sibling 身份重排告警：`rune: unkeyed sibling shift under "kit-root/settings-layer/settings-dialog/body/settings-body/settings-content/#0" (9 -> 18 unkeyed children; reused ...): give dynamic siblings .key(...) (debug builds only)`。仅 debug 构建提示，未观察到功能错误，但动态分区内容缺少 key 可能导致未来元素状态错位。 | 运行 `settings_layout_and_ai_controls_are_wired` 从「通用」切到「AI」时的 stderr。 |

没有发现其他产品 bug；所有断言均按预期通过。
