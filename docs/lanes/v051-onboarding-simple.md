# v0.5.1 引导 v2（单页 · 默认 AI 接管）lane 契约

日期：2026-12-21 · 基线：`main@c82a4d7`（v0.5.0）· 工作目录：`/home/solider245/AlmaProjects/runenote-wt-v051-onboarding`（branch `feat/v051-onboarding`，独立 target）

## 目标（5 行）

1. 把首次引导从三步向导（Vault → AI → 开始）砍成**单页**，不再有步骤条 / Vault 页 /「开始」页。
2. **AI 已配置**（Chat 可用：base_url + model 非空，本地网关 key 可空）时，主按钮默认是 **「让 AI 接管当前笔记」**：点击后关闭引导并标记完成 → 打开右侧 AI 面板、勾选附加当前笔记、预填 `AI_TAKEOVER_PROMPT` 并聚焦输入框；**不自动发送、不写 vault**。
3. **AI 未配置**时同页展开手动填写三项（Base URL / API Key / Model）+ 主按钮「保存并让 AI 接管」+ 次按钮「跳过」；保存并接管 = 写 `config.json` 的 `ai` 后执行上面的接管（若 base+model 仍空则显示内联错误，不关引导）；不再要求先配 AI 再点下一步。
4. 始终有「跳过」：标记 `onboarding_done=true`、关引导、不写 vault。
5. 当前没有打开的笔记时，接管前自动打开欢迎/最近一篇（空库则新建欢迎笔记）再接管；不因为有/没有 AI 而改变这行为。
6. 首次启动仍只在 `config.onboarding_done == false` 时弹一次（旧 config 缺字段等价 false）；引导只写 `config.json`，不写 vault，不发网络请求。

## 当前问题（要修掉的）

- `src/view/onboarding.rs` 现有 3 步向导：step 0 是 Vault（其实侧栏已经能切 vault，冗余）、step 1 才是 AI 配置、step 2 是开始；主行动「AI 接管」藏在第三页且未配置 AI 时禁用；引导还要求先点两次「下一步」。
- `begin_ai_takeover()` 目前要求 `ai_chat_ready()`，未就绪会转去设置；引导里应自己判断并在未配置时展示手动填写表单，已配置时一键接管。
- `state.onboarding_step` / `onboarding_next/back` 中与三步向导绑定的逻辑可删除或简化；保留 `open_onboarding()` / `finish_onboarding()` 语义与命令面板 `onboarding`、`ai-takeover`。

## 文件所有权（只改这些）

- `src/view/onboarding.rs`（主要改动：单页布局、已配置/未配置两态、测试）
- `src/state.rs`（只改 onboarding 相关：初始化、`open_onboarding`、`onboarding_*` 字段/方法/测试；不要碰其它功能）
- `src/view/mod.rs`（仅 onboarding 注册/overlay 相关必要改动）
- `src/acceptance_tests.rs`（更新 `v05_onboarding_to_ai_takeover_and_settings_direct_entries` 为单页路径，保留设置直达部分）
- `src/app.rs`（仅 `reset_overlays` / 场景相关必要改动；不要动 poll/快捷键）
- `CHANGELOG.md`（追加 v0.5.1 未发布节）、`docs/PLAN-v0.5.1-onboarding-simple-2026-12-22.md`（可写实现记录）
- 不改其他 view 文件、不改 Cargo.toml/lock、不加依赖、不改 vault 格式、不改 Hub/同步/设置中心/侧栏。

## 必须保留的键与行为（便于验收/测试）

- 单页容器键 `onboarding` 保留；主按钮（已配置）键 `onboarding-start-ai`，文案含「让 AI 接管当前笔记」。
- 跳过按钮键 `onboarding-skip`。
- 未配置表单：`onboarding-ai-base`、`onboarding-ai-key`、`onboarding-ai-model`；保存并接管键 `onboarding-ai-save`；内联错误键 `onboarding-ai-error`。
- 接管后的结果与现有 `begin_ai_takeover` 一致：`onboarding_open=false`、`config.onboarding_done=true`、`right_tab=Ai`、`ai.include_note=true`、`ai.input.text == AI_TAKEOVER_PROMPT`、`ai.messages` 空、`ai_pending` 空、vault 文件字节不变、焦点在输入框（如现有测试可断言）。
- `config.onboarding_done` 只写 `config.json`；不要在引导中发任何 HTTP。
- 已配置判定复用现有 AI Chat 就绪口径（`ai_chat_ready()` 或等价）；base_url + model 非空才算可接管，key 可空。

## 测试与验收

- 更新 `src/view/onboarding.rs` 现有测试：单页无 step 文案/无 Vault 步骤；已配置态只显示主按钮 + 跳过；未配置态显示三字段 + 保存并接管 + 跳过；点跳过 → done/关/不写 vault。
- 新增/更新测试覆盖：已配置点主按钮 → 预填提示词 + 聚焦 + 不自动发 + 不写笔记 + `onboarding_done` 持久化；未配置保存空值 → 内联错误且不关；未配置填有效 base/model → 保存进 config 并接管；无打开笔记 → 自动打开/新建欢迎笔记再接管。
- `src/acceptance_tests.rs` 集成测试改走单页路径并保留设置直达断言。
- 命令（工作目录内，独立 target）：
  - `RUSTUP_TOOLCHAIN=1.99.1 CARGO_TARGET_DIR=$PWD/target cargo check --bin runenote --tests`（0 warnings）
  - `RUSTUP_TOOLCHAIN=1.99.1 CARGO_TARGET_DIR=$PWD/target cargo test --bin runenote`（全量通过；当前基线 1035 passed / 8 ignored，预期增加）
  - `git diff --check`
- 不 commit、不推远端；完成后回传 3-4 行：改了什么 / 测试数字 / 遗留 / 任何需要主线处理的合并点。

## 红线

- 不自动发 AI 请求；不自动写/改任何笔记；不把 onboarding 状态写进 vault。
- 不引新 crate、不修改 `Cargo.toml`/`Cargo.lock`、不碰 `#![deny(unsafe_code)]`。
- 不碰其它功能的文件（设置中心/侧栏/性能/open-perf/mcp/同步/插件）。
- 测试只用临时目录 fixture；不读取真实 vault 或 app 配置；不输出任何 key。
