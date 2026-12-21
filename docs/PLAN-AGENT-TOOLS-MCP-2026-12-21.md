# RuneNote Agent 接管：工具清单 + `mcp-serve` 最小方案（定稿，2026-12-21）

状态：**已定稿（2026-12-21，用户拍板，按草案建议）→ 交主线实现**。参考：`t8y2/motty` 的 `internal/ai/tools`（工具只定义一份，内置 agent 与 MCP 共用）+ `internal/ai/gate`（唯一审批门）。

## 0. 结论

RuneNote 现在**不能**让 agent 接管：AI 面板的 `build_request` 只有 `messages/stream/max_tokens/temperature`，没有 tools、没有 tool_calls 解析、没有循环；`src/mcp.rs` 只是 `mcp.json` 管理 + 连测试，面板不调这些工具；对外只有文件、CLI 子命令和 `runenote serve` Hub API。

要做的最小闭环：**一份工具定义，两个入口（先外部 MCP，后面板 tool calling），同一道审批门**。

- v1 先做 `runenote mcp-serve`（stdio JSON-RPC，**不开新依赖**），让 Alma / Codex / Claude Code / OpenCode 这类外部 agent 直接接管一个 vault。
- v2 再让 AI 面板调同一份工具（OpenAI `tools` 格式 + ReAct 循环，写操作走现有 `pending_ai` / `apply_preview` 确认卡）。
- v1 **不做**：运行中 GUI 的控制（打开标签/切视图）、shell/exec、删除/批量移动、CLI 当面板 provider（Motty 那套隔离最重，最后再说）。

## 1. 现有可复用的东西

| 已有 | 用在哪 |
|---|---|
| `vault.rs` 扫描/读/写/rename/frontmatter/wikilinks | 工具的底层读写；路径规则沿用现有拒绝绝对路径/`..`/隐藏目录 |
| `search.rs`：`filter_notes`、`search_body` | `search_notes` |
| `check.rs`：`check_text`、`cli` 同套规则 | `check_notes` |
| `conflicts.rs` | `list_conflicts` |
| `templates.rs` | `list_templates` / `get_template` |
| `ai_confirm.rs` 的 diff 预览 / `apply_preview` 思路 | v2 面板审批卡；v1 `preview_note_change` |
| `log.rs` 的 `redact` + 0600 原子写 | `app_dir/agent-audit.log` |
| `hub.rs` 的 8 MiB 上限、Bearer 令牌模式 | v1 限额参考；HTTP 模式备用 |
| `src/mcp.rs` 的 JSON-RPC 收发写法 | 反转成 server 时参考 |

## 2. 工具清单（v1，8 个）

按 Motty 的 Kind 分：Read 自动执行；Write 需要策略放行（默认拒绝）。参数一律严格解码，坏参数报错不猜。

| 工具 | Kind | 参数 | 行为 |
|---|---|---|---|
| `search_notes` | Read | `query`, `limit?`(默认 20，上限 100) | 复用 `search_body`/`filter_notes`；返回 `{rel, title, line, snippet}`，按相关度；不返回全库 |
| `read_note` | Read | `rel`, `offset?`, `limit?` | 读正文（返回 `{rel, kind, sha256, size, content}`）；总量上限（建议单次 256 KiB，与现有预览/编辑上限对齐） |
| `list_notes` | Read | `dir?`, `limit?`(默认 200), `offset?` | 列 `.md` 相对路径 + 大小 + mtime；分页 |
| `check_notes` | Read | `paths?`（缺省=当前全部） | 调 `check.rs` 同套规则，返回 `hints`（与 `runenote check-note --json` 同形） |
| `list_conflicts` | Read | 无 | 冲突副本列表（`conflicts.rs`） |
| `list_templates` | Read | 无 | 模板名 + kind + 来源 |
| `preview_note_change` | Read | `rel`, `content` | 只算 diff（unified 摘要 + 前后 sha），**不写盘**；给 agent 自己看/给人看 |
| `write_note` | Write | `rel`, `content`, `base_sha?`, `create?` | `base_sha` 必须等于当前 sha（防覆盖别人改动）；`create:true` 只允许新建；原子写 0600；返回新 sha；`rel` 限 `.md`、vault 内 |

**明确不做（v1）**：`set_frontmatter`（已砍，agent 用 read+write 也能改）、`open_note`（需要 GUI 控制通道，v2）、删除、rename/移动、整库批量写、附件操作、shell/process、插件运行、改 config/mcp.json、改 vault 外任何文件。

## 3. MCP 服务（v1）

新增模块建议：`src/agent_tools.rs`（Spec + 严格解码 + 共享 handler）、`src/mcp_server.rs`（JSON-RPC server）。

```
runenote mcp-serve [--vault <dir>] [--data-dir <dir>]
                   [--access observe|allow-all]     # 默认 observe
                   [--allow-tool <name>]...          # 细粒度：只放行这些写工具
```

- **传输**：stdio 换行 JSON-RPC（`initialize` / `notifications/initialized` / `tools/list` / `tools/call`），兼容 MCP 常见版本 `2025-06-18` / `2025-03-26` / `2024-11-05`；未知方法回 `-32601`。HTTP 模式（loopback + Bearer）**v1 不做**，等真需要再接（Motty 的 HTTP 才有窗口会话，我们 v1 本来也没窗口）。
- **访问级别（已定）**：默认 `observe`（只用 Read 工具；Write 工具直接拒，返回明确 error）。没有 `ask` 档。放行规则：`kind == Read` 或 `--access allow-all` 或工具名在 `--allow-tool` 白名单里，三者满足其一才执行 Write；白名单可只放 `write_note` 做“只给写笔记权限”。
- **审批门**：所有 `tools/call` 走同一个 `gate(tool, args, policy) -> Decision`；内置面板（v2）走同一个函数。Read 自动；Write 只在 policy 允许时执行，且工具内部再做一次 `base_sha` 校验。
- **会话/审计**：`app_dir/agent-audit.log`（一行一次：时间、tool、kind、rel、结果、耗时；**不记正文/不记 key**，经 `log::redact`）。
- **安全**：`--vault` 必须显式或取现有 config 的当前 vault；工具只认该 vault；`.md` 白名单 + 路径穿越拒绝；单次输出/输入上限（建议 256 KiB 输出、8 MiB 写入）；错误信息不回显文件正文；不读环境变量/凭据；不联网。
- **CLI 注册**：`src/main.rs` 加 `mcp-serve` 分支（与 `serve` 平行，不抢 GUI 单实例锁——它是无窗口服务）。

## 4. 验收（写进测试 + `run-acceptance.sh` 冒烟）

1. `tools/list` 返回 8 个名字，schema 合法；未知工具 `-32602`。
2. 坏参数（缺 `rel`、`rel` 含 `..`/绝对路径、非 `.md`）→ 结构化错误，不 panic。
3. `observe` 下调 `write_note` → 拒绝；`allow-all` 在 `/tmp` 副本里 → 成功、sha 变了、权限 0600。
4. `base_sha` 不匹配 → `version_conflict`（不写盘）；`create:true` 目标已存在 → 报错。
5. `check_notes` 结果与 `runenote check-note --json` 同形；`search_notes` limit 生效。
6. audit 日志写入且不含正文/密钥。
7. `printf '<initialize>' | runenote mcp-serve --vault fixtures/vault` 的一次 stdio 往返冒烟。
8. 真机：Alma（或 Codex）用 `mcp.json` 的 stdio 配置连上，`tools/list` 8 个，读/搜/检查通，write 在 observe 下被拒；所有写测试用 temp vault，不碰真实库。

## 5. 分阶段

- **v1（本文档）**：`agent_tools.rs` + `mcp_server.rs` + `mcp-serve` CLI + 测试/文档。
- **v2**：AI 面板 tool calling：`build_request` 加 `tools`，解析流式 `delta.tool_calls`，ReAct 循环（建议默认 ≤8 步），Read 自动、Write 走 `pending_ai` 确认卡 → `apply_preview` 写回。工具不重定义，直接复用 `agent_tools.rs`。先拿默认免费模型（gemini-2.5-flash-lite）实测 tool calling 支持度，不行再换/降级。
- **v3（可选）**：GUI 控制通道（loopback + token 的 control socket，打开笔记/切视图）+ HTTP MCP + 按客户端 token 限工具；本地 CLI 当 provider 的隔离（最后再评估）。

## 6. 已定决策（2026-12-21 用户拍板，按草案建议）

1. 传输：**v1 只 stdio**；HTTP 留到 v3。
2. 写权限：默认 `observe`；`--access allow-all` + `--allow-tool <name>` 白名单两档都有，无 `ask`。
3. `write_note` 用 **`base_sha` 乐观锁**（不匹配返 `version_conflict`，不写盘）；`create:true` 只允许新建。
4. `set_frontmatter` **砍掉**，v1 共 8 个工具。
5. 文件所有权（分 lane）：A `src/agent_tools.rs` + `src/mcp_server.rs`（新建）；B `src/main.rs` 加 `mcp-serve` CLI 分支 + 测试/文档（不碰 `src/state.rs` 等）。主线已把 Phase 2 性能修复提交为 `5b66434`，工作区干净、无冲突。


## 7. 实现记录（2026-12-21）
- v1 已实现：`src/agent_tools.rs`、`src/mcp_server.rs`、`src/main.rs` `mcp-serve` CLI、`scripts/run-acceptance.sh` 冒烟、`docs/mcp-serve.md`；验收记录见 `docs/AGENT-TOOLS-MCP-V1-2026-12-21.md`。
- 验证：986 passed / 7 ignored，check 0 warnings，acceptance 229s；真机 Alma 8 工具连通、observe 拒写不落盘，临时配置已恢复。
