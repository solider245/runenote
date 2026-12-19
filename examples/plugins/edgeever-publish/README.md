# edgeever-publish：把笔记发布到 EdgeEver

RuneNote `publish` 类型参考插件。读取 stdin 上的笔记 JSON，通过 EdgeEver MCP（JSON-RPC over HTTP）
把 Markdown 写入指定 notebook，按标题幂等：同标题笔记若已存在则跳过，不重复创建。
适合把竞品分析、变更台账、故障复盘等报告沉进 EdgeEver（例如 `03-变更与事故` 笔记本）。

## 权限

| 权限 | 用途 |
|---|---|
| `vault.read` | 只读笔记正文与 frontmatter，**不修改 vault** |
| `net` | 仅访问 `https://ever.565600.xyz/mcp` |

## 配置

| key | 类型 | 默认 | 说明 |
|---|---|---|---|
| `notebook` | string | `"03"` | 目标笔记本。支持缩写 `00`~`05`、`nb_xxxx` ID，或笔记本全名 |

配置值由运行层存入 `app_dir/plugin-data/edgeever-publish/config.json`，插件通过 stdin 的 `config` 字段接收。

> `plugin.json` 里的 `dry_run: true` 表示该插件支持 dry-run（能力元信息）；实际是否干跑由 `runenote publish ... --dry-run` 传入的 `dry_run` 决定。

## Token 来源（只写路径/变量名，绝不打印 token 值）

真实发布需要 EdgeEver API token，按优先级读取：

1. 环境变量 `EDGEEVER_TOKEN`
2. 文件 `~/.config/alma/secrets/edgeever.env`（宽松解析 `KEY=VALUE` / `export KEY=VALUE` 行，值可用引号包裹）

插件只读取 token，**不打印、不写入日志**。dry-run 模式完全不需要 token。

## 用法示例

### dry-run（不联网、不写入，可在任意机器上跑）

```bash
printf '%s' '{"action":"publish","note":{"path":"reports/competitor.md","title":"竞品分析","content":"# 竞品分析\n","frontmatter":{"kind":"report"}},"config":{"notebook":"03"},"dry_run":true}' | python3 main.py
```

预期输出：

```json
{"ok":true,"message":"dry-run: 将发布 竞品分析 到 notebook 03","detail":{"action":"publish","note":{"path":"reports/competitor.md","title":"竞品分析"},"notebook":"03","dry_run":true,"content_chars":13}}
```

### 真实发布

```bash
export EDGEEVER_TOKEN=...   # 或者把 EDGEEVER_TOKEN=... 写入 ~/.config/alma/secrets/edgeever.env
printf '%s' '{"action":"publish","note":{"path":"reports/change-ledger.md","title":"Q4 变更回滚","content":"# 变更回滚\n","frontmatter":{"kind":"ledger"}},"config":{"notebook":"03"}}' | python3 main.py
```

预期输出：

```json
{"ok":true,"message":"已写入 EdgeEver 03-变更与事故","url":"","detail":{"notebook":"nb_79fd363d3a1645bb80f7e1ede7692114","notebook_name":"03-变更与事故","title":"Q4 变更回滚","skipped":false,"result":{}}}
```

若同标题笔记已存在：

```json
{"ok":true,"message":"已存在同标题笔记，未重复写入：Q4 变更回滚","url":"","detail":{"notebook":"...","notebook_name":"03-变更与事故","title":"Q4 变更回滚","skipped":true}}
```

出错示例：

```json
{"ok":false,"error":"缺少 EdgeEver token：请设置环境变量 EDGEEVER_TOKEN，或写入 ~/.config/alma/secrets/edgeever.env"}
```

## 安装：复制到 app_dir/plugins

把本目录（`plugin.json`、`main.py`、`README.md`）完整复制到应用数据目录的插件目录，目录名即插件 id：

- Linux：`~/.config/runenote/plugins/edgeever-publish/`
- macOS：`~/Library/Application Support/RuneNote/plugins/edgeever-publish/`
- Windows：`%APPDATA%\RuneNote\plugins\edgeever-publish/`

若设置了 `RUNENOTE_APP_DIR`，则用 `$RUNENOTE_APP_DIR/plugins/edgeever-publish/`。

复制后：

```bash
runenote plugins validate edgeever-publish
runenote plugins test edgeever-publish --dry-run   # 用 fixture 走干跑，不联网
```

用户确认 `vault.read` / `net` 权限后，在设置 → 插件 中启用即可；再用 `runenote publish edgeever-publish <note-path>` 发布笔记。

## 如何停用

- 设置 → 插件 → `edgeever-publish` → 停用；或
- 删除 `plugins/edgeever-publish/` 目录并重启应用。

停用不会删除已发布到 EdgeEver 的笔记，也不改动 vault。

## 已知限制

1. 依赖目标机器有 `python3`（仅用标准库，无第三方依赖）。
2. 观察到的 EdgeEver MCP 工具只有 `list_notebooks` / `list_memos` / `create_memo`，**没有按标题更新现有笔记的工具**。因此同标题再次发布会跳过（幂等：不重复创建），但不会把新内容写入已有笔记；如需改正，请在 EdgeEver 里手动编辑，或等待后续版本补充更新工具。本插件**不编造**不存在的 API。
3. notebook 缩写 `00`~`05` 映射的是运维笔记本全名；若你的 EdgeEver 实例不同，请用 `nb_xxxx` ID 或笔记本全名。
4. 真实模式需要网络与有效 token；dry-run 不联网、不写入，适合 CI / 离线校验。
