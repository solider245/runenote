# Lane C · v05-onboarding（首次引导 + AI 接管笔记）

目标：解决 #6 首次使用无引导、无法一键让 AI 接管当前笔记。

## 允许修改的文件（仅限你的独立 worktree）
- 新增 `src/view/onboarding.rs`（并在 `src/view/mod.rs` 声明 `pub mod onboarding;` + 根层构建 overlay；不要改 tab_bar/editor_header/sidebar）
- `src/state.rs`（新增 Config 字段与 onboarding/AI takeover 状态、方法、COMMANDS 命令；不要改 SettingsSection 默认/设置搜索、不要改 open_note 性能逻辑）
- `src/view/right_panel.rs`（AI 面板空态 / 接管卡片；不要改 links/outline 逻辑）
- `src/main.rs`（如需要把 onboarding module 注册/测试 runtime 不需要改）
- tests 放新 `onboarding.rs` / `state.rs` / `right_panel.rs`；不要动 `src/acceptance_tests.rs`。

## 必须实现
### 1) 首次引导（onboarding）
- Config 新字段：`onboarding_done: bool`，serde default 为 `true` 还是 `false` 需自定：**旧 config 缺失时不要让老用户每次启动都被挡住** → 建议字段 `onboarding_version: String`（默认空），首次启动条件为 `!onboarding_done` 且（无字段/新安装）；请采用 `onboarding_done: bool` 并显式处理：`load_config` 对缺失字段默认 `true`? 不，要在 `Config::default()` 设 false，旧配置通过 serde 默认会变 false → 会弹一次，用户可跳过并持久化；测试旧配置兼容。选择一种清晰语义并在测试里钉住：**全新配置显示引导；跳过/完成后持久化不再显示**。
- `AppState` 新状态 `onboarding_open: bool`、`onboarding_step: u8`（或等价）；启动时若无 `config.onboarding_done` 则 `onboarding_open = true`。
- UI（`src/view/onboarding.rs`）：使用 `Dialog` 或 overlay 卡片，三步（可同页分步，提供「下一步」「跳过」「完成」）：
  1. **Vault**：显示当前 vault 路径/笔记数/扫描状态；「切换/打开其他 Vault…」按钮复用现有 `open_vault_switcher()` 或 `start_vault_picker()`；「下一步」。
  2. **AI**：Base URL / API Key / Model 简洁表单（初始值来自 `config.ai`，state 保存为 onboarding edits 或直接编辑 config 草稿，保存时才写入 config）；「测试连接」可复用 `start_ai_test()`（或仅提示先去设置 AI 测试）；「稍后配置」跳过 AI 直接下一步；「保存并下一步」写入 `config.ai.base_url/api_key/model` 并 `persist_config()`。
  3. **开始**：三个动作卡：`写一篇笔记`（`new_note()` 并关闭引导）、`从剪贴板新建`（`clipboard_new_pending = true` 并关闭）、`让 AI 接管当前笔记`（调用 `begin_ai_takeover()`；若 AI 未配置则按钮禁用并提示「先配置 AI」）、`先逛逛` 关闭。
- 关闭/跳过/完成均置 `onboarding_done = true` 并 `persist_config()`；引导状态只写 `config.json`，不写 vault。命令面板新增 `onboarding`（“打开首次引导/使用引导”）可重新打开（重置 step=0）。
- 关键 test keys：`onboarding`、`onboarding-vault`、`onboarding-next`、`onboarding-skip`、`onboarding-ai-base`、`onboarding-ai-key`、`onboarding-ai-model`、`onboarding-ai-save`、`onboarding-start-note`、`onboarding-start-ai`、`onboarding-finish` 等。

### 2) AI 接管当前笔记
- `AppState::begin_ai_takeover()`：要求当前有 active tab；切到 `View::Notes`、`right_tab = RightTab::Ai`、`ai.include_note = true`；预填输入框（`ai.input = TextEdit::new("请先阅读当前笔记，总结要点并给出可继续补充的建议；不要直接修改文件。")`）并聚焦；**不自动发送请求、不写任何文件**；若 AI 未配置（base_url/model/api_key 为空）则给 toast 提示并打开设置→AI（或保持引导），不要发请求。
- AI 面板空对话（无 messages）时显示引导卡片：AI 未配置 → 提示「AI 未配置」+ 按钮 `去设置 AI`（打开 SettingsSection::Ai）；已配置 → 快捷动作按钮：`总结当前笔记`（调用现有 `stage_ai_summarize` 或等价）、`检查笔记`（`send_ai_check_note`）、`改写当前笔记`（`stage_ai_rewrite`）、`让 AI 接管当前笔记`（`begin_ai_takeover`）。按钮不要绕过现有发送前确认/写回确认。
- 命令面板新增 `ai-takeover`（“AI 接管当前笔记”）。
- 不改 AI 请求/写回/确认核心逻辑；不改 mcp-serve。

## 测试与验收
- `cargo check --bin runenote --tests` 0 warnings。
- `cargo test --bin runenote` 全量通过；至少新增：
  - 全新 setup 后 `onboarding_open == true`；关闭/跳过/完成后 `config.onboarding_done == true` 且重载 config 保持；
  - 引导步骤切换与 AI 表单保存/跳过不写 vault；
  - `begin_ai_takeover` 在有当前笔记且已配置 AI 时设置 right_tab/include_note/input 占位符、不产生消息；无当前笔记/未配置 AI 安全；
  - AI 面板空态渲染未配置 CTA 与已配置快捷动作；
  - 现有 AI 面板/多笔记 P1 测试保持通过。
- `scripts/guardrails.sh` OK；不 commit/push；回传改动摘要、测试命令与结果、遗留。
