# v0.5.1 AI 优先接入（ONBOARDING.md + `runenote setup` / `doctor`）lane 契约

日期：2026-12-22 · 基线：`main@2f27ea3`（已含单页引导 v2）· 工作目录：`/home/solider245/AlmaProjects/runenote-wt-v051-bootstrap`（branch `feat/v051-bootstrap`，独立 target）

## 目标（用户诉求）

> AI 看到仓库 → 快速下载/安装 → 看说明 → 一手静默配好文件 → 按说明一次性处理清楚；
> 普通人下载后让 AI 接管；老手自己跑命令。

交付三层里的**仓库层 + 命令层**（界面层 v0.5.1 单页引导已由前一 lane 完成，不要改）：

1. **`ONBOARDING.md`（仓库根目录）**：唯一入口短文，AI 和人都能照做。链接到/被 `README.md`、`AGENTS.md` 引用。
2. **`runenote setup`**：幂等、可静默、可 `--json` 的一次性准备命令（复用 `init::init_at` 的目录/欢迎笔记/默认配置逻辑，不要重写一套）。
3. **`runenote doctor`**：只读体检命令（`--json`），回答“装好了没有”。

## 具体行为

### `runenote setup`
- 参数（至少支持；可少量扩展但保持兼容）：
  - `--vault <path>`（也认 `RUNENOTE_VAULT`，默认 `state::default_vault_path()`）
  - `--ai-base-url <url>`、`--ai-model <model>`
  - `--ai-key-env <ENV_NAME>`：从环境变量读 key（**不推荐命令行明文 key；不要把 key 写进输出/日志**）；若指定但 env 为空 → `ok:false` 报错不写半截
  - `--hub-url <url>`、`--hub-token-env <ENV_NAME>`（可选同步配置；只写 config，不发网络请求）
  - `--dry-run`：只算将要做的事，不创建/不写文件
  - `--json`：机器可读 JSON；成功/失败都输出合法 JSON（失败 `{ "ok": false, "error": "..." }`）
  - `--help`
- 行为：
  - 默认 apply（用户/AI 要静默一次做完）；写之前如果 `config.json` 存在先备份为 `config.json.bak-<timestamp>`（或等价唯一名，保留原权限/内容）。
  - 调 `init::init_at(vault, app_dir)` 做目录、`vault/templates/`、欢迎笔记、默认配置；已有内容不动。
  - 把传入的配置写入 `config.json`（保持未知字段 round-trip；仅在提供对应参数时改）：`vault_path`、`ai.base_url`、`ai.model`、`ai.api_key`（从 env 读）、`sync.hub_url`、`sync.hub_token`（从 env 读）；设置 `onboarding_done = true`（setup 已配好；没有 AI 也可以设，跳过引导）。
  - **不要覆盖已有非空值**：未传参数的字段保留原值；若需要强制覆盖，可加 `--force`（非必需，若加需测试）。
  - 不打印 key/token；JSON 里只出现 `key_configured: bool` / `token_configured: bool`，不出现明文或长度也可。
  - 不发网络请求、不写 vault 笔记内容（除 `init_at` 的默认欢迎笔记）、不删除/改写已有笔记。
  - 输出 JSON 形状至少含：`ok`、`app_dir`、`vault`、`config_path`、`backup`（可空）、`dry_run`、`created_config`、`changed`（字符串列表）、`ai`（`base_url`/`model`/`key_configured`）、`sync`（`hub_url`/`token_configured`）、`onboarding_done`。

### `runenote doctor`
- 参数：`[--vault <path>] [--json] [--help]`；只读，不写任何文件、不发网络请求、不打印 key/token。
- 检查并输出：
  - `ok`（无 error）、`version`、`app_dir`、`config_path`、`config_exists`、`vault`、`vault_exists`、`note_count`（`.md` 计数，跳过隐藏目录如 `.runenote`/`.git`，上限保护或快速计数）、`templates_dir` 是否存在、`ai_chat_ready`（base_url + model 非空；本地网关 key 可空）、`sync_configured`（hub_url 非空；token 仅 bool）、`onboarding_done`、`issues`（`{level:"error|warning", code, message}` 数组）。
  - 退出码：无 error → 0；有 error → 1；参数错误 → 2；`--json` 始终合法 JSON。
- 不要调用 `ai-config` 私有函数；可直接读取 `state::load_config` / `config.ai.role(...).is_enabled()` 或等价公开接口。

### `ONBOARDING.md`
- 面向 AI 的最短路径：环境要求（Rust 1.99.1 / 或 release 二进制）、下载/安装（三端脚本或 `cargo build --release --bin runenote`）、`runenote setup` 示例（本地网关无 key / 远程 API key 用 `--ai-key-env`）、`runenote doctor --json` 验收、Hub/同步可选参数、GUI 首启（v0.5.1 单页：已配置 AI →「让 AI 接管当前笔记」；未配置 → 同页填表或跳过）、回滚方式（`config.json.bak-*`、旧 binary `bin/previous`）、红线（不打印/不提交密钥、不覆盖 vault 笔记、`--dry-run` 先看）。
- 人类读者也能读：老手照命令手动执行，普通人下载后打开点 AI 接管即可。
- `README.md` 顶部/安装附近加链接；`AGENTS.md` 加一条“先读 ONBOARDING.md”。

## 文件所有权（只改这些）

- 新增 `src/bootstrap.rs`（setup + doctor 实现与测试；模块内 `#[cfg(test)]`）
- `src/main.rs`：注册模块、help_text 增两行、dispatch 两个新子命令（`setup` / `doctor`，headless 在 GUI 初始化前）
- 新增 `ONBOARDING.md`
- `README.md`、`AGENTS.md`（只加链接/一句说明）
- `CHANGELOG.md`（v0.5.1 未发布节追加一条；不要动其他节）
- 新增 `docs/PLAN-v0.5.1-agent-onboarding-2026-12-22.md`（简短实现/验收记录）
- **禁止改**：`src/view/onboarding.rs`、`src/state.rs`、`src/acceptance_tests.rs`、`src/config.rs`（如无此文件则忽略）、`src/init.rs`（只调用，不改）、`Cargo.toml`/`Cargo.lock`、其他 view/功能文件。

## 验收

- `RUSTUP_TOOLCHAIN=1.99.1 CARGO_TARGET_DIR=$PWD/target cargo check --bin runenote --tests`（0 warnings）
- `RUSTUP_TOOLCHAIN=1.99.1 CARGO_TARGET_DIR=$PWD/target cargo test --bin runenote`（当前基线 **1038 passed / 8 ignored**，预期增加；全绿）
- `git diff --check`
- 至少覆盖测试：setup `--dry-run` 不创建/不改文件；首次 setup 创建 vault/config + 写 ai/hub/onboarding_done；第二次 setup 幂等；已有非空字段不被覆盖；备份文件存在；`--ai-key-env` 缺失时报错且不写半截；JSON 中无 key 明文；doctor JSON 形状/退出码；doctor 对缺失配置/vault 的 error/warning；`init` 原行为不回归。
- 不 commit、不推远端；完成后回传 3-4 行：改了什么 / 测试数字 / 遗留 / 合并点。

## 红线

- 不改 GUI/引导/设置/侧栏/同步/性能逻辑；不新增 crate；不写真实 vault/真实 app 配置（测试全用临时目录）。
- 永不输出明文 key/token；不把密钥写进日志/文档/git。
- 不做网络请求；不删除用户笔记；不覆盖已有非空配置（除非实现并测试 `--force`）。
