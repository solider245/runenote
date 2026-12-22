# RuneNote · 符文笔记

> 用 [Rune](https://github.com/anomalyco/rune)（Rust 原生 UI 框架）写的本地优先 Markdown 笔记 demo：
> Obsidian 兼容 vault + AI 面板 + MCP + Skills + S3 同步 + 可执行文件级自动更新。

[![Release](https://img.shields.io/github/v/release/solider245/runenote?include_prereleases)](https://github.com/solider245/runenote/releases/latest)
[![CI](https://img.shields.io/github/actions/workflow/status/solider245/runenote/ci.yml?branch=main)](https://github.com/solider245/runenote/actions/workflows/ci.yml)
[![License](https://img.shields.io/github/license/solider245/runenote)](https://github.com/solider245/runenote/blob/main/LICENSE)

`Rust 1.99.1` · `Rune @ 6751b5f` · `MIT` · Linux / macOS / Windows

| 主页 | AI 面板 | MCP 管理 |
|---|---|---|
| ![主页](out/01-home.png) | ![AI](out/05-ai.png) | ![MCP](out/06-mcp.png) |

### 截图总览

| 01 主页 | 02 预览 | 03 调色板 |
|---|---|---|
| [![01 主页](out/01-home.png)](out/01-home.png) | [![02 预览](out/02-preview.png)](out/02-preview.png) | [![03 调色板](out/03-palette.png)](out/03-palette.png) |
| 04 设置 | 05 AI 面板 | 06 MCP 管理 |
| [![04 设置](out/04-settings.png)](out/04-settings.png) | [![05 AI 面板](out/05-ai.png)](out/05-ai.png) | [![06 MCP 管理](out/06-mcp.png)](out/06-mcp.png) |
| 07 Skills | 08 浅色主题 | 09 同步设置 |
| [![07 Skills](out/07-skills.png)](out/07-skills.png) | [![08 浅色主题](out/08-light.png)](out/08-light.png) | [![09 同步设置](out/09-sync-settings.png)](out/09-sync-settings.png) |
| 10 搜索 | 11 每日笔记 | 12 快捷键 |
| [![10 搜索](out/10-search.png)](out/10-search.png) | [![11 每日笔记](out/11-daily.png)](out/11-daily.png) | [![12 快捷键](out/12-keys-help.png)](out/12-keys-help.png) |
| 13 专注模式 | 14 空搜索 | 15 插件 |
| [![13 专注模式](out/13-focus-mode.png)](out/13-focus-mode.png) | [![14 空搜索](out/14-search-empty.png)](out/14-search-empty.png) | [![15 插件](out/15-plugins.png)](out/15-plugins.png) |

---

## 1. 这是 Rune 的演示仓库

RuneNote 首先是 **[Rune](https://github.com/anomalyco/rune) 的演示应用**，不是 Rune 官方项目。

- Rune（`anomalyco/rune`）：Rust 原生跨平台 UI 框架，`MIT`，2026-10-22 建仓；截至 2026-12-18 约 **11,888 ★ / 539 fork**；本项目钉在 `rev 6751b5f`（见 `Cargo.toml` / `rust-toolchain.toml`）。
- RuneNote 用它实现了一个完整可用的桌面应用：三栏布局、标签页、Markdown 编辑/预览、命令面板、设置弹窗、主题切换、SSE 流式对话、JSON-RPC stdio 进程管理、系统文件对话框、headless 截图场景（debug）。
- 形态上的卖点：**纯 Rust 单可执行文件**，没有 Electron / WebView / Node 运行时；三个平台是同一份代码；release 体积 52–68 MB。
- 定位：**demo / 示例仓**。单 crate（`src/`，v0.1 基线 9,355 行 / 25 个源文件，v0.2 继续在其上增长），**1131 个测试**（另有 11 个 `#[ignore]` 真网/性能烟测），用来展示 Rune 能做什么、以及可以怎么快速 fork 改造成自己的应用。

## 2. 竞品分析与优劣（带数字）

数据抓取时间 **2026-12-18**；★/fork 来自 GitHub API，包体是各项目 latest release 的示例资产（AppImage / DMG / 裸二进制），数字会随时间变化。

| 项目 | 技术栈 | License | GitHub ★ | Fork | 发行包示例 |
|---|---|---|---:|---:|---|
| **RuneNote（本仓库）** | Rust + Rune 原生 | MIT | 0（刚公开的 demo） | 0 | **52.1–67.6 MB**（裸二进制） |
| Obsidian | 闭源 · Electron | 闭源免费 | 24,278（`obsidian-releases`，非应用仓） | 8,074 | — |
| Logseq | Clojure · Electron | AGPL-3.0 | 45,933 | 2,913 | 173.1 MB（macOS arm64 dmg） |
| Joplin | TypeScript · Electron | 开源（混合） | 57,683 | 6,559 | 197.8 MB（AppImage） |
| SiYuan | TypeScript · Electron | AGPL-3.0 | 47,746 | 3,166 | 275.6 MB（AppImage） |
| AFFiNE | TypeScript · Electron | 自定义开源 | 83,069 | 6,120 | 183.0 MB（AppImage） |
| AppFlowy | Dart · Flutter | AGPL-3.0 | 80,622 | 6,507 | 183.9 MB（AppImage） |

| 维度 | RuneNote | Obsidian | Logseq | Joplin | SiYuan | AFFiNE |
|---|---|---|---|---|---|---|
| 本地 Markdown 文件 | ✅ 纯 `.md` | ✅ | ✅ | ✅ | ⚠️ 自有格式为主 | ⚠️ 自有格式为主 |
| 内置 AI 面板 | ✅ OpenAI 兼容 SSE | ➖ 插件 | ➖ 插件 | ➖ 插件 | ✅ | ✅（云） |
| MCP | ✅ 管理 + 连通测试 | ➖ | ➖ | ➖ | ➖ | ➖ |
| Skills / 提示词管理 | ✅ | ➖ | ➖ | ➖ | ➖ | ➖ |
| 插件生态 | ⚠️ 本地插件框架（v1，无市场） | **11,844 插件 / 1,112 主题** | 有插件市场 | 有插件市场 | 有插件市场 | 有插件市场 |
| 移动端 | ❌ | ✅ | ✅ | ✅ | ✅ | ✅ |
| 自动更新 | ✅ 便携文件 + 版本指针 | ✅ | ✅ | ✅ | ✅ | ✅ |

**RuneNote 的优势**

- **轻**：52–68 MB 单文件 vs Electron 系 150–305 MB 安装包；无 Chromium/Node 常驻。
- **本地优先 + 可接自己的 AI**：纯 `.md`；AI 走任意 OpenAI 兼容网关（本地/云端都行），不绑定厂商；无遥测。
- **AI 工作流原生**：内置 AI 面板、MCP 服务器管理/测试、Skills 目录（`SKILL.md` 两种布局都吃）。
- **代码小、好改**：MIT、一个 crate、约 1 万行；`AGENTS.md` + ≥150 测试 + headless 截图 + 三平台 release CI；自动更新零安装器。
- **Rune 示例价值**：可作为 Rune 应用模板，展示 Rune + Rune Kit 在真实桌面应用里的用法。

**RuneNote 的劣势**

- **demo 级**：插件生态刚起步（v1 只有本地插件，无市场/自定义 UI）、无移动端、无图谱/Canvas、无多人协作、无块级引用/数据库。
- **功能深度有限**：MCP 只管理和测试、不执行工具；AI 只读当前笔记、不写文件；同步不做删除传播、冲突靠 `.conflict-*` 副本。
- **没有签名/公证/安装器**：macOS Gatekeeper、Windows SmartScreen 会提示；需手动 chmod/右键打开。
- **性能未大规模验证**：已补正文缓存与搜索防抖，但没在超大 vault 上做基准测试。
- **社区为零**：刚公开的 demo，Star/Issue/插件生态都从 0 开始；框架绑定 Rune 固定 rev，升级要跟着改。
- **平台只有 3 个**：Linux x64 / macOS arm64 / Windows x64（mac x64 暂无包）。

## 3. 用 AI 一键接管继续开发

仓库是 AI-friendly 的：`AGENTS.md`（agent 约定）、`BRIEF.md`（v0.1 原始需求，历史快照）、`REPORT.md`（v0.1 交付报告，历史快照）、`CHANGELOG.md`（当前状态）、`tests/` + mock 服务器。

```bash
git clone https://github.com/solider245/runenote.git
cd runenote
claude        # 或 codex / opencode / cursor 等能跑终端的 coding agent
```

Claude Code / Codex / opencode 会自动读取 `AGENTS.md`；也可以直接粘贴这段「接管指令」：

```text
你是 RuneNote 的新维护者。先读 AGENTS.md、README.md、CHANGELOG.md，再读 BRIEF.md 与 REPORT.md
（后两者是 v0.1 历史快照，以 CHANGELOG 为准）。

1) 先跑 `RUSTUP_TOOLCHAIN=1.99.1 cargo test --bin runenote` 确认测试全绿（≥150 passed，4 ignored）。
2) Rune 版本固定在 Cargo.toml / rust-toolchain.toml，不要随意升级依赖。
3) 从 README「已知限制」或 CHANGELOG 里挑一个最小、可验证的改进：
   写代码 → 补测试 → 更新 CHANGELOG → 跑 cargo check（0 warning）和测试 → 提交一个清楚的小 commit。
4) 保持项目约束：#![deny(unsafe_code)]、单 crate、不引入 Electron/Node、不提交密钥/个人配置。
5) 最后按「做了什么 / 怎么验证 / 遗留什么」三行向我汇报。

发布：改 Cargo.toml 的 version → 推送 tag `vX.Y.Z`（或在 Actions 手动跑 release workflow），
流水线会自动构建三平台二进制 + checksums.txt + latest.json。先用 `cargo run -- --vault fixtures/vault`
或 `cargo test` 本地验，别直接烧发布。

只想多端测试、不发布：推 `test-build` 分支（或手动跑 `test-build` workflow），产物是带 commit sha 的
Actions artifact，不动版本号 / tag / Release / R2；下载用 `scripts/fetch-test-build.sh`，
细节见 `docs/SYNC-DEPLOY.md` 第 11 节。
```

其它可用的「一键」入口：

- 直接给 agent 一句话：`claude "读 AGENTS.md 并接管：先跑测试，然后从 README 已知限制里挑一个最小改进，补测试、更新 CHANGELOG、提交"`
- 开发机要求：Rust `1.99.1`（`rust-toolchain.toml` 钉死）；Python 3 只在 mock 测试/打包脚本里可选使用。

---

## 4. 这是什么

一个本地优先的 Markdown 笔记桌面应用：

- **编辑器 / 预览**：Markdown 编辑、预览、自动保存（2 秒防抖）、多标签、文件树（可按最近修改排序）、每日笔记；保存走「临时文件 → rename」原子写；字号 / 行高可调；>200KB 的笔记预览截断并可「查看全文」；`[[标题#小节]]` 直接跳到对应标题。
- **搜索**：正文多词 AND（命中片段围绕关键词居中）、标题打平按修改时间排序、命中 100 条即停；空结果给出空状态与清空按钮。
- **AI 面板**：OpenAI 兼容 `/chat/completions`，SSE 流式；可附加当前笔记；启用的 Skill 会拼进系统提示词；`temperature` / `max_tokens` 可配；`reasoning_content` 单独展示；显示 tokens 与耗时；历史自动裁剪（最近 12 条或 24k 字符）；失败重试保留上一条 prompt；`/models` 下拉选模型；助手消息可「追加到当前笔记」（写回当前标签页草稿、标 dirty、触发保存、toast；无当前笔记或空回答安全处理）；编辑器选区可发「问 AI」或插入旁注块（普通 Markdown 引用块）。
- **MCP 管理器**：管理 `mcp.json`（增删改、支持 `cwd`、粘贴 JSON 批量导入、名称去空格去重），「测试连接」拉起 stdio server 做 `initialize` + `tools/list`，「全部测试」批量测并显示耗时，失败时显示 stderr 尾 5 行。
- **Skills**：`skills/*.md` 或 `skills/<slug>/SKILL.md`，支持 `>`/`|` 多行 description；可批量导入目录、改 slug、全部启用/停用、预览拼出来的 system prompt，并显示启用数与总字符数（超 20k 截断提示）。
- **插件与模板**：`runenote template` 内置 9 种 `kind` 模板（`report` / `ledger` / `daily` / `decision` / `checklist` / `handoff` / `runbook` / `lesson` / `glossary`，按 vault → 插件 → 内置发现）；插件目录 + `plugin.json` + 子进程 JSON stdio（`recipe` / `publish` / `command`，权限声明、默认 30s 超时、dry-run、`plugin-data` 配置）；设置页有插件区，CLI 有 `runenote plugins …` / `runenote publish …`。
- **同步 / 通知 / Git**：S3 兼容双向同步（SigV4 自实现，4 并发、可取消、失败重试一次、显示进度与最近 5 条日志；删除同步默认关；冲突存 `.conflict-*` 且不同步）；Telegram 通知（>3900 字自动拆条、快捷键发当前笔记、「测试发送」调 `getMe` 显示 bot 名、60s 内事件合并）；vault 可一键 `git init` 并自动提交（commit 模板与防抖可配，状态栏短 SHA 可复制）。
- **稳健性**：首帧先画界面壳、vault 扫描放 `on_ready`；回前台检测外部修改并刷新；`config.json` 原子写；单实例锁；`app_dir/runenote.log`（1MB 滚动，日志与 toast 会脱敏 `api_key` / token）；panic 写日志并在下次启动提示。
- **自动更新**：启动时后台检查、sha256 校验、状态栏「重启更新」，About 里可切换/回滚已有版本。

> Demo 说明：这是演示性质的项目，不追求十全十美；能跑、能改、能自己换 AI/配置就行。不提供签名/公证；三端桌面入口与自启由 `scripts/install/` 生成（macOS `.app`、Windows VBS 启动器 + 快捷方式、Linux `.desktop` + systemd timer；默认 dry-run），不提供应用商店分发，见 `docs/INSTALL.md`。

## 5. 下载与运行

> **让 AI 接管 / 一键接入**：先读 [`ONBOARDING.md`](ONBOARDING.md)（环境、安装、`runenote setup`、`runenote doctor --json`、回滚与红线）。

从 [Releases](https://github.com/solider245/runenote/releases) 下载最新版本（`v0.2.0` 起）：

| 平台 | 文件 | 怎么跑 |
|---|---|---|
| Linux x64 | `runenote-<ver>-linux-x64` | `chmod +x runenote-* && ./runenote-<ver>-linux-x64` |
| macOS arm64 | `runenote-<ver>-macos-arm64` | `chmod +x runenote-* && ./runenote-<ver>-macos-arm64`；被 Gatekeeper 拦时右键打开，或 `xattr -d com.apple.quarantine runenote-*` |
| Windows x64 | `runenote-<ver>-windows-x64.exe` | 双击运行；SmartScreen 提示时「更多信息 → 仍要运行」 |

> **启动注意**：下载后先按上表给二进制 `chmod +x`（Linux/macOS）。本项目**不提供签名/公证或安装器**，macOS Gatekeeper / Windows SmartScreen 仍会提示，按上述方式放行即可。三端桌面入口与自启可由 `scripts/install/` 生成：macOS `.app` + LaunchAgent、Windows VBS 启动器 + 快捷方式 + AtLogOn 任务、Linux `.desktop` + systemd timer（脚本默认 dry-run，`--apply` 才写入；详见 `docs/INSTALL.md`）。首次启动会在 `~/Documents/RuneVault` 建 vault（含 `欢迎.md`、`使用说明.md`），已有 Obsidian vault 用 `--vault <目录>`；可先用 `runenote init [--vault <目录>] [--json]` 预先初始化（可选）。

- 首次启动会在 `~/Documents/RuneVault` 建 vault 和 `欢迎.md` / `使用说明.md`。也可以 `--vault <目录>` 指定现有 Obsidian vault。
- 便携版：把 exe 和 [scripts/portable/](scripts/portable/) 的启动脚本放同一目录，设置 `RUNENOTE_APP_DIR` 让配置跟着文件夹走；「重启更新」会写 `bin/current` 供启动器下次选择版本。
- 应用数据目录（`config.json` / `mcp.json` / `skills/` / `plugins/` / `plugin-data/` / `plugins.json` / `bin/` / `runenote.log`）：Linux `~/.config/runenote/` · macOS `~/Library/Application Support/RuneNote/` · Windows `%APPDATA%\RuneNote\`；可用 `RUNENOTE_APP_DIR` 覆盖。运行日志在 `runenote.log`（1MB 滚动，`api_key` / token 会打码）。
- 三端快捷入口与自启：`scripts/install/macos.sh`（`.app` + LaunchAgent）、`scripts/install/windows.ps1`（快捷方式 + 启动器 cmd + AtLogOn 任务）、`scripts/install/linux.sh`（`.desktop` + systemd user timer），默认 dry-run，不写 token、不改 OpenSSH；详见 `docs/INSTALL.md`。
- 同一个可执行文件还有 CLI 形态：`runenote --version` / `--help` / `--vault <目录>` / `runenote init [--vault <目录>] [--json]`，可选的 `runenote serve` 同步中心（无窗口 HTTP 服务，见 §9），以及 `runenote mcp-serve`（stdio MCP 服务，向 Alma / Codex / Claude Code / OpenCode 暴露 8 个只读/写入 agent 工具，默认 `--access observe` 只读，见 `docs/mcp-serve.md`）。

## 6. 五分钟上手

- **快捷键**：`⌘/Ctrl+K`（或 `⌘/Ctrl+P`）命令面板 · `⌘/Ctrl+O` 快速切换笔记 · `⌘/Ctrl+D` 每日笔记 · `⌘/Ctrl+T` 新建笔记 · `⌘/Ctrl+⇧+V` 从剪贴板新建笔记 · `⌘/Ctrl+F` 当前笔记内查找 · `⌘/Ctrl+E` 编辑/预览 · `⌘/Ctrl+S` 保存 · `⌘/Ctrl+W` 关闭标签 · `⌘/Ctrl+\` 专注模式（v0.2）· `⌘/Ctrl+,` 设置 · `Esc` 关闭弹窗。应用内还有「快捷键一览」弹窗，列出全部绑定（含 v0.2 的 Telegram 发送当前笔记）。
- **配 AI**：设置 → AI：Base URL（例如 `https://api.openai.com/v1` 或任意本地 OpenAI 兼容网关）、API Key、模型（可从 `/models` 下拉选）、Temperature、Max tokens（默认 4096）；点「测试连接」验证 `/models`。
- **加 MCP**：设置 → MCP，填命令/参数/env/`cwd`，或直接编辑 `mcp.json`，也可以粘贴一段 JSON 批量导入；「测试连接」看工具列表，「全部测试」一次跑完并显示耗时。
- **写 Skill**：设置 → Skills，或往 `skills/` 放 `my-skill.md` / `my-skill/SKILL.md`（也可以批量导入整个目录）；打开 enabled 后正文会拼进系统提示词，可先看 system prompt 预览。
- **同步（可选）**：设置 → 同步，填 S3 兼容 endpoint/bucket/key（本地 MinIO/R2/SeaweedFS 均可）；同步可取消，删除传播默认关闭。
- **通知（可选）**：设置 → 通知，填 Telegram bot token 与 chat id，用「测试发送」确认（会显示 bot 名）。
- **更新**：设置 → 关于 → 「检查更新」/「重启更新」；默认更新源是 GitHub Releases 的 `latest.json`。

## 7. 自定义：文件就是接口

| 文件 | 作用 |
|---|---|
| `config.json` | 所有应用设置（UI 里可改大部分） |
| `mcp.json` | MCP 服务器列表（`mcpServers`，未知字段会原样保留） |
| `skills/*.md`、`skills/<slug>/SKILL.md` | Skills；frontmatter `name` / `description` / `enabled`，正文是提示词 |
| `plugins/<id>/plugin.json` | 插件清单：类型（`recipe` / `publish` / `command`）、权限、命令、配置项 |
| `plugins.json`、`plugin-data/<id>/config.json` | 插件启停状态（`enabled` / `bindings`）；每个插件的配置覆盖 |
| vault 目录 | 普通 Markdown 文件，任意编辑器直接改 |

`config.json` 常用字段（其余见设置界面）：

```json
{
  "vault_path": "~/Documents/RuneVault",
  "theme": "system",
  "ai": {
    "base_url": "https://api.openai.com/v1",
    "api_key": "",
    "model": "gpt-4o-mini",
    "max_tokens": 4096
  },
  "update": {
    "enabled": true,
    "url": "https://github.com/solider245/runenote/releases/latest/download/latest.json"
  },
  "left_width": 260,
  "right_width": 320,
  "autosave": true
}
```

v0.2.0 新增的设置项（都能在设置界面里改，改完由应用写进 `config.json`；字段名以应用自己写出的文件为准）：

- AI：`ai.temperature`（#16）、`ai.max_tokens` 与 `include_usage`（用量显示，#22）。
- 编辑器：字号 / 行高（#10）；最近打开的笔记与标签会被记住（#14）。
- 每日笔记：模板里的 `{{time}}` / `{{weekday}}` 占位符（#11）。
- 同步：删除传播开关（默认关，#57）、并发与重试行为（#48/#52）、`prefix` 规范化（#53）。
- Telegram：事件合并窗口（60s，#64）与各类通知开关。
- Git：commit 模板（#66）与自动提交防抖（#69）。
- `config.json` 本身改为原子写（#87），损坏时不会把整份设置丢掉。

### 7.1 插件与 AI-first 配方

插件不改 vault 的格式：笔记仍是纯 Markdown；插件与插件配置在 app_dir，模板可放 `vault/templates/` 或插件目录（见 §5）。模板是带 frontmatter 的 Markdown，`kind`（9 种内置：`report` / `ledger` / `daily` / `decision` / `checklist` / `handoff` / `runbook` / `lesson` / `glossary`，未知或缺失按 `note`）决定骨架；同名模板按 `vault/templates/` > 插件 `templates/` > 内置 的顺序覆盖。插件就是 `app_dir/plugins/<id>/` 下的一个目录，`plugin.json` 声明类型（`recipe` / `publish` / `command`）、权限（`vault.read` / `vault.write` / `net` / `process`）、超时和配置项；`publish` / `command` 通过子进程 JSON stdio 运行（stdin 输入、stdout 最后一行是结果、stderr 是日志），用户配置存 `plugin-data/<id>/config.json`，启停状态存 `plugins.json`。AI 可以生成/安装插件并跑 `validate` / `test`，是否启用与权限由用户在设置 → 插件里确认（或 `runenote plugins enable`）。

```bash
# 从模板新建（--vault 可放子命令前后；也可用 RUNENOTE_VAULT 或默认 vault）
runenote template new report --title "竞品分析" --vault <vault>

# 安装参考插件后验证（app_dir 见 §5，例如 ~/.config/runenote；非默认目录先 export RUNENOTE_APP_DIR=...）
mkdir -p <app_dir>/plugins
cp -r examples/plugins/competitor-analysis <app_dir>/plugins/
runenote plugins validate competitor-analysis
runenote plugins test competitor-analysis --dry-run

# 发布类插件：先启用，再 dry-run
cp -r examples/plugins/edgeever-publish <app_dir>/plugins/
runenote plugins enable edgeever-publish
runenote publish edgeever-publish <vault 内笔记路径> --dry-run
```

`edgeever-publish` 是 Python 脚本（仅标准库，需要 `python3`）：dry-run 不联网也不需要 token；真实发布时 token 只从 `EDGEEVER_TOKEN` 或 `~/.config/alma/secrets/edgeever.env` 读取。更多内容见 `docs/recipes/`（竞品分析、变更台账、故障复盘）、`examples/plugins/`（参考插件）和 `docs/PLUGIN-FRAMEWORK-PLAN-2026-12-19.md`（协议与路线图）。v1 只做 `recipe` / `publish` / `command`：不做 WASM/dylib、自定义 UI 面板、后台 hook 或插件市场；设置页插件卡片的配置输入框可直接编辑并保存到 `plugin-data/<id>/config.json`。

## 8. 自动更新怎么工作

- 启动时在后台请求 `update.url`（默认 GitHub Releases 的 `latest.json`），按平台选 asset，下载到 `<app_dir>/bin/runenote-<version>` 并校验 sha256。
- 状态栏出现「重启更新 <版本>」；点击后保存标签、写 `bin/current` / `bin/previous`、拉起新二进制并退出旧进程（不覆盖运行中的文件，Windows 也没有文件锁问题）。
- 设置 → 关于 里列出 `bin/` 里已下载的版本，可一键「切换并重启」回滚；`bin/previous` 始终保留上一版（例如从 0.1.2 更新到 0.2.0 后可直接切回），`bin/ignored` 记录被跳过的版本。
- 想走自建源：把同格式的 `latest.json` 和资产放到任意 HTTPS 静态站（R2 / 对象存储 / 自己的服务器），改 `update.url` 即可。manifest 长这样：

```json
{
  "releases": [{
    "version": "0.2.0",
    "notes": "what changed",
    "assets": {
      "linux-x64":   { "url": "https://…/runenote-0.2.0-linux-x64",   "sha256": "…" },
      "macos-arm64": { "url": "https://…/runenote-0.2.0-macos-arm64", "sha256": "…" },
      "windows-x64": { "url": "https://…/runenote-0.2.0-windows-x64.exe", "sha256": "…" }
    }
  }]
}
```

## 9. `runenote serve` 同步中心（可选）

同一个二进制里的无窗口 HTTP 服务（`runenote serve`），给不想把 vault 同步到对象存储的人用：

- 启动：`runenote serve --bind 127.0.0.1:8787 --data <dir> --token <token>`（token 也可用 `RUNENOTE_HUB_TOKEN`；`/health` 开放，其余 Bearer 鉴权）。
- 服务端只做三件事：vault 文件、权威 `seq` 变更日志、`.runenote/history/<seq>/` 快照；`GET /events?since=seq` 提供 SSE 实时通知。
- 客户端在 设置 → 同步 填 Hub URL / Hub Token（`sync.hub_url` 非空即走 Hub，`RUNENOTE_HUB_TOKEN` 可覆盖），按 `since=<seq>` 拉差异、sha 比较推送本地修改。
- 冲突仍然生成 `*.conflict-*` 本地副本并排除同步；删除传播默认保守（`sync.hub_delete` 默认关）。
- 复用现有同步的进度 / 取消 / 重试 / 最近 5 条日志；不做网页端、多账号或用户体系。

> 协议、数据格式与扩展点见 `docs/serve-hub.md`。附件/图片的远程模式（R2/S3 同路径镜像、外链 publish/导出）预留见 `docs/ASSETS-REMOTE.md`；Hub 默认只同步 `.md`（旧客户端兼容），新客户端带 `include_assets=1` 同时同步 `assets/` 图片附件；详见 `docs/serve-hub.md`。

## 10. 已知限制 / 非目标

- 未签名/未公证，Gatekeeper/SmartScreen 仍需手动放行；不提供签名/公证或应用商店分发。三端桌面入口与自启由 `scripts/install/` 生成（macOS `.app`、Windows VBS 启动器 + 快捷方式、Linux `.desktop` + systemd timer；默认 dry-run，`--apply` 才写入），见 `docs/INSTALL.md`。
- 没有移动端、图谱、Canvas、多人协作、多 vault 窗口、PDF 嵌入。图片已支持：粘贴保存到 `vault/assets/`（≤8 MiB、png/jpg/jpeg/gif/webp）、插入标准相对 Markdown、本地预览；附件可走 Hub/S3 同步，R2/S3 同路径镜像与外链模式预留，见 `docs/ASSETS-REMOTE.md`。
- 插件 v1 只支持 `recipe` / `publish` / `command` 子进程：不做 WASM/dylib、自定义 UI 面板、后台 hook 或插件市场；权限只是声明与展示，不是 OS 沙箱；设置页可编辑插件配置并保存到 `plugin-data/<id>/config.json`。
- MCP 只管理/测试连接，尚不执行工具。AI 已支持将面板回复追加到当前笔记（用户触发、写回后标 dirty 并保存）及选区「问 AI」/插入旁注块；不做未经用户确认的文件写入、不做云端 AI 协作。
- 命令行：新增 `runenote check-note`（按 frontmatter `kind` 输出提示，只提示不阻止；`--json` / `--all`；缺失文件或参数错误返回非 0，正常返回 0，详见 `docs/PLAN-v0.3.2-stabilize-2026-12-20.md` L6）。插件 recipe（模板 + 提示词，零代码可改）参考 `examples/plugins/competitor-analysis` 与 `docs/recipes/competitor-analysis.md`；插件框架见 `docs/PLUGIN-FRAMEWORK-PLAN-2026-12-19.md`。
- 同步不是双向真源：删除传播默认关闭（可在设置里打开）；冲突生成 `.conflict-*` 副本（本地保留，不同步）。
- 无 i18n（界面中文）；大 vault 性能未做基准测试（v0.2 补了正文缓存、搜索上限与防抖，仍无基准）；设置里没有侧栏拖拽（宽度改 `config.json`）。
- Rune 仍在快速迭代：升级 Rune rev 可能需要改 API 调用。

## 11. 开发

```bash
cargo check --bin runenote
cargo test --bin runenote       # 1131 passed（+11 个 #[ignore] 真网/性能烟测）；已装 just 可用 `just test`
cargo clippy --bin runenote     # 只记录 warning 数（0.2.x 基线 47），CI 不卡
./scripts/run-acceptance.sh     # mock 服务器 + 测试 + 15 个场景截图 + 密钥扫描
./scripts/gen_third_party_licenses.sh   # 由 cargo metadata 重生成 THIRD_PARTY_LICENSES.md
cargo run -- --vault fixtures/vault
```

- 工具链：`rust-toolchain.toml` 钉 `1.99.1`；Rune / Rune Kit 钉在 `Cargo.toml` 的同一个 rev。
- 目录：`src/state.rs`（状态/配置/命令）、`src/app.rs`（场景与 poll 循环）、`src/vault.rs`（Markdown/文件）、`src/view/*`（界面）、`src/ai.rs`、`src/mcp.rs`、`src/skills.rs`、`src/plugins.rs`（插件宿主）、`src/templates.rs`（模板/kind）、`src/sync.rs`、`src/update.rs`（便携更新）。
- CI（`.github/workflows/ci.yml`）：`cargo check` + `cargo test` + `THIRD_PARTY_LICENSES.md` 校验；`clippy` job 只记录 warning 数（`continue-on-error`）；`windows` job 在 windows-latest 上 x64 build/check。
- 格式：`rustfmt.toml` + `.editorconfig`；`cargo fmt --check` 暂不作为门禁（v0.1 代码早于该配置）。
- 依赖清单：`THIRD_PARTY_LICENSES.md`（169 个第三方 crate，`--check` 可在 CI 里做漂移检查）。
- 发布：改 `Cargo.toml` 的 version → 推 tag `vX.Y.Z`（或手动触发 `release` workflow）→ 自动构建 linux-x64 / macos-arm64 / windows-x64 + `checksums.txt` + `latest.json` 并创建 GitHub Release。`scripts/pack_release.py`、`scripts/sync_r2.sh` 可本地打包/镜像。
- 历史：`BRIEF.md` / `REPORT.md` 是 v0.1 一次性开发时的原始需求与交付记录；最新变更看 `CHANGELOG.md`。

## License

[MIT](LICENSE)。Rune 框架为 MIT；RuneNote 与 Rune 官方无关，是社区 demo。

第三方依赖的许可证清单见 [THIRD_PARTY_LICENSES.md](THIRD_PARTY_LICENSES.md)（`scripts/gen_third_party_licenses.sh` 由 `cargo metadata` 生成，0.2.0 起由 CI 校验是否过期）。
