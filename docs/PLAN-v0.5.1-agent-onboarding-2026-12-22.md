# PLAN · v0.5.1 仓库级 AI 接入（ONBOARDING + setup/doctor）

日期：2026-12-22 · 分支 `feat/v051-bootstrap` · 契约：`docs/lanes/v051-agent-onboarding.md`

## 目标

AI 看到仓库就能：下载/安装 → 读 `ONBOARDING.md` → `runenote setup` 一次配好 → `runenote doctor --json` 验收 → 打开 GUI。
普通人下载后让 AI 接管；老手照命令手动执行。

## 实现

### `src/bootstrap.rs`（新增）

- `setup_cli(args, app_dir)`：
  - 参数 `--vault`（或 `RUNENOTE_VAULT`，默认 `state::default_vault_path()`）、`--ai-base-url`、`--ai-model`、
    `--ai-key-env`、`--hub-url`、`--hub-token-env`、`--dry-run`、`--json`、`--force`、`--help`；
    值也接受 `--flag=value`。
  - key/token 只从环境变量读；env 缺失 → `{"ok":false,"error":...}`，**不写任何文件**。
  - 默认 apply：先 `init::init_at(vault, app_dir)`（目录 / templates / 欢迎笔记 / 默认 config），
    再按参数写 `vault_path`、`ai.base_url`、`ai.model`、`ai.api_key`、`sync.hub_url`、`sync.hub_token`，
    并设 `onboarding_done = true`。
  - 已有非空值默认保留；`--force` 才覆盖。内置默认占位值（OpenAI 地址 / 默认模型）视为未配置，可被 setup 改写。
  - 写前若 `config.json` 已存在且确有变化 → 备份为 `config.json.bak-<epoch>`（冲突加 `-N`），
    再 `state::save_config`（原子写、0600）。
  - `--dry-run`：只读 `config.json`（不 chmod、不写日志），不创建/不写任何文件。
  - JSON 报告含 `ok/app_dir/vault/config_path/backup/dry_run/created_config/changed/ai/sync/onboarding_done`，
    key/token 只出现 `key_configured` / `token_configured`。
- `doctor_cli(args, app_dir)`：只读，`--vault` / `--json` / `--help`。
  - 输出 `ok/version/app_dir/config_path/config_exists/vault/vault_exists/note_count/templates_dir/`
    `ai_chat_ready/sync_configured/sync_token_configured/onboarding_done/issues`。
  - `note_count` 跳过隐藏目录（`.runenote`/`.git`…），不跟符号链接，>20,000 截止并报 warning。
  - `ai_chat_ready` = chat 角色有效，且「有 key 或不是 OpenAI 默认占位地址」（本地网关可免 key）。
  - issues：`vault_missing`（error）、`config_missing`/`config_unreadable`/`templates_missing`/
    `ai_not_ready`/`sync_not_configured`/`sync_token_missing`/`onboarding_pending`/`note_count_capped`（warning）。
  - 退出码：无 error `0`、有 error `1`、参数错误 `2`；`--json` 始终是合法 JSON。
- 模块内 `#[cfg(test)]`：8 条测试（dry-run 零副作用、首跑 + 幂等、保留已有值/`--force`/备份、
  key env 缺失不写半截、JSON 无明文、doctor 形状/退出码、配置后体检干净、help 不落盘）。
  测试用注入的 env 读取器（edition 2024 下 `set_var` 是 unsafe，仓库 `deny(unsafe_code)`）。

### `src/main.rs`

- `mod bootstrap;`；`help_text()` 的 SUBCOMMANDS 增 `setup` / `doctor` 两行；
- `setup_cli_requested` / `doctor_cli_requested`，在 `init` 之后、`handle_cli_meta` 之前 headless 分发。

### 文档

- 新增 `ONBOARDING.md`（环境、安装、setup 示例、doctor 验收、GUI 首启、回滚、红线）。
- `README.md` §5 顶部链接；`AGENTS.md` First 5 minutes 加一行；`CHANGELOG.md` v0.5.1 节追加一条。

## 验收

- `cargo check --bin runenote --tests`：0 warnings。
- `cargo test --bin runenote`：**1046 passed / 8 ignored**（基线 1038，新增 8 条），全绿。
  首跑时 `state::ui_robust_tests::find_matches_one_megabyte_no_hit_is_fast`（50ms 墙钟预算）在并行负载下偶发超时；
  单跑与二跑全绿，与本 lane 无关（`src/state.rs` 属禁改文件）。
- `git diff --check`：干净。
- 未 commit、未推远端；合并点：主线合入 `feat/v051-bootstrap`。
- 主线复核补齐（2026-12-22 02:2x）：`src/main.rs` help_text 两行补回缺失的 `\n`；主线合入 `42c68ac`；main 上复跑全量 **1046 passed / 8 ignored**、check 0 warnings、acceptance 737 秒全绿、CLI 冒烟（`setup --dry-run` / 写入 / 幂等 / `doctor --json` / 无 key 泄漏）通过；`AGENTS.md` / `README.md` 测试数更新为 1046。
