# `runenote mcp-serve` — Agent 工具 / stdio MCP 服务（v1）

`runenote mcp-serve` 把同一个 vault 以 **stdio 换行 JSON-RPC（MCP）** 暴露给外部 agent（Alma / Codex / Claude Code / OpenCode 等）。
它是无窗口子命令，不抢 GUI 单实例锁；工具定义只有一份（`src/agent_tools.rs`），v2 的内置 AI 面板会走同一个审批门。

## 用法

```bash
runenote mcp-serve [--vault <dir>] [--data-dir <dir>] \
                   [--access observe|allow-all] \
                   [--allow-tool <name>]...
runenote mcp-serve --help
```

- `--vault <dir>`：要接管的 vault；缺省取 `RUNENOTE_VAULT` 或 `config.json` 的 `vault_path`。必须是已存在目录。
- `--data-dir <dir>`：应用数据目录（写 `agent-audit.log` 等）；缺省 `RUNENOTE_APP_DIR` / 默认 app dir。
- `--access observe`（默认）：只允许 Read 工具；Write 工具直接拒绝（`permission_denied`）。
- `--access allow-all`：允许 Write 工具。
- `--allow-tool <name>`：细粒度放行某个 Write 工具，可重复（例如只放 `write_note`）。三者满足其一才执行 Write：`kind == Read` / `allow-all` / 工具名在白名单。
- 没有 `ask` 档；默认永远最安全。

## 工具（v1 共 8 个）

| 工具 | Kind | 参数 | 行为 |
|---|---|---|---|
| `search_notes` | Read | `query`（必填，非空）, `limit?`（默认 20，上限 100） | 全文 + 标题搜索，返回 `{rel, title, line, snippet}`；正文命中在前，标题命中（line 0）补齐。 |
| `read_note` | Read | `rel`, `offset?`（字节，默认 0）, `limit?`（默认 200 KiB） | 返回 `{rel, kind, sha256, size, content, offset, limit, truncated}`；`sha256/size` 是整篇文件，`content` 按 UTF-8 字符边界切片。 |
| `list_notes` | Read | `dir?`, `limit?`（默认 200，上限 1000）, `offset?` | 列出 `.md` 的相对路径、大小、mtime 秒，分页返回 `{total, offset, limit, notes}`。 |
| `check_notes` | Read | `paths?`（缺省=全库） | 复用 `check.rs` 规则，返回与 `runenote check-note --json` 同形 `{ok:true, files:[...]}`。 |
| `list_conflicts` | Read | 无 | 只读冲突副本列表 `{ok:true, count, conflicts:[...]}`（与 `runenote conflicts --json` 同形）。 |
| `list_templates` | Read | 无 | 模板列表 `{ok:true, templates:[{name,kind,description,source,path?}]}`。 |
| `preview_note_change` | Read | `rel`, `content` | 只算 diff，不写盘；返回 `{rel, before_sha256, after_sha256, added_lines, removed_lines, diff, diff_truncated}`。不存在的 rel 以空文件作为 before。 |
| `write_note` | Write | `rel`, `content`, `base_sha?`, `create?` | 乐观锁写入：目标存在时 `base_sha` 必须等于当前 sha256（否则 `version_conflict` 不写）；`create:true` 只允许新建（已存在 → `already_exists`）；目标不存在且 `create` 非 true → `not_found`。原子写 0600，成功返回新 `sha256/size/created`。 |

**rel 规则**：仅 vault 内相对 `.md` 路径；拒绝绝对路径、`..`/`.`、反斜杠、NUL、任意隐藏组件（`.` 开头）、非 `.md` 扩展。错误消息不回显文件正文。

**安全限额**：单次成功结果（compact JSON）上限 **256 KiB**（超限 `too_large`）；`write_note` / `preview_note_change` 的 `content` 上限 **8 MiB**；`read_note` 单次默认 200 KiB、硬上限 ~252 KiB。工具不联网、不读环境变量/凭据、不执行 shell、不改 vault 外任何文件。

**审计**：每次已知工具调用（含拒绝/失败）向 `app_dir/agent-audit.log` 追加一行 JSON（0600，best-effort）：
`{"ts":<epoch秒>,"tool":"...","kind":"read|write","rel":null|"...","ok":true|false,"error":null|"code","ms":N}`。
不记录 `arguments` 正文、不记录 key；整行再过 `log::redact`。

## MCP 协议（v1）

- 传输：**仅 stdio**，一行一个 JSON-RPC 消息。stdout 只输出协议响应（不混日志）。
- 支持协议版本：`2025-06-18`、`2025-03-26`、`2024-11-05`；`initialize` 回显客户端请求的受支持版本，否则回 `2025-06-18`。
- 方法：`initialize`、`notifications/initialized`、`ping`、`tools/list`、`tools/call`。
- 错误：未知方法 `-32601`；**未知工具 `-32602`**；参数不是对象/缺 `name`/arguments 非对象 `-32602`；坏 JSON `-32700`；非对象请求 `-32600`。
- `tools/call` 成功：`{"content":[{"type":"text","text":"<compact JSON>"}],"isError":false}`。
- 工具错误：未知工具 / 非法参数映射为 JSON-RPC `-32602`；`permission_denied`、`version_conflict`、`already_exists`、`not_found`、`too_large`、`io_error` 返回 `isError:true`，`content[0].text` 为 `{"error":{"code":"...","message":"..."}}`。
- 错误 code：`invalid_params` / `permission_denied` / `version_conflict` / `already_exists` / `not_found` / `too_large` / `io_error`（未知工具走 RPC error，不出现该 code 在结果里）。

### 客户端配置示例

Alma（`~/.config/alma/mcp.json`，改后 `POST http://127.0.0.1:23001/api/mcp-client/refresh`）：

```json
{
  "mcpServers": {
    "runenote": {
      "command": "/home/solider245/AlmaProjects/runenote/target/debug/runenote",
      "args": ["mcp-serve", "--vault", "/path/to/vault", "--access", "observe"]
    }
  }
}
```

Codex（`~/.codex/config.toml`）：

```toml
[mcp_servers.runenote]
command = "/path/to/runenote"
args = ["mcp-serve", "--vault", "/path/to/vault", "--access", "observe"]
```

要允许写：加 `--access allow-all`，或最小权限 `--allow-tool write_note`。多个客户端同时接管同一 vault 时，`write_note` 的 `base_sha` 乐观锁是唯一的并发覆盖保护（冲突返回 `version_conflict`，重新读取后再写）。

### 手动 stdio 冒烟

```bash
printf '%s\n' \
  '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}' \
  '{"jsonrpc":"2.0","method":"notifications/initialized"}' \
  '{"jsonrpc":"2.0","id":2,"method":"tools/list"}' \
  '{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"list_notes","arguments":{}}}' \
  | RUNENOTE_APP_DIR=/tmp/rn-mcp-app runenote mcp-serve --vault fixtures/vault --access observe
```

## v1 明确不做

`set_frontmatter`、`open_note`（GUI 控制通道 v2）、删除 / rename / 移动 / 批量写、附件操作、shell/process、插件运行、改 `config.json`/`mcp.json`、改 vault 外文件；HTTP MCP 与多客户端 token 限权留待 v3。

## 代码位置 / 测试

- `src/agent_tools.rs`：`Spec` + 严格解码 + handler + `AccessPolicy` + audit；单元测试覆盖 8 工具、路径穿越、权限、乐观锁、输出/写入限额、审计脱敏。
- `src/mcp_server.rs`：JSON-RPC stdio 循环、协议版本、错误映射；单元测试覆盖 initialize 三版本 / tools/list / tools/call / 通知 / 错误码。
- `src/main.rs`：`mcp-serve` CLI 参数解析/路由与测试；`scripts/run-acceptance.sh` 含一次真实二进制 stdio 冒烟（observe 下 `write_note` 被拒且不落盘）。
- 真机接入（Alma/Codex）验证记录见 `docs/AGENT-TOOLS-MCP-V1-2026-12-21.md`。
