# RuneNote 插件框架与 AI-first 扩展规划（草案）

日期：2026-12-19 · 基线：v0.2.1 · 状态：**P1–P3 已实现（未发布），P4 按需触发**
定位：**AI 方便为主，用户辅助**的本地笔记工作台——文件即 API，结构即协议，插件即扩展，核心最小。

---

## 0. 结论先行

1. **暂不引入 SQLite**（不做真源，也不急着加依赖）。以后需要时只做**可丢弃的本地派生索引**（`app_dir/index.sqlite`，可从 vault 重建，不进 vault / 不参与同步）和**插件私有状态**。
2. 先把 **AI-first 文本协议**定死：vault 仍是纯 Markdown + JSON；`frontmatter kind` + 模板 + 证据/清单约定；app_dir 下 `config.json` / `mcp.json` / `skills/` / `templates/` / `plugins/`。
3. 插件系统走 **目录 + 文本 manifest + 子进程 JSON 协议**（不做 Rust dylib / WASM ABI），任何语言可写；AI 能生成、安装、`validate`、`test`、让用户批准权限即可用。
4. 核心只做「文件、编辑/预览、搜索、模板、插件宿主、AI 面板、更新、Hub 同步」，其他能力全部用 **recipe / publish / command 插件** 加减。
5. 「先有自己的部署体系，再接用户体系」：单二进制便携安装 + app_dir + vault + `runenote serve` Hub = 自有底座；EdgeEver / Git / Notion / 飞书 /  clipboard 等通过 publish 插件、导出与 markdown 进出。

---

## 1. 分层与边界

```
vault/                     # 用户数据真源（纯 md，可 git / Syncthing / Hub / S3）
  *.md
  templates/               # 可选：用户自带模板覆盖内置
app_dir/                   # 机器本地状态（不随 vault 同步；可重建/按需备份）
  config.json              # 现有配置（JSON，明文可读）
  mcp.json                 # 现有 MCP 配置
  skills/                  # 现有 skills
  templates/               # 核心模板（内置只读的兜底 + 用户覆盖）
  plugins/                 # 插件源码目录（每个插件一个子目录）
  plugin-data/<id>/        # 插件私有状态/配置（和源码分开，升级插件不覆盖）
  logs/runenote.log
  bin/                     # 便携更新：runenote-<ver> / current / previous（已有）
```

**边界规则**

- core 不知道任何业务集成（EdgeEver / Notion / 飞书 / 特定公司流程）。
- 插件**不能**成为 vault 的唯一读写者：vault 始终能被人类和任何 agent 直接读写。
- 插件声明能力（读/写 vault、网络、执行子进程），由用户批准；默认最小权限。
- 一切自动动作可追溯：插件输出写日志（脱敏），危险动作显式确认。

---

## 2. AI-first 文本协议（v1 草案）

### 2.1 笔记 frontmatter

RuneNote 识别（但不强制）顶层 YAML frontmatter；预览可隐藏 frontmatter，侧栏/检查命令解析它。

```yaml
---
kind: report           # report | ledger | daily | decision | checklist | handoff | runbook | lesson | glossary | note
status: draft          # draft | done | blocked | archived
date: 2026-12-19
tags: [competitor, ai]
evidence: []           # 可选：commit:... / rev=... / path:... / 数字+时间+口径
rollback: ""           # ledger/决策/变更类建议填
---
```

- `kind` 决定 AI 默认提示词、默认模板、检查规则；未知/缺失按 `note` 处理。
- 各 kind 的固定小节（模板提供、检查命令只提示不强制）：
  - `report`：一句话结论 / 证据 / 成果·教训·展望（或按具体报告模板）
  - `ledger`：日期 / 机器 / 改了什么 / 影响 / 回滚方式 / 复盘链接
  - `daily`：索引 + 证据五段式（结论 / 动了什么 / 验证了什么 / 没做什么 / 遗留入口）
  - `decision`：背景 / 选项 A·B·C / 取舍 / 决定 / 复盘条件
  - `checklist`：`- [ ] #编号 ★ 条目` 可被 AI 按编号解析/勾选
  - `handoff`：目标 / 边界 / 验收 / 红线 / 文件所有权
  - `runbook`：可执行步骤 + 精确命令 + 期望输出
  - `lesson`：现象 / 根因 / 修法 / 下次避坑
  - `glossary`：术语 / 定义 / 口径来源
- 模板占位符：`{{date}}` `{{time}}` `{{weekday}}` `{{title}}`（日笔记已有部分支持）。
- 检查命令（规划）：`runenote check-note <path>`——缺 evidence、未勾选项、缺 rollback 等只输出提示/JSON，不阻止保存。

### 2.2 模板发现顺序

1. `vault/templates/<name>.md`（用户覆盖）
2. `app_dir/plugins/<id>/templates/<name>.md`（插件）
3. 内置模板（core）

模板本身带 `kind` 与 `description`；UI 的「从模板新建」和 CLI 的 `runenote template list --json` 都能列出来。

---

## 3. 插件协议 v1

### 3.1 目录结构

```
plugins/<id>/
  plugin.json          # 必需：清单
  README.md            # 给人和 AI 看的用法/权限/示例
  templates/*.md       # recipe 类插件可选
  prompts/*.md         # 可选：AI 提示片段
  bin/…                # 可选：任意语言的可执行入口（脚本/二进制）
```

`app_dir/plugin-data/<id>/` 存该插件的用户配置与状态（不放在插件源码目录）。

### 3.2 `plugin.json` 示例

```json
{
  "id": "edgeever-publish",
  "name": "发布到 EdgeEver",
  "version": "0.1.0",
  "api": 1,
  "description": "把当前笔记通过 EdgeEver MCP 写入指定 notebook（按标题幂等）",
  "types": ["publish"],
  "command": ["python3", "main.py"],
  "permissions": ["vault.read", "net"],
  "config": [
    {"key": "notebook", "type": "string", "label": "默认 notebook", "default": "03"}
  ],
  "dry_run": true
}
```

- `api`: 插件协议大版本（当前 `1`）；core 不认识的 major 直接拒绝并提示。
- `types`（v1 只做三种，互斥可多选）：
  1. **recipe**：无运行入口，只提供 `templates/` + `prompts/` + README；AI 直接读目录使用。
  2. **publish**：输入一篇笔记 JSON，执行导出/发布（EdgeEver、Git、飞书文档/剪贴板导出等）。
  3. **command**：在命令面板/CLI 提供一个动作，可读写 vault（需声明权限）。
- `command`: 参数数组（不走 shell，跨平台安全）；相对路径相对插件目录解析。支持任意语言；没有解释器的机器用自包含二进制或改用 recipe。
- `permissions`: `vault.read` / `vault.write` / `net` / `process`（进程内运行权限提示；core 不假称 OS 沙箱，先做声明 + 首次确认 + 审计日志，后续可加强）。
- `config`: 简单的 key/type/default/label 列表；实际值存 `plugin-data/<id>/config.json`，UI 自动生成最小表单。
- **v1 不做**：自定义 UI 面板、dylib/WASM、后台自动 hook（`on_save` 等）、插件市场服务器。先把「文件 + CLI + 小表单」跑通。

### 3.3 子进程协议（JSON over stdio）

core 调用插件时：

- 启动 `command`（cwd = 插件目录；超时默认 30s，可被 manifest 的 `timeout_secs` 覆盖）。
- 环境变量：`RUNENOTE_APP_DIR`、`RUNENOTE_VAULT`、`RUNENOTE_PLUGIN_ID`、`RUNENOTE_PLUGIN_DATA_DIR`、`RUNENOTE_PLUGIN_API=1`。
- stdin 写一段 JSON；stdout 最后一行输出结果 JSON；stderr 作为日志（core 脱敏/截断保存，失败时 toast 显示末尾几行）。
- 失败返回非 0 或 `{"ok":false,"error":"..."}`；`--dry-run` 时插件只返回预览结果。

**publish 输入/输出示意**

```json
// stdin
{
  "action": "publish",
  "note": {
    "path": "reports/competitor.md",
    "title": "竞品分析",
    "content": "完整 Markdown",
    "frontmatter": {"kind": "report", "tags": ["competitor"]}
  },
  "config": {"notebook": "03"},
  "dry_run": false
}
// stdout
{"ok": true, "message": "已写入 EdgeEver 03-变更与事故", "url": "", "detail": {}}
```

**command 输入/输出示意**

```json
// stdin
{"action": "run", "args": ["--foo"], "note": {"path": "...", "selection": "选中的文本"}}
```

### 3.4 发现、安装、验证

- 扫描 `app_dir/plugins/*/plugin.json`（启动 + 窗口回前台自动重扫，配合外部改动重载）。
- 安装 = 把插件目录复制进 `app_dir/plugins/<id>/`；CLI 用 `runenote plugins add <dir>`（也仍可手动复制）。
- CLI（全部支持 `--json`）：
  - `runenote plugins list [--json]`
  - `runenote plugins validate <dir|id>`
  - `runenote plugins add <dir> [--dry-run] [--enable] [--force]`（校验源目录 `plugin.json`，按 manifest `id` 复制到 `app_dir/plugins/<id>/`，源目录名不必与 id 相同；跳过 `.git`/`plugin-data`/缓存；默认拒绝覆盖，`--force` 才替换；`--dry-run` 只打印计划不写入；`--enable` 复制成功后写 `plugins.json` 启用。源目录符号链接会被拒绝，目标永远在 `app_dir/plugins/` 内）
  - `runenote plugins remove <id> [--dry-run] [--purge-data] [--json]`（删除 `app_dir/plugins/<id>` 并把该 id 从 `plugins.json` 启用列表移除；默认**保留** `app_dir/plugin-data/<id>`，只有 `--purge-data` 才删除对应的插件数据；id 必须是单段安全名，目标不存在时返回清晰错误并退出非零；目标或 `plugin-data/<id>` 为符号链接时不跟随，拒绝可能越出 `app_dir` 的删除；`--dry-run` 做全部校验并打印计划，零写入）
  - `runenote plugins test <id> [--dry-run]`（用 fixture 输入跑协议、校验输出）
  - `runenote plugins enable|disable <id>`
  - `runenote publish <id> <note-path> [--dry-run]`
  - `runenote template list|new <name> [--vault ...]`

安装示例（参考插件）：

```bash
runenote plugins add examples/plugins/edgeever-publish --dry-run   # 先看计划
runenote plugins add examples/plugins/edgeever-publish --enable    # 安装并启用
runenote publish edgeever-publish reports/x.md --dry-run            # 发布前干跑
```
- 设置页新增 **插件** 分区：列出插件、启停、权限、config 表单、最近一次错误（复用设置页样式）。

---

## 4. AI 的接入与「先自有部署，再接用户体系」

### 4.1 AI 使用流程（理想路径）

1. AI 读 README / `docs/PLUGIN-FRAMEWORK-PLAN` → 下载单二进制 → 校验 checksums。
2. `runenote init --vault /tmp/rn-vault`（规划，创建最小 vault/config/templates）或直接指定已有 vault。
3. 把插件目录复制进 app_dir/plugins → `runenote plugins validate` → `runenote plugins test --json`。
4. 用户确认权限（vault.write/net 等）→ 开启插件。
5. 用 recipe/模板产出报告或 `runenote publish <id> <note>` 推到用户已有系统（EdgeEver/Notion/飞书/剪贴板/Git）。
6. 用户随时看文件/UI diff；不满意让 AI 改模板或插件，改完重跑测试。

### 4.2 参考配方（写进 README 的「常见用法」）

- **竞品分析**：`competitor-analysis` recipe 提供 `report` 模板（竞品矩阵 + 证据 + 结论）+ `checklist`；AI 填内容/跑检查/导出。
- **变更台账**：`ledger` 模板 + EdgeEver 发布插件；回滚字段必填。
- **故障复盘**：`runbook` + `lesson` + `report`，发布到 EdgeEver `03-变更与事故`。
- **决策记录**：`decision` ADR，AI 可检索历史决策。
- **内容初稿**：`brief → draft → review checklist → 导出/复制`。
- **多 agent 交接**：`handoff` 模板 + 一个 vault 作为共享工作目录。

### 4.3 预写规划（让用户用自己的习惯改）

仓库里提供 `docs/recipes/*.md`：每个 recipe 一页，写清「这个流程做什么 / 需要哪个插件或模板 / 给 AI 的提示词示例 / 怎么改成自己的」。用户直接说「按 recipes/竞品分析.md 帮我改」，AI 照文档改插件或模板即可。

---

## 5. 官方/参考插件（先做 2 个验证协议）

1. **`edgeever-publish`（publish）**：当前笔记 → EdgeEver MCP 写入；token 读 `EDGEEVER_TOKEN` 或 `~/.config/alma/secrets/edgeever.env`（也支持插件 config/secret 字段，界面掩码）；默认 notebook 03；按标题幂等；dry-run 只显示标题/目标；mock 测试。
   - 开放问题：参考实现用 Python 脚本（开发快，但依赖目标机器有 python）还是 Rust 小二进制（单文件、跨平台，但用户改起来门槛高）？建议：协议先支持 command 数组，官方参考插件提供 **Rust 内置风格的小二进制或 Python 两种示例**，实际先做 Python 并在 README 明示依赖。
2. **`competitor-analysis`（recipe）**：只含模板 + 提示词 + 检查表；验证「不改代码也能把常用场景当插件发」。
3. 后续候选：`markdown-export`（publish，导出当前笔记/整个 vault 为 zip）、`notion-clipboard`/`feishu-copy`（复制为 Markdown/富文本，不直连 API）、`git-publish`。

---

## 6. 路线图（分阶段，先协议后代码）

- **P0（现在）**：评审本草案；确认 §8 的开放问题；不写代码。
- **P1（核心骨架）**：frontmatter 解析 + `kind` 模板/内置模板 + 模板 CLI；插件扫描/manifest 解析/`validate`/`list`/`test`/`run` 子进程协议；设置页插件区；自动重扫。验收：mock 插件（recipe/publish/command 各 1）测试 + headless 截图。
- **P2（参考插件）**：`edgeever-publish` + `competitor-analysis` recipe + `docs/recipes/*`；README「AI-first / 插件 / 常见配方」章节；acceptance 覆盖。
- **P3（AI 体验）**：`runenote init`、`--json` 面完善、剪贴板新建 `⌘⇧V`、复制当前笔记、Syncthing 忽略规则、About 打开目录等已列的小项。
- **P4（按需）**：SQLite 派生索引（触发条件：几千篇 vault 或实测慢；`rusqlite` bundled，三端交叉编译先验证；`app_dir/index.sqlite`，可删除重建，绝不进 vault/同步）。

### 明确暂缓 / 不做

- SQLite 作为真源 / 存笔记正文
- Rust dylib / WASM 插件 ABI（先用子进程）
- Notion / 飞书双向 API 同步（继续 Markdown/剪贴板/导出单向）
- 插件市场服务器、付费、账号体系
- v1 自定义 UI 面板与自动后台 hooks

---

## 7. SQLite 决策记录

- 现在：不上。文本优先、最小依赖、无实测瓶颈、避免跨平台 C 编译风险。
- 未来：只做 `app_dir/index.sqlite` 派生索引（FTS5、标签/大纲/链接）+ 插件私有状态；`rusqlite` `bundled`，后台线程，WAL，`user_version` 迁移，`index rebuild`，损坏自动回退扫描。
- 触发条件：vault 规模/延迟实测阈值、插件事务队列需求、用户明确 SQL 查询需求。

---

## 8. 需要你确认的开放问题（默认建议）

1. **插件协议**：同意「目录 + plugin.json + 子进程 JSON stdio，v1 只做 recipe/publish/command」吗？（默认：同意）
2. **权限**：先声明 `vault.read/write/net/process` + 首次启用确认 + 审计日志，不假装 OS 沙箱？（默认：这样）
3. **参考插件语言**：`edgeever-publish` 先 Python 脚本（快、好改）还是 Rust 小二进制（无运行时依赖）？（默认：协议不限制；首个示例用 Python，README 写明依赖；后续可换 Rust）
4. **模板 kind 名称**：`report/ledger/daily/decision/checklist/handoff/runbook/lesson/glossary/note` 够用吗？（默认：够，先不扩）
5. **EdgeEver 发布**：默认 notebook `03-变更与事故`、按标题幂等、token 从 `EDGEEVER_TOKEN`/`secrets/edgeever.env` 读取；是否也允许在设置页填 token 存 `plugin-data`？（默认：环境变量/现有 secrets 优先，插件 config 可选）
6. **插件安装**：先手动复制目录 + `plugins validate/test` 够不够？还是 P1 就做 `plugins add <dir>`？（默认：先手动 + CLI validate，`git-url` 留后）
