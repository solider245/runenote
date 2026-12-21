# Lane B · v05-settings（配置集中 + 设置快速直达）

目标：解决 #4 配置不够集中、#5 无法快速找到设置并修改。

## 允许修改的文件（仅限你的独立 worktree）
- `src/view/settings.rs`
- `src/view/palette.rs`
- `src/view/icons.rs`（可新增 AI / 设置图标常量）
- `src/state.rs`（SettingsSection 相关、COMMANDS、打开设置 helper、settings 搜索状态；不要改 Config 新字段/onboarding/open_note 逻辑）
- `src/view/mod.rs`（仅：ribbon-ai 图标、设置按钮/命令入口、状态栏 AI/同步 chip 的点击行为；不要改 tab_bar/editor-header/sidebar 布局）
- tests 放在 `settings.rs` / `palette.rs` / `state.rs` 已有 tests 模块；不要动 `src/acceptance_tests.rs`。

## 必须实现
### 1) 统一设置入口 + 默认分区
- `open_settings(section)` helper（state.rs）：`settings_open = true`、`settings_section = section`；打开设置默认 `SettingsSection::General`（`open-settings` 命令/顶部「设置 ⌘,」/ribbon 设置按钮都走 General）。
- `SettingsSection` 标签保持中文；左侧 nav 可以加图标/更清晰间距。
- AI 与设置图标区分：`icons.rs` 新增 `AI`（对话/星形一类，参考现有图标风格）用于 `ribbon-ai`；设置保持齿轮/滑块。`ribbon-ai` 不要再用 `SLIDERS`。

### 2) 设置中心（`settings.rs`）
- 顶部加设置搜索框（`settings_search: TextEdit` 状态）：输入关键词显示匹配的设置项列表（至少覆盖：通用/主题/字号/布局/Vault/配置文件、AI/模型/Key/Base URL/检索/Embedding、同步/Hub/S3、通知/Telegram、Git、插件、关于/更新/引导）；点击结果跳到对应分区并清空/保留搜索不强制；至少 `"模型" → AI`、`"主题" → General`、`"同步" → Sync`、`"插件" → Plugins` 可命中。
- 每个分区内容保持现有字段/保存/重置能力；不要破坏现有 `settings-*` keys。
- 设置页底部/通用分区增加「配置文件位置」说明：显示 `app_dir/config.json`、vault 的 `.runenote/layouts.json`、`.runenote/views.json` 的路径（若 vault 未打开则显示提示），并提供「打开应用数据目录」按钮（复用现有 `open-app-dir` 命令/方法）；明确“这些文件是高级入口，设置页是集中入口”。
- 保留「重置」按钮按分区生效。

### 3) 快速直达
- 命令面板（`state.rs::COMMANDS` + `run_command`）新增：`设置：通用`、`设置：AI`、`设置：同步`、`设置：通知`、`设置：Git`、`设置：插件`、`设置：关于`（稳定 id 如 `settings-general` 等），并在 `palette.rs` 的过滤/展示中正常出现。
- 状态栏：`AI: 未配置 Key`（或 AI 文本）点击打开设置→AI；`云: 未同步` 且未配置同步时点击打开设置→同步（已配置时保持原启动同步行为或按现有语义）；保留 `status-ai` 等 key；不要破坏现有 sync/git/theme 测试。
- `src/view/mod.rs` 顶部「设置 ⌘,」与 ribbon 设置按钮统一打开 General（或上次未关闭分区？要求：每次从入口打开默认 General；命令面板直达对应分区）。

## 测试与验收
- `cargo check --bin runenote --tests` 0 warnings。
- `cargo test --bin runenote` 全量通过；至少新增：
  - 设置搜索关键词命中并跳转（模型→AI、主题→General）；
  - 命令面板存在并执行 `settings-ai`/`settings-general` 等命令后 `settings_open` 与 `settings_section` 正确；
  - 入口按钮打开设置默认 General；
  - 状态栏 AI 未配置点击后进入 AI 设置（渲染/状态测试）；
  - 现有 settings roundtrip/clamp/reset 测试继续通过。
- `scripts/guardrails.sh` OK；不 commit/push；回传改动摘要、测试命令与结果、遗留。
