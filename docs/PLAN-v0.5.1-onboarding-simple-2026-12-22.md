# v0.5.1 引导 v2（单页 · 默认 AI 接管）实现记录

日期：2026-12-22 · 分支 `feat/v051-onboarding`（已合入 main `2f27ea3`）· 契约：`docs/lanes/v051-onboarding-simple.md` · 状态：**已通过 v0.5.1 全量验收（未发版）**

## 改了什么

- `src/view/onboarding.rs`：整页重写。单页两种形态：
  - AI 已配置（`ai_chat_ready()`）→ 说明 + 主按钮「让 AI 接管当前笔记」（`onboarding-start-ai`）+「跳过」（`onboarding-skip`）。
  - 未配置 → 同页 Base URL / API Key / Model（`onboarding-ai-base/key/model`）+ 内联错误（`onboarding-ai-error`）+ 「保存并让 AI 接管」（`onboarding-ai-save`）+「跳过」。
  - 删除步骤条、Vault 页、「开始」页与写笔记/剪贴板/测试连接等三步向导专属控件。
- `src/state.rs`：
  - 删除 `onboarding_step` / `ONBOARDING_LAST_STEP` / `onboarding_next/back/skip_ai/test_ai/start_note/start_clipboard`。
  - 新增 `onboarding_ai_error: Option<String>`。
  - `open_onboarding()` 重新从 `config.ai` 播种表单并清错误；`finish_onboarding()` 关引导、清错误、写 `onboarding_done` 并持久化。
  - `onboarding_save_ai()`：trim 后校验 Base URL 与模型，空则只设内联错误并保持引导打开；有效则写 `config.ai`、同步设置表单、持久化，然后接管。
  - `onboarding_start_takeover()`：先 `ensure_note_for_takeover()`（有 tab 不动；否则 last_note → 欢迎 → 第一篇；空库新建 `欢迎.md`），再 `begin_ai_takeover()`，成功才关引导。
  - `begin_ai_takeover()` 本身保持原语义（命令面板直达时仍会在未配置时跳设置）。
- `src/app.rs`：`reset_overlays` 去掉 `onboarding_step`。
- `src/acceptance_tests.rs`：`v05_onboarding_to_ai_takeover_and_settings_direct_entries` 改走单页路径（已配置 AI → 直接点主按钮），设置直达与搜索断言保留。
- `CHANGELOG.md`：新增 v0.5.1 未发布节。

## 行为边界（测试钉住）

- 接管后：`onboarding_open=false`、`config.onboarding_done=true`、`right_tab=Ai`、`ai.include_note=true`、
  `ai.input.text == AI_TAKEOVER_PROMPT` 且聚焦、`ai.messages` 与 `ai_pending` 空、vault 字节不变。
- 未配置空值保存：显示 `onboarding-ai-error`、引导不关、`config.json` 不写。
- 空库接管：先建 `欢迎.md` 再接管；已有欢迎/最近笔记则直接打开。
- 引导不发起任何 HTTP 请求。
- 主线验收（2026-12-22 02:3x）：合入 main 后全量 **1046 passed / 8 ignored**；`scripts/run-acceptance.sh` 全绿（737 秒，含冷编译与高负载）；`cargo check --bin runenote --tests` 0 warnings；guardrails OK。
