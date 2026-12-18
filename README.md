# RuneNote · 符文笔记

> 用 [Rune](https://github.com/anomalyco/rune)（Rust 原生 UI 框架）写的本地优先 Markdown 笔记 demo：
> Obsidian 兼容 vault + AI 面板 + MCP + Skills + S3 同步 + 可执行文件级自动更新。

`Rust 1.99.1` · `Rune @ 6751b5f` · `MIT` · Linux / macOS / Windows

| 主页 | AI 面板 | MCP 管理 |
|---|---|---|
| ![主页](out/01-home.png) | ![AI](out/05-ai.png) | ![MCP](out/06-mcp.png) |

---

## 1. 这是 Rune 的演示仓库

RuneNote 首先是 **[Rune](https://github.com/anomalyco/rune) 的演示应用**，不是 Rune 官方项目。

- Rune（`anomalyco/rune`）：Rust 原生跨平台 UI 框架，`MIT`，2026-10-22 建仓；截至 2026-12-18 约 **11,888 ★ / 539 fork**；本项目钉在 `rev 6751b5f`（见 `Cargo.toml` / `rust-toolchain.toml`）。
- RuneNote 用它实现了一个完整可用的桌面应用：三栏布局、标签页、Markdown 编辑/预览、命令面板、设置弹窗、主题切换、SSE 流式对话、JSON-RPC stdio 进程管理、系统文件对话框、headless 截图场景（debug）。
- 形态上的卖点：**纯 Rust 单可执行文件**，没有 Electron / WebView / Node 运行时；三个平台是同一份代码；release 体积 52–68 MB。
- 定位：**demo / 示例仓**。代码量约 **9,355 行 Rust / 25 个源文件**，**106 个测试**（另有 3 个 `#[ignore]` 真网烟测），用来展示 Rune 能做什么、以及可以怎么快速 fork 改造成自己的应用。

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
| 插件生态 | ❌（无插件系统） | **11,844 插件 / 1,112 主题** | 有插件市场 | 有插件市场 | 有插件市场 | 有插件市场 |
| 移动端 | ❌ | ✅ | ✅ | ✅ | ✅ | ✅ |
| 自动更新 | ✅ 便携文件 + 版本指针 | ✅ | ✅ | ✅ | ✅ | ✅ |

**RuneNote 的优势**

- **轻**：52–68 MB 单文件 vs Electron 系 150–305 MB 安装包；无 Chromium/Node 常驻。
- **本地优先 + 可接自己的 AI**：纯 `.md`；AI 走任意 OpenAI 兼容网关（本地/云端都行），不绑定厂商；无遥测。
- **AI 工作流原生**：内置 AI 面板、MCP 服务器管理/测试、Skills 目录（`SKILL.md` 两种布局都吃）。
- **代码小、好改**：MIT、一个 crate、9k 行；`AGENTS.md` + 106 测试 + headless 截图 + 三平台 release CI；自动更新零安装器。
- **Rune 示例价值**：可作为 Rune 应用模板，展示 Rune + Rune Kit 在真实桌面应用里的用法。

**RuneNote 的劣势**

- **demo 级**：无插件系统、无移动端、无图谱/Canvas、无多人协作、无块级引用/数据库。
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

1) 先跑 `RUSTUP_TOOLCHAIN=1.99.1 cargo test --bin runenote` 确认测试全绿（当前 106 个）。
2) Rune 版本固定在 Cargo.toml / rust-toolchain.toml，不要随意升级依赖。
3) 从 README「已知限制」或 CHANGELOG 里挑一个最小、可验证的改进：
   写代码 → 补测试 → 更新 CHANGELOG → 跑 cargo check（0 warning）和测试 → 提交一个清楚的小 commit。
4) 保持项目约束：#![deny(unsafe_code)]、单 crate、不引入 Electron/Node、不提交密钥/个人配置。
5) 最后按「做了什么 / 怎么验证 / 遗留什么」三行向我汇报。

发布：改 Cargo.toml 的 version → 推送 tag `vX.Y.Z`（或在 Actions 手动跑 release workflow），
流水线会自动构建三平台二进制 + checksums.txt + latest.json。先用 `cargo run -- --vault fixtures/vault`
或 `cargo test` 本地验，别直接烧发布。
```

其它可用的「一键」入口：

- 直接给 agent 一句话：`claude "读 AGENTS.md 并接管：先跑测试，然后从 README 已知限制里挑一个最小改进，补测试、更新 CHANGELOG、提交"`
- 开发机要求：Rust `1.99.1`（`rust-toolchain.toml` 钉死）；Python 3 只在 mock 测试/打包脚本里可选使用。

---

## 4. 这是什么

一个本地优先的 Markdown 笔记桌面应用：

- **编辑器 / 预览**：Markdown 编辑、预览、自动保存（2 秒防抖）、多标签、文件树、每日笔记。
- **AI 面板**：OpenAI 兼容 `/chat/completions`，SSE 流式；可附加当前笔记；启用的 Skill 会拼进系统提示词；AI 不写文件。
- **MCP 管理器**：管理 `mcp.json`（增删改），「测试连接」会拉起 stdio server 做 `initialize` + `tools/list`，失败时显示 stderr 尾 5 行。
- **Skills**：`skills/*.md` 或 `skills/<slug>/SKILL.md`，支持 `>`/`|` 多行 description。
- **同步 / 通知 / Git**：S3 兼容双向同步（SigV4 自实现，不传删除，冲突存 `.conflict-*` 且不同步）；Telegram 通知；vault 是 git 仓库时自动提交。
- **自动更新**：启动时后台检查、sha256 校验、状态栏「重启更新」，About 里可切换/回滚已有版本。

> Demo 说明：这是演示性质的项目，不追求十全十美；能跑、能改、能自己换 AI/配置就行。不提供签名、公证或安装器。

## 5. 下载与运行

从 [Releases](https://github.com/solider245/runenote/releases) 下载最新版本（`v0.1.2` 起）：

| 平台 | 文件 | 怎么跑 |
|---|---|---|
| Linux x64 | `runenote-<ver>-linux-x64` | `chmod +x runenote-* && ./runenote-<ver>-linux-x64` |
| macOS arm64 | `runenote-<ver>-macos-arm64` | `chmod +x runenote-* && ./runenote-<ver>-macos-arm64`；被 Gatekeeper 拦时右键打开，或 `xattr -d com.apple.quarantine runenote-*` |
| Windows x64 | `runenote-<ver>-windows-x64.exe` | 双击运行；SmartScreen 提示时「更多信息 → 仍要运行」 |

- 首次启动会在 `~/Documents/RuneVault` 建 vault 和 `欢迎.md` / `使用说明.md`。也可以 `--vault <目录>` 指定现有 Obsidian vault。
- 便携版：把 exe 和 [scripts/portable/](scripts/portable/) 的启动脚本放同一目录，设置 `RUNENOTE_APP_DIR` 让配置跟着文件夹走；「重启更新」会写 `bin/current` 供启动器下次选择版本。
- 应用数据目录（`config.json` / `mcp.json` / `skills/` / `bin/`）：Linux `~/.config/runenote/` · macOS `~/Library/Application Support/RuneNote/` · Windows `%APPDATA%\RuneNote\`；可用 `RUNENOTE_APP_DIR` 覆盖。

## 6. 五分钟上手

- **快捷键**：`⌘/Ctrl+K` 命令面板 · `⌘/Ctrl+O` 快速切换 · `⌘/Ctrl+D` 每日笔记 · `⌘/Ctrl+E` 编辑/预览 · `⌘/Ctrl+S` 保存 · `⌘/Ctrl+,` 设置
- **配 AI**：设置 → AI：Base URL（例如 `https://api.openai.com/v1` 或任意本地 OpenAI 兼容网关）、API Key、模型、Max tokens（默认 4096）；点「测试连接」验证 `/models`。
- **加 MCP**：设置 → MCP，填命令/参数/env，或直接编辑 `mcp.json`；点「测试连接」看工具列表。
- **写 Skill**：设置 → Skills，或往 `skills/` 放 `my-skill.md` / `my-skill/SKILL.md`；打开 enabled 后正文会拼进系统提示词。
- **同步（可选）**：设置 → 同步，填 S3 兼容 endpoint/bucket/key（本地 MinIO/R2/SeaweedFS 均可）。
- **更新**：设置 → 关于 → 「检查更新」/「重启更新」；默认更新源是 GitHub Releases 的 `latest.json`。

## 7. 自定义：文件就是接口

| 文件 | 作用 |
|---|---|
| `config.json` | 所有应用设置（UI 里可改大部分） |
| `mcp.json` | MCP 服务器列表（`mcpServers`，未知字段会原样保留） |
| `skills/*.md`、`skills/<slug>/SKILL.md` | Skills；frontmatter `name` / `description` / `enabled`，正文是提示词 |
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

## 8. 自动更新怎么工作

- 启动时在后台请求 `update.url`（默认 GitHub Releases 的 `latest.json`），按平台选 asset，下载到 `<app_dir>/bin/runenote-<version>` 并校验 sha256。
- 状态栏出现「重启更新 <版本>」；点击后保存标签、写 `bin/current` / `bin/previous`、拉起新二进制并退出旧进程（不覆盖运行中的文件，Windows 也没有文件锁问题）。
- 设置 → 关于 里列出 `bin/` 里已下载的版本，可一键「切换并重启」回滚。
- 想走自建源：把同格式的 `latest.json` 和资产放到任意 HTTPS 静态站（R2 / 对象存储 / 自己的服务器），改 `update.url` 即可。manifest 长这样：

```json
{
  "releases": [{
    "version": "0.1.2",
    "notes": "what changed",
    "assets": {
      "linux-x64":   { "url": "https://…/runenote-0.1.2-linux-x64",   "sha256": "…" },
      "macos-arm64": { "url": "https://…/runenote-0.1.2-macos-arm64", "sha256": "…" },
      "windows-x64": { "url": "https://…/runenote-0.1.2-windows-x64.exe", "sha256": "…" }
    }
  }]
}
```

## 9. 已知限制 / 非目标

- 未签名/未公证、无安装器、无 `.app` 壳、无自动应用商店分发。
- 没有移动端、图谱、Canvas、插件系统、多人协作、多 vault 窗口、图片/PDF 嵌入。
- MCP 只管理/测试连接，尚不执行工具；AI 不修改文件；AI 不做选区级操作。
- 同步不是双向真源：不传播删除；冲突生成 `.conflict-*` 副本（本地保留，不同步）。
- 无 i18n（界面中文）；大 vault 性能未做基准测试；设置里没有侧栏拖拽（宽度改 `config.json`）。
- Rune 仍在快速迭代：升级 Rune rev 可能需要改 API 调用。

## 10. 开发

```bash
cargo check --bin runenote
cargo test --bin runenote       # 106 tests（+3 个 #[ignore] 真网烟测）
./scripts/run-acceptance.sh     # mock 服务器 + 测试 + 11 张 headless 截图 + 密钥扫描
cargo run -- --vault fixtures/vault
```

- 工具链：`rust-toolchain.toml` 钉 `1.99.1`；Rune / Rune Kit 钉在 `Cargo.toml` 的同一个 rev。
- 目录：`src/state.rs`（状态/配置/命令）、`src/app.rs`（场景与 poll 循环）、`src/vault.rs`（Markdown/文件）、`src/view/*`（界面）、`src/ai.rs`、`src/mcp.rs`、`src/skills.rs`、`src/sync.rs`、`src/update.rs`（便携更新）。
- 发布：改 `Cargo.toml` 的 version → 推 tag `vX.Y.Z`（或手动触发 `release` workflow）→ 自动构建 linux-x64 / macos-arm64 / windows-x64 + `checksums.txt` + `latest.json` 并创建 GitHub Release。`scripts/pack_release.py`、`scripts/sync_r2.sh` 可本地打包/镜像。
- 历史：`BRIEF.md` / `REPORT.md` 是 v0.1 一次性开发时的原始需求与交付记录；最新变更看 `CHANGELOG.md`。

## License

[MIT](LICENSE)。Rune 框架为 MIT；RuneNote 与 Rune 官方无关，是社区 demo。
