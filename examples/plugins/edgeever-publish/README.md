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

插件只读取 token，**不打印、不写入日志**。dry-run 模式完全不需要 token，也不联网。

## 安装

### 推荐：`runenote plugins add`

插件目录在仓库里是 `examples/plugins/edgeever-publish/`。先看计划（不写入），再安装：

```bash
# 只预览：校验 plugin.json、列出将复制的文件与目标目录
runenote plugins add examples/plugins/edgeever-publish --dry-run

# 安装到 app_dir/plugins/edgeever-publish/ 并启用
runenote plugins add examples/plugins/edgeever-publish --enable

# 升级/覆盖已有安装（plugin-data 里的配置不会被删除）
runenote plugins add examples/plugins/edgeever-publish --force --enable
```

`plugins add` 会复用 `plugins validate` 的校验：源目录必须存在且含 `plugin.json`，id 必须是安全的单段目录名；
目标已存在时默认拒绝（需 `--force`）；源目录中的符号链接会被拒绝，不会复制到 `app_dir` 之外。
`--dry-run` 只做检查并打印计划，不写文件、不启用。

### 手动复制（等价做法）

把本目录（`plugin.json`、`main.py`、`README.md`）完整复制到应用数据目录的插件目录，目录名即插件 id：

- Linux：`~/.config/runenote/plugins/edgeever-publish/`
- macOS：`~/Library/Application Support/RuneNote/plugins/edgeever-publish/`
- Windows：`%APPDATA%\RuneNote\plugins\edgeever-publish/`

若设置了 `RUNENOTE_APP_DIR`，则用 `$RUNENOTE_APP_DIR/plugins/edgeever-publish/`。

安装后验证：

```bash
runenote plugins validate edgeever-publish
runenote plugins test edgeever-publish --dry-run   # 用 fixture 走干跑，不联网
```

`vault.read` / `net` 权限需用户确认；`plugins add --enable` 或设置 → 插件 中启用。

## 发布笔记

### dry-run（不联网、不写入、不需要 token）

先确认标题、目标 notebook 与内容长度：

```bash
runenote publish edgeever-publish reports/competitor.md --dry-run
runenote publish edgeever-publish reports/competitor.md --dry-run --json   # 完整 detail
```

预期输出（`--json` 时）：

```json
{"ok":true,"message":"dry-run: 将发布 竞品分析 到 notebook 03","detail":{"action":"publish","note":{"path":"reports/competitor.md","title":"竞品分析"},"notebook":"03","dry_run":true,"content_chars":13}}
```

### 真实发布

确认 token 已就位（只设置变量或写文件，不要把 token 贴进命令历史/笔记）：

```bash
export EDGEEVER_TOKEN=...   # 或者把 EDGEEVER_TOKEN=... 写入 ~/.config/alma/secrets/edgeever.env
runenote publish edgeever-publish reports/change-ledger.md
```

预期输出：

```json
{"ok":true,"message":"已写入 EdgeEver 03-变更与事故","url":"","detail":{"notebook":"nb_...","notebook_name":"03-变更与事故","title":"Q4 变更回滚","skipped":false,"result":{}}}
```

若同标题笔记已存在：

```json
{"ok":true,"message":"已存在同标题笔记，未重复写入：Q4 变更回滚","url":"","detail":{"notebook":"...","notebook_name":"03-变更与事故","title":"Q4 变更回滚","skipped":true}}
```

出错时 stdout 仍是单行 JSON，进程退出码非 0：

```json
{"ok":false,"error":"缺少 EdgeEver token：请设置环境变量 EDGEEVER_TOKEN，或写入 ~/.config/alma/secrets/edgeever.env"}
```

### 直接调试插件（不经过 RuneNote）

```bash
cd examples/plugins/edgeever-publish
python3 main.py --help
printf '%s' '{"note":{"path":"reports/x.md","title":"竞品分析","content":"# 竞品分析\n","frontmatter":{"tags":"[competitor, ai]"}},"config":{"notebook":"03"},"dry_run":true}' | python3 main.py
printf '%s' '{"note":{"title":"标题","content":"# 内容\n"},"dry_run":true}' | python3 main.py --dry-run   # --dry-run 强制干跑
```

## 如何停用

- 设置 → 插件 → `edgeever-publish` → 停用；或
- 删除 `plugins/edgeever-publish/` 目录并重启应用。

停用不会删除已发布到 EdgeEver 的笔记，也不改动 vault。

## 已知限制

1. 依赖目标机器有 `python3`（仅用标准库，无第三方依赖）。
2. 观察到的 EdgeEver MCP 工具只有 `list_notebooks` / `list_memos` / `create_memo`，**没有按标题更新现有笔记的工具**。因此同标题再次发布会跳过（幂等：不重复创建），但不会把新内容写入已有笔记；如需改正，请在 EdgeEver 里手动编辑，或等待后续版本补充更新工具。本插件**不编造**不存在的 API。
3. notebook 缩写 `00`~`05` 映射的是运维笔记本全名；若你的 EdgeEver 实例不同，请用 `nb_xxxx` ID 或笔记本全名。
4. 真实模式需要网络与有效 token；dry-run 不联网、不写入，适合 CI / 离线校验。
