# RuneNote 交付报告

## 结论（一行）

RuneNote v0.1 已按 `BRIEF.md` 完成 M1–M6：可编译、93 个测试全绿、11 张 headless 截图齐全且 ≥ 60KB、§7 验收清单 19 项逐条有证据；截图与日志中无明文凭据。

## 做了什么

- **壳与交互**：Obsidian 风格三栏布局（Ribbon 40px / 左侧栏 260px / 中央编辑区 / 右侧面板 320px / 标签栏 36px / 状态栏 24px，默认窗口 1280×800，最小 960×600）；多标签页支持 dirty 圆点与 `×` 关闭；`⌘T/⌘W/⌘S/⌘E/⌘K/⌘P/⌘O/⌘D/⌘,` 快捷键；`Escape` 逐层关闭浮层；窗口关闭回调保存全部 dirty 标签。
- **Vault 兼容**：纯 `.md` 扫描与树形展示，frontmatter 字节级保留；`[[wikilink]]` 预览中可点击，存在则打开、不存在则按相对路径安全新建；绝不读写 `.obsidian/`；删除移入 `.trash/<相对路径>`；标题/正文两种搜索；自动保存 2 秒防抖且仅 dirty 写盘，切 tab / `⌘S` 立即保存。
- **AI 面板**：OpenAI 兼容 SSE 流式（后台线程 + 主循环 poll）；改写 / 总结 / 翻译三个固定动作；可附加当前笔记（上限 24000 字符）并可清空对话；启用 Skill 正文拼进 system prompt；多行输入 `TextArea(return_inserts_newline)`，`⌘Return` 发送；停止按钮；无 Key 时红色错误气泡不崩溃；AI 不写文件。
- **MCP 管理器**：`mcp.json` 增删改查；stdio JSON-RPC `initialize` + `notifications/initialized` + `tools/list`，5 秒超时；状态圆点（未测试灰 / 已连接绿 + 工具数 / 错误红）；错误命令只显示 error 不崩；会话启用开关仅内存态、不写回 `mcp.json`。
- **Skill 管理器**：扫描 / 新建 / 编辑 / 保存 / 两步确认删除；列表和编辑器都有启用开关，修改立即落盘到 `skills/<slug>.md`（frontmatter `name/description/enabled` + 正文）。
- **S3 同步**：自写 SigV4（`AWS4-HMAC-SHA256`、`x-amz-content-sha256`）；ListObjectsV2 翻页 / PUT / GET；按 `prefix` 双向同步 `.md`；相同 sha256 跳过；>60s 较新一方覆盖；≤60s 或双方自上次同步后都改 → 冲突副本 `<name>.conflict-YYYYMMDD-HHMMSS.md` 存远端内容、本地原名不变；不传播删除；`sync-state.json` 持久化清单；启动时 enabled 自动同步一次 + 设置里测试连接与立即同步；`RUNENOTE_S3_ENDPOINT` 覆盖；支持 `http://127.0.0.1` mock。
- **Telegram 通知**：`sendMessage` JSON `{chat_id,text}`；事件开关（同步相关默认开、AI 出错默认关）；>3900 字符截断并追加 `…（已截断）`；命令面板与右键菜单可发当前笔记；`RUNENOTE_TG_API_BASE` 指向 mock。
- **Git 自动提交**：仅当 vault 自身是 git 仓库顶层时启用；保存后防抖 2 秒执行 `git add -A && git commit -m "runenote: <笔记名> <时间>"`；非 git 开关置灰并提示；状态栏显示短 sha。
- **凭据文件权限**：`config.json` 与 `mcp.json` 在 Unix 上以 0600 权限写入（含已存在文件 chmod 收紧），通过 `state::write_private_file` 统一实现，避免同机其他用户读取 API Key / S3 Secret / TG Token。
- **设置弹窗**：通用（主题、vault 路径、自动保存开关）、AI（base_url / 掩码 api_key / model / 测试连接 GET `/models`）、同步（enabled 开关 + endpoint/region/bucket/prefix/掩码密钥 + 测试连接 + 立即同步 + 上次摘要时间）、通知（enabled 开关 + 掩码 token + chat id + 事件开关 + 测试发送 + 发送当前笔记）、Git、关于；所有凭据字段使用 `secure()` 掩码。
- **外观**：暗/亮两套 Obsidian 配色 token，状态栏主题按钮切换并持久化；状态栏实时显示 vault 名、词/字符数、同步摘要（可点击触发同步）、Git 短 sha、AI 模型；中文用 `PingFang SC` 脚本回退渲染；`main` 第一行 `rune::prewarm_gpu()`。

## 怎么跑（命令）

```bash
cd ~/AlmaProjects/runenote

# 1) 编译检查 + 全部测试（93 passed）
cargo check --bin runenote
cargo test --bin runenote

# 2) 一键验收（初始化 fixtures/vault-git、起 3 个 mock、跑测试、渲染 11 张截图、检查大小/PNG/密钥扫描）
./scripts/run-acceptance.sh

# 3) 手动/真机运行（无显示环境可用 --scene/--snap）
RUNENOTE_APP_DIR=fixtures cargo run -- --vault fixtures/vault
RUNENOTE_APP_DIR=fixtures cargo run -- --vault fixtures/vault --scene home --snap out/01-home.png

# 4) 单独重建 fixture git vault（.git 被主仓库忽略）
bash scripts/init-vault-git.sh

# 5) 单独起 mock 服务（可选）
python3 tests/mock_sse.py 3435 &   # AI SSE + GET /models
python3 tests/mock_s3.py 9001 &    # S3 ListObjectsV2/PUT/GET/HEAD
python3 tests/mock_tg.py 9002 &    # Telegram sendMessage
```

测试依赖仅为 Rust 工具链（`rust-toolchain.toml` 固定 1.99.1）与 `python3` 标准库（mock 脚本无第三方依赖）。`RUNENOTE_S3_ENDPOINT` / `RUNENOTE_TG_API_BASE` 可把真实配置指向本地 mock；本报告与截图不包含真实凭据。

## 文件地图

```
Cargo.toml / Cargo.lock / rust-toolchain.toml / .cargo/config.toml   依赖与 Rune pin、国内源配置
src/
  main.rs              入口：prewarm_gpu、关闭窗口保存、字体回退；声明模块与测试
  app.rs               AppSpec、11 个 scene、poll 循环（自动保存/Git 防抖/AI 流/Sync/MCP/通知/toast）、快捷键
  state.rs             Config/Tab/AI/Sync/Git/Search 状态与所有业务动作、命令表、树行构造
  vault.rs             扫描、读写、frontmatter 字节保留、wikilink/outline/backlinks、trash、rename、字数统计
  search.rs            标题模糊过滤 + 正文子串搜索（行号/片段）
  daily.rs             每日笔记路径与模板渲染
  theme.rs             Obsidian 暗/亮 token 与 Kit 构造
  ai.rs                system prompt 组装、请求体、SSE 解析、流式线程、停止、GET /models 测试
  mcp.rs               mcp.json 读写、stdio JSON-RPC 连接测试（5s 超时）
  skills.rs            skills/*.md 扫描/保存/删除/唯一 slug/系统提示词后缀
  sync.rs              SigV4、S3Client（List/PUT/GET）、同步决策与 sync_vault、后台线程、清单 IO
  notify.rs            Telegram sendMessage、3900 截断、事件开关
  git.rs               git 仓库检测（限 vault 自身为顶层）、短 sha、add -A && commit
  view/mod.rs          根视图、标签栏、Ribbon、状态栏、overlay 装配
  view/sidebar.rs      文件树、标题/正文搜索、右键菜单弹窗
  view/editor.rs       编辑/预览、重命名/删除确认弹窗
  view/right_panel.rs  AI 面板、大纲、反向链接（反向链接缓存在 state，view 不做块 IO）
  view/palette.rs      命令面板（⌘K/⌘P）与快速切换（⌘O）
  view/settings.rs     设置弹窗六大分页 + apply_settings
  view/mcp_view.rs     MCP 管理器与表单弹窗
  view/skills_view.rs  Skill 管理器
  view/icons.rs        内联 SVG 图标
  acceptance_tests.rs  13 个验收/端到端测试（mock 服务器、headless Runtime、临时目录）
fixtures/
  config.json / mcp.json / skills/（2 个 skill）/ vault/（frontmatter、wikilink、嵌套目录、模板、.obsidian 假文件）
  vault-git/           已初始化 git 的示例 vault（.git 由 scripts/init-vault-git.sh 重建）
tests/
  mock_sse.py / mock_s3.py / mock_tg.py / mock_mcp.py   Python 标准库 mock
scripts/
  init-vault-git.sh    重建 fixtures/vault-git/.git 初始提交
  run-acceptance.sh    一键验收：测试 + 11 张截图 + 大小/PNG 检查 + 密钥扫描
out/                   11 张最终验收截图（01-home.png … 11-daily.png）
REPORT.md              本报告
logs/                  验收脚本生成的检查与测试日志（.gitignore 忽略）
```

## 测试输出

`cargo check --bin runenote`：

```
Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.82s
```

`cargo test --bin runenote`（摘要；完整输出在 `logs/cargo-test.log`）：

```
[sync] round1 同步: ↑2 ↓0 ~0 ⚠0 -> SyncReport { uploaded: 2, downloaded: 0, skipped: 0, conflicts: 0, errors: [] }
[sync] round2 同步: ↑1 ↓2 ~1 ⚠0 -> SyncReport { uploaded: 1, downloaded: 2, skipped: 1, conflicts: 0, errors: [] }
[sync] round3 conflict 同步: ↑0 ↓0 ~3 ⚠1 -> SyncReport { uploaded: 0, downloaded: 0, skipped: 3, conflicts: 1, errors: [] }
[sync] round4 newer-local-wins 同步: ↑2 ↓1 ~3 ⚠0 -> SyncReport { uploaded: 2, downloaded: 1, skipped: 3, conflicts: 0, errors: [] }
[sync] round5 local-delete-keeps-remote 同步: ↑0 ↓1 ~5 ⚠0 -> SyncReport { uploaded: 0, downloaded: 1, skipped: 5, conflicts: 0, errors: [] }
[git] git log -1 --format=%s => runenote: 欢迎 14:56:26
test result: ok. 93 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 1.18s
```

测试数 93（≥ 30）：Rust 单元测试 80 + 验收/端到端测试 13。`scripts/run-acceptance.sh` 还会输出每张截图的字节数与 `file` 类型，并做密钥扫描（结果：`no plaintext credentials found in out/ or logs/`）。

## Rune pinned rev

- 仓库：`https://github.com/anomalyco/rune`
- rev：`6751b5f0a1494b9456f996237a08401c044f8633`（`Cargo.toml` 中 `rune` 与 `rune-kit` 同 rev；`rune-kit` 使用 `default-features = false, features = ["markdown"]`）
- 工具链：`rust-toolchain.toml` 固定 `1.99.1`
- 源码替代源：`.cargo/config.toml` 配置 `sparse+https://rsproxy.cn/index/` 与 `git-fetch-with-cli = true`

## 测试与验收（逐条对照 §7 表）

| # | 检查项 | 结果 | 证据 |
|---|---|---|---|
| 1 | `cargo check` 通过；`cargo test` 全绿（测试数 ≥ 30） | ✓ | `cargo check --bin runenote` 通过；`cargo test --bin runenote` → `test result: ok. 93 passed; 0 failed`（见上「测试输出」与 `logs/cargo-test.log`） |
| 2 | 11 张 headless 截图存在、非空白、≥60KB、`file` 认 PNG | ✓ | `out/01-home.png` 221943B、`02-preview.png` 225036B、`03-palette.png` 231728B、`04-settings.png` 229779B、`05-ai.png` 270319B、`06-mcp.png` 173574B、`07-skills.png` 241529B、`08-light.png` 196883B、`09-sync-settings.png` 251227B、`10-search.png` 228609B、`11-daily.png` 160874B；`file` 均为 `PNG image data, 2560 x 1600, 8-bit/color RGBA`（由 `scripts/run-acceptance.sh` 校验） |
| 3 | Vault 兼容：frontmatter / `[[使用说明]]` 保留、wikilink 打开、`.obsidian` 前后哈希一致 | ✓ | 单测 `state::tests::config_file_permissions_are_owner_only_on_unix` 与 `mcp::tests::mcp_file_permissions_are_owner_only_on_unix` 验证凭据文件为 0600。单测 `acceptance_tests::vault_compat_frontmatter_wikilinks_and_obsidian_untouched`：复制 fixture vault，打开 `欢迎.md` 点击 `使用说明` 跳到 `使用说明.md`，编辑保存后 frontmatter 前后字节相等、`[[使用说明\|新手指引]]` 保留、`.obsidian/app.json` 与 `workspace.json` 字节未变；另测缺失 wikilink 创建新笔记。`vault::tests::frontmatter_is_split_byte_exact`、`wikilink_md_tests::*` 等 |
| 4 | 编辑持久化：⌘S / 切 tab 保存；不 dirty 切 tab 不写盘；停手 2 秒自动保存 | ✓ | 单测 `acceptance_tests::edits_persist_on_save_and_tab_switch_and_autosave`（临时目录）：改 `a.md` 切 tab 后落盘；clean tab 切换 mtime 不变；`poll` 1 秒内不写、2 秒后写并清除 dirty。窗口关闭保存见 `main.rs` `on_close_request` → `save_all_tabs` |
| 5 | AI 流式对 mock SSE，完整回文；请求体含 enabled skill 正文 + 勾选时的当前笔记 | ✓ | 单测 `acceptance_tests::ai_streaming_e2e_uses_enabled_skills_and_note`：起 `tests/mock_sse.py`，断言最后 assistant 内容为「这是模拟的流式回复。」；`/__mock/requests` 中 Authorization 为 Bearer、`model=mock-model`、`stream=true`、system 内含 `# Skill: Writer` + `SKILL-BODY-XYZ` + `NOTE-BODY-ABC`，且不含停用 skill；取消勾选后 system 不再含笔记正文；`ai::tests::request_body_*`、`system_prompt_*`；截图 `out/05-ai.png` |
| 6 | AI 无 key 不崩：错误气泡、不 panic | ✓ | 单测 `acceptance_tests::ai_streaming_e2e_uses_enabled_skills_and_note` 末段：空 key `send_ai` 后最后一条 `error=true`、内容含 `API Key`、`streaming=false`；`ai::tests::empty_api_key_sets_error_and_does_not_panic` |
| 7 | MCP：`mcp.json` 增删改读回；测试 `mock_mcp.py` 返回 connected + 2 工具名；错误命令 error 不崩 | ✓ | 单测 `acceptance_tests::mcp_crud_connection_and_error_handling`：`test_connection` 返回 `["read_file","write_file"]`；不存在命令返回 `启动失败` 错误；表单新增/编辑/删除后重新读回数量与参数一致；enabled 仅内存、写盘不含 `enabled`。`mcp::tests::*`；截图 `out/06-mcp.png` |
| 8 | Skill 新建/编辑/启停落盘 `skills/*.md`，重读后保持 | ✓ | 单测 `acceptance_tests::skills_crud_toggle_and_persist_across_reload`：新建 → 改名/描述/正文/启用并保存 → 磁盘含 `name: Concise Writer`、`enabled: true`、正文 → 新建 `AppState::setup` 重读后一致 → 切换为 `enabled: false` → 删除后文件消失。`skills::tests::*`；截图 `out/07-skills.png` |
| 9 | 命令面板：⌘K 能开、≥12 条命令、过滤可用、Enter 执行 | ✓ | 单测 `acceptance_tests::headless_palette_quick_switch_and_daily_note`：headless `Runtime` 发 `⌘K` 后 `palette_open=true`、`palette-dialog` 存在、`COMMANDS.len() >= 12`（实际 15 条）；查询 `每日` 后仅剩 `daily` 命令、`palette-cmd-new-note` 消失；Enter 执行创建并打开每日笔记。截图 `out/03-palette.png` |
| 10 | 暗/亮两套 token 生效（主背景不同） | ✓ | 单测 `acceptance_tests::theme_tokens_dark_and_light_differ` 与 `theme::tests::*` 断言 `bg_base/bg_deep` 不同；截图 `out/01-home.png`（深色 `#1e1e1e`）对比 `out/08-light.png`（浅色 `#ffffff`） |
| 11 | S3 同步：① 2 新文件上传 2 跳 0；② 远端改 1 + 新 1 → 下 2 上 1 跳 1；③ >60s 新者覆盖，≤60s 冲突副本且本地原名不变；④ 本地删除不删远端 | ✓ | 单测 `acceptance_tests::s3_sync_e2e_two_rounds_and_conflict_delete_rules` 对 `tests/mock_s3.py` 端到端：round1 `↑2 ↓0 ~0 ⚠0`；round2 `↑1 ↓2 ~1 ⚠0`；round3 冲突 `⚠1` 生成 `b.conflict-20261218-123456.md` 含远端内容、本地 `b.md` 仍为本地内容；round4 较新本地覆盖远端；round5 本地删 `c.md` 后远端 `runenote/c.md` 仍在；另测清单落盘重读、分页 `max-keys=2`、`RUNENOTE_S3_ENDPOINT` 覆盖；`sync::tests::*`；截图 `out/09-sync-settings.png` 显示上次同步摘要 |
| 12 | SigV4 用 AWS 官方已知向量验 GET/PUT 精确 `Authorization` | ✓ | `sync::tests::sigv4_get_object_aws_known_vector` 断言 `Signature=f0e8bdb87c964420e857bd35b5d6ed310bd44f0170aba48dd91039c6036bdb41`；`sync::tests::sigv4_put_object_aws_known_vector` 断言 `Signature=98ad721746da40c64f1a55b78f14c238d841ea1380cd77a1b5971af0ece108bd`（均不访问真 AWS） |
| 13 | TG：mock_tg 收到 sendMessage，chat_id/text 正确；同步完成触发；「发到 TG」≥3900 截断 | ✓ | 单测 `acceptance_tests::telegram_e2e_mock_payload_events_and_truncation`：`RUNENOTE_TG_API_BASE` 指向 mock，`notify_event(SyncComplete)` 后 `/__mock/messages` 断言 token/chat_id=`10001`/text 正确；默认关闭的 `AiError` 不发消息；发送 4000 字笔记后收到 3900 字 + `…（已截断）`。`notify::tests::*` |
| 14 | Git 自动提交：fixture vault-git 保存后出现新 commit；非 git 不报错、开关置灰 | ✓ | 单测 `acceptance_tests::git_auto_commit_on_fixture_vault_git`：复制 `fixtures/vault-git` 到临时目录，启用 auto_commit，修改并保存 `欢迎.md` 后经 `poll` 防抖提交，`git log -1 --format=%s` 为 `runenote: 欢迎 <时间>`；非 git vault 中 `is_repo=false`、`auto_commit=false`、保存成功且不排队提交；`git::tests::*`；设置页 Git 开关在非仓库时 `.disabled(true)` 并显示提示（`src/view/settings.rs`） |
| 15 | 每日笔记 & 快速切换：⌘D 生成 `daily/YYYY-MM-DD.md` 套模板；⌘O 按标题打开 | ✓ | 单测 `acceptance_tests::headless_palette_quick_switch_and_daily_note`：headless `Runtime` 发 `⌘D` 创建含今天日期的 `daily/<date>.md` 并打开；切走后再按 `⌘D` 回到该笔记；`⌘O` 输入 `使用说明` 后 `quick-note-使用说明.md` 存在，Enter 打开 `使用说明.md`；`daily::tests::*`；截图 `out/11-daily.png` |
| 16 | 删除进 `.trash/<相对路径>`，原路径不存在 | ✓ | 单测 `acceptance_tests::trash_delete_and_body_search_ui` 通过 UI 状态删除 `文件夹/嵌套.md` 后原路径消失、`.trash/文件夹/嵌套.md` 存在；`vault::tests::trash_moves_note_to_vault_trash_with_relative_path` |
| 17 | 正文搜索：只出现在正文的词，结果带笔记/行号/片段，点击打开 | ✓ | 单测 `acceptance_tests::trash_delete_and_body_search_ui`：正文搜索 `紫水晶` 命中（行号 ≥1、片段含关键词），headless `Runtime` 点击 `search-hit-0` 后打开对应笔记；`search::tests::body_search_finds_word_only_in_body_with_line_number`；截图 `out/10-search.png` |
| 18 | 无私密泄露：截图和日志无 API key / secret key / TG token 明文 | ✓ | `scripts/run-acceptance.sh` 对 `out/` 与 `logs/` 执行 `grep -R -a -n -E "fixture-secret-key\|fixture-access-key\|fixture-bot-token\|wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY\|sk-test-not-real\|secret-key-value\|sync-secret-value\|tg-token-value"`，无命中并输出 `no plaintext credentials found in out/ or logs/`；设置页凭据字段全部 `.secure()`，无 `dbg!`/日志打印密钥 |
| 19 | `REPORT.md` 段落齐全 | ✓ | 本文件包含：结论、做了什么、怎么跑、文件地图、测试输出、Rune pinned rev、测试与验收（逐条）、截图、已知取舍 / 未做 / Rune 坑 |

## 截图（路径 + 一句描述）

- `out/01-home.png` — 深色主题主界面：ribbon、260px 文件树（含 `欢迎.md`/`使用说明.md`/嵌套/每日笔记）、欢迎笔记编辑区、右侧 AI 面板与底部状态栏。
- `out/02-preview.png` — 同一笔记的 Markdown 预览模式：标题、列表与被渲染为可点击链接的 `[[使用说明|新手指引]]`、`[[文件夹/嵌套]]`。
- `out/03-palette.png` — `⌘K` 命令面板弹窗：输入框 + 带快捷键的命令列表（新建笔记、切换编辑/预览、切换主题、设置、MCP/Skill 管理器、每日笔记等 ≥12 条）。
- `out/04-settings.png` — 设置弹窗「AI」分页：Base URL、掩码 API Key、模型、测试连接按钮与提示。
- `out/05-ai.png` — AI 面板流式对话示例：用户提问与 Markdown 助手回复、模型名、附加当前笔记开关、清空按钮、多行输入与发送按钮。
- `out/06-mcp.png` — MCP 管理器：mock server 卡片、绿色已连接状态与 2 个工具名、会话启用开关及新建/测试/编辑/删除按钮。
- `out/07-skills.png` — Skill 管理器：左侧两个 skill 列表（含各自启用开关），右侧名称/描述/正文字段、保存与两步删除按钮。
- `out/08-light.png` — 浅色主题主界面：白色主背景与浅灰侧栏，验证暗/亮 token 切换。
- `out/09-sync-settings.png` — 设置弹窗「同步 (S3)」分页：启用开关、endpoint/region/bucket/prefix、掩码 Access/Secret Key、测试连接、立即同步与上次同步摘要。
- `out/10-search.png` — 左侧栏切到「正文」搜索 `紫水晶`：显示带行号与片段的结果列表，编辑区为预览模式。
- `out/11-daily.png` — `⌘D` 生成的 `daily/2026-12-18.md` 每日笔记：套用 `templates/daily.md` 的计划/记录/总结结构并处于编辑模式。

## 已知取舍 / 未做项

- **AI 快捷动作使用整篇笔记正文**，不做选区级「选中文本发 AI」：编辑器组件没有暴露稳定的选区到状态同步；多行输入与整篇附加已覆盖 v0.1 主路径（按 BRIEF 可选范围取简单路径）。
- **右键菜单**以小型弹窗（`note-menu-dialog`：重命名 / 删除 / 发送到 Telegram / 取消）呈现，而不是绝对定位的原生弹出菜单；功能等价且跨平台稳定。
- **反向链接**在 `load_editor_for_active` / 保存 / 刷新时于 state 层预计算缓存，`view` 中不再做任何文件 IO（满足「块 IO 不许放 view 里」）。
- **AI「测试连接」**按 OpenAI 兼容 `/models` 解析 `data[].id`（同时兼容字符串数组）；`config.json` 中的 API Key 仅存本机应用数据目录，界面用 `secure()` 掩码。
- **同步冲突时间戳**使用本地时间 `YYYYMMDD-HHMMSS`（`chrono::Local`）；冲突文件命名按 BRIEF 为同目录同 stem 的 `name.conflict-<stamp>.md`，且冲突解决前清单不更新该文件，因此下一次同步仍会按冲突/较新规则处理。
- **本地删除不传播**：远端仍保留且下次同步会把远端文件重新下载回本地（BRIEF「v0.1 不传播删除」的直接结果）。
- **启动自动同步**在 `app::init` 中当 `sync.enabled && sync.configured()` 时触发一次后台线程；测试与截图脚本会启动 mock，避免真实网络请求。
- **Git 仓库识别**要求 vault 自身为仓库顶层（`--show-toplevel` 与 vault 根一致），避免把嵌套在主仓库里的 vault（如 `fixtures/vault`）误当独立仓库自动提交。
- **fixture vault-git 的 `.git` 不纳入主仓库版本控制**（`.gitignore` 忽略），由 `scripts/init-vault-git.sh` 及验收脚本自动重建并生成初始提交；这是 Git 嵌套仓库的常规做法。
- **未做的 BRIEF 非目标**：图谱、Canvas、插件、移动端、多 vault 同时打开、图片/PDF 嵌入、Vim、MCP 工具真实执行、AI 自动改文件、i18n、自动更新、签名、同步合并/删除传播/加密/定时同步、文件 watcher。
- **警告已清零（2026-12-18 收尾）**：清理了 15 条 `unused` 警告（未用导入、预留图标 `GIT`、未使用的方法/字段；`Signed`/`RemoteObject` 里仅测试读取的字段加 `#[allow(dead_code)]`），`cargo check --bin runenote` 与 `cargo test --bin runenote` 均 0 warning。
- **真实远端烟测（2026-12-18 完成）**：`src/smoke_tests.rs` 的 3 个 `#[ignore]` 冒烟测试已在真实服务跑通 —— OpenAI 兼容网关（`/models` 返回 8 个模型 + SSE 流式回复 `pong`）、S3 兼容存储（SeaweedFS：List/PUT/GET + 一次 `sync_vault` 上传后再同步跳过）、Telegram Bot API（`sendMessage` 送达）。默认 `cargo test` 仍只跑离线 mock 端到端测试。

## 踩到的 Rune 坑（给下一个人的提醒）

1. `Dialog::new("palette", ...)` 的内容区 key 会自动加 `-dialog` 后缀（`palette-dialog`），scrim/layer 分别为 `-scrim`/`-layer`；如果传 `"palette-dialog"` 会得到 `palette-dialog-dialog`。
2. 横向 flex 行中的子视图不要写 `.w_full()`，用 `.grow(1.0).min_w(0.0)`（`min_h(0.0)` 同理）；否则会把右侧面板或工具栏按钮挤出屏幕。多列 `TextInput width(None)` 要各自包在 `col().grow(1.0).min_w(0.0)` 中。
3. `TextArea` 默认回车是提交而非换行；编辑器、AI 输入、Skill 正文都要显式 `.return_inserts_newline(true)`，此时提交快捷键变为 `⌘Return`（macOS）/`Ctrl+Return`，`on_submit` 触发提交。
4. `El` 没有 `flex_shrink`，使用 `.shrink_by(0.0)`；没有 `Color::transparent` 字段，使用 `rune::Color::TRANSPARENT`。
5. headless 测试中后台任务不会自己更新 UI：`AppState` 的 `ai.task` / `sync.slot` / `mcp_task` 必须由 `poll` 驱动，测试里要用 `Runtime` 设置 `rt.poll = Some(app::poll)` 并逐帧 `rt.frame(dt)`；`rt.click("key")` 可直接点击 keyed 元素。
6. 中文字形需要 `script_fallback(*b"Hani", "PingFang SC")`（繁体 `Hant` → `PingFang TC`），否则截图中文缺字。
7. 本机 `ls` 被别名到缺失的 `eza`，脚本中避免依赖 `ls`；`rust-toolchain.toml` 的 1.99.1 + `.cargo/config.toml` 的 rsproxy 源让首次编译可用。
