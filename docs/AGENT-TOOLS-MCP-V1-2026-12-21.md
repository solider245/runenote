# Agent 工具 + `mcp-serve` v1 实现记录（2026-12-21）

> 依据：`docs/PLAN-AGENT-TOOLS-MCP-2026-12-21.md`（定稿 `71c6c8d`）。实现文件：`src/agent_tools.rs`、`src/mcp_server.rs`、`src/main.rs`（`mcp-serve` CLI）、`src/conflicts.rs`（`collect_conflicts` 改 pub）、`scripts/run-acceptance.sh`（stdio 冒烟）、`docs/mcp-serve.md`。未发版、未部署。

## 1. 实现要点
- **单一定义 + 单一审批门**：`agent_tools::AgentTools` 的 8 个 `Spec`（`search_notes` / `read_note` / `list_notes` / `check_notes` / `list_conflicts` / `list_templates` / `preview_note_change` / `write_note`）带严格 JSON Schema 与 `deny unknown arguments` 解码；所有 `tools/call` 先 `AccessPolicy`（Read 恒放行，Write 仅 allow-all 或 `--allow-tool` 白名单），拒绝时零文件系统写入。
- **stdio MCP 服务**：`src/mcp_server.rs` 逐行 JSON-RPC，支持 `initialize`（`2025-06-18` / `2025-03-26` / `2024-11-05`，不支持版本回 `2025-06-18`）、`notifications/initialized`、`ping`、`tools/list`、`tools/call`；未知方法 `-32601`、未知工具/非法参数 `-32602`、坏 JSON `-32700`、非对象 `-32600`；stdout 只输出协议响应。v1 仅 stdio（HTTP 不做）。
- **CLI**：`runenote mcp-serve [--vault <dir>] [--data-dir <dir>] [--access observe|allow-all] [--allow-tool <name>]...`（支持全局 `--vault` 放子命令前）；无窗口、不抢 GUI 单实例锁；缺省 vault 取 `RUNENOTE_VAULT` / config `vault_path`，否则退出 2。
- **写安全**：`write_note` `.md` 白名单 + 拒绝绝对路径/`..`/隐藏组件/反斜杠；`base_sha` 不匹配/缺失（目标存在）→ `version_conflict` 不写盘（写前再次校验）；`create:true` 已存在 → `already_exists`；只允许新建或乐观锁更新；原子写 0600；`content` 上限 8 MiB。
- **限额 / 审计**：成功结果 compact JSON 上限 **256 KiB**（超限 `too_large`）；`read_note` 默认 200 KiB / 硬上限 ~252 KiB、UTF-8 边界安全；`write_note` 8 MiB；每次已知调用写 `app_dir/agent-audit.log`（ts/tool/kind/rel/ok/error/ms，0600，best-effort，不记 arguments/正文/key，整行 `log::redact`）。
- **协议错误映射**：未知工具/非法参数 → JSON-RPC `-32602`；`permission_denied` / `version_conflict` / `already_exists` / `not_found` / `too_large` / `io_error` → `tools/call` 结果 `isError:true`，`content[0].text` 为 `{"error":{"code":...,"message":...}}`。

## 2. 验证
- `cargo check --bin runenote --tests`：**0 warnings**。
- 全量测试：**986 passed / 7 ignored / 0 failed**（83.51s）。
- `scripts/run-acceptance.sh`：**ALL ACCEPTANCE CHECKS PASSED（229 秒）**；新增 `mcp-serve` 真实二进制 stdio 冒烟：initialize / tools/list（8 工具）/ `list_notes` 成功 / observe 下 `write_note` 被拒且不落盘 / audit 含 `permission_denied`。
- 单元测试：`agent_tools::` 11 项（8 工具 schema、坏参数/路径穿越、observe 拒绝、allow-all/allow-list、0600、version_conflict、create 冲突、search/list/check/preview、审计不含正文/假 key、256 KiB 输出限制、8 MiB 写限制）；`mcp_server::` 6 项（三协议版本、通知/ping/未知方法、tools/list 8、tools/call 成功/拒写/conflict、错误码、allow-all 写）；`main` CLI 解析/路由 2 项。
- **真机 Alma 接入**（临时在 `~/.config/alma/mcp.json` 加 `runenote` 条目指向 `fixtures/vault`，`--access observe`）：
  - `POST /api/mcp-client/refresh` 后 `alma tool list` 出现 8 个：`runenote__search_notes` / `read_note` / `list_notes` / `check_notes` / `list_conflicts` / `list_templates` / `preview_note_change` / `write_note`。
  - `alma tool call runenote__list_notes '{}'` → `ok:true`，列出 8 篇 fixture 笔记；`read_note {"rel":"欢迎.md"}` → 返回正文/sha/kind；`search_notes {"query":"欢迎","limit":2}` → 正常返回；`check_notes {"paths":["欢迎.md"]}` → `{"files":[{"hints":[],"kind":"note","path":"欢迎.md"}],"ok":true}`。
  - `write_note {"rel":"x.md","content":"x","create":true}` → `isError:true` + `permission_denied`，`fixtures/vault/x.md` 不存在；audit 记录 `permission_denied`。
  - 测试结束已恢复原 `~/.config/alma/mcp.json`（确认无 `runenote` 残留）并刷新；未触碰真实笔记库。
- 限制/遗留：v1 只 stdio；大库 `check_notes` 全量结果若超 256 KiB 返回 `too_large`（按路径分批）；`search_notes` 每次读库扫描（未接缓存）；`preview_note_change` diff 为简化 LCS（大文件退化全删+全加并截断）；v2 面板 tool calling 待做。
