# RuneNote 产品对比与定位

> 对比口径：以 `README.md` §2「竞品分析与优劣（带数字）」的 **2026-12-18 抓取** 为基线（GitHub API ★/fork，发行包示例体积）；数字会随时间变化，**本文不抓、也不编造最新 star/版本**，所有带数字的单元格均标明「2026-12-18 README 基线」。Notion AI / Mem 为云端 AI 笔记，README 中无对应公开仓库数字，下表仅作定性说明。

## 1. 分维度对比表（基线 2026-12-18）

| 维度 | RuneNote（本仓库） | Obsidian | Logseq | Joplin | SiYuan | AFFiNE | Notion AI / Mem |
|---|---|---|---|---|---|---|---|
| 技术栈 / 许可 | Rust + Rune 原生 · MIT | 闭源 · Electron · 闭源免费 | Clojure · Electron · AGPL-3.0 | TypeScript · Electron · 开源（混合） | TypeScript · Electron · AGPL-3.0 | TypeScript · Electron · 自定义开源 | 云服务（Notion AI / Mem） |
| GitHub ★ / Fork（2026-12-18）| 0 / 0（刚公开的 demo） | 24,278 / 8,074 | 45,933 / 2,913 | 57,683 / 6,559 | 47,746 / 3,166 | 83,069 / 6,120 | — |
| 发行包示例体积 | 52.1–67.6 MB（裸二进制） | — | 173.1 MB（macOS arm64 dmg） | 197.8 MB（AppImage） | 275.6 MB（AppImage） | 183.0 MB（AppImage） | 云/Web + 桌面客户端 |
| 本地纯 Markdown / 数据可带走 | ✅ 纯 `.md` + `assets/` 普通文件 | ✅ | ✅（`.md` + edn） | ✅（JEX / 可导出 md） | ⚠️ 自有格式为主，可导出 | ⚠️ 可导出，非纯 md 为主 | ❌ 云端数据，仅有限导出 |
| AI 原生 | ✅ 内置 AI 面板 + SSE 流式；任意 OpenAI 兼容网关 | ➖ 社区插件 | ➖ 社区插件 | ➖ 社区插件 | ✅ 内置 AI | ✅ 云 AI | ✅ 原生 AI（云端） |
| MCP | ✅ 管理 + 连通测试（stdio JSON-RPC） | ➖ | ➖ | ➖ | ➖ | ➖ | ❌ |
| Skills / 提示词管理 | ✅ `skills/*.md`，拼进系统提示词 | ➖ | ➖ | ➖ | ➖ | ➖ | ❌ |
| 插件 / 扩展模型 | ⚠️ 本地插件框架 v1（recipe/publish/command，无市场） | ✅ 11,844 插件 / 1,112 主题 | ✅ 插件市场 | ✅ 插件市场 | ✅ 插件市场 | ✅ 插件市场 | ❌ 闭源，集成有限 |
| 同步 / 自托管 | ✅ S3 兼容双向同步；`runenote serve` 可自托管 Hub；R2/S3 仅做镜像，不改 Markdown 链接 | ⚠️ Obsidian Sync 付费 / 第三方方案 | ✅ 第三方云 / 自托管方案 | ✅ 多云端 + WebDAV | ✅ 端到端加密 + 第三方/S3 | ⚠️ AFFiNE Cloud / 自托管 | ❌ 厂商云端 |
| 体积 / 运行时 | 单可执行文件，无 Electron / Node / Chromium 常驻 | Electron 桌面客户端 | Electron | Electron | Electron | Electron / Web | Electron / Web |
| 平台 / 移动端 | Linux / macOS / Windows；❌ 无移动端 | ✅ 全平台 + 移动端 | ✅ 全平台 + 移动端 | ✅ 全平台 + 移动端 | ✅ 全平台 + 移动端 | ✅ Web / 桌面 / 移动（beta） | ✅ 云 + 移动端 |
| 生态成熟度 | demo 级，社区从 0，插件刚起步 | 成熟 | 成熟 | 成熟 | 成熟（中文社区强） | 成长中 | 商业云成熟 |
| 适合场景 | 个人本地优先笔记、AI 写作助手、MCP/Skills 技术笔记、自托管 Hub、Rune 应用模板 | 个人知识库、插件丰富 | 大纲/双向链接、隐私优先 | 跨平台同步、开源印象笔记替代 | 知识库、块级引用、中文社区 | 文档 + 白板 + 数据库一体化 | 云协作笔记、AI 工作流 |

## 2. RuneNote 的定位

RuneNote 是基于 [Rune](https://github.com/anomalyco/rune)（Rust 原生跨平台 UI 框架）的**本地优先 Markdown 笔记 demo/工具**，同时也是 Rune 框架的示例应用。核心主张（与 `docs/PLAN-v0.3.2-stabilize-2026-12-20.md` 三面红旗一致）：

- **轻**：52.1–67.6 MB 单可执行文件（2026-12-18 README 基线），无 Chromium/Node 常驻，三端同一份代码，便携式自动更新；macOS `.app`、Windows VBS 启动器 + 快捷方式、Linux `.desktop` + systemd timer 由 `scripts/install/` 生成（默认 dry-run，`--apply` 才写入，见 `docs/INSTALL.md`）。
- **真源**：vault 是纯 `.md`，图片/附件是 `vault/assets/` 下的普通文件，引用是标准相对 Markdown 路径；无 SQLite、无私有格式、无自动改写链接，数据随时可带走（`docs/ASSETS-REMOTE.md`）。
- **原生 AI / MCP / Skills**：内置 AI 面板（OpenAI 兼容 SSE，接任意本地/云端网关）、MCP 服务器管理与连通测试、`skills/*.md` 提示词目录；AI 支持将面板回复写回当前笔记，以及编辑器选区「问 AI」/插入旁注块。
- **可自托管 Hub**：`runenote serve` 单 token HTTP+SSE 同步中心，可部署在内网/NAS（`docs/SYNC-DEPLOY.md`、`docs/serve-hub.md`）；附件同步走 `assets/**` 白名单，`include_assets=1` 才让旧客户端感知附件（`docs/ASSETS-REMOTE.md`）。
- **插件 recipe**：`recipe` / `publish` / `command` 三类 v1 插件，配置与状态在 `app_dir`，不改 vault 格式；参考 `examples/plugins/competitor-analysis` 与 `docs/recipes/competitor-analysis.md`。

## 3. 不竞争点（有意放弃）

RuneNote **不靠功能体积赢**，以下竞赛有意不参与：

- 不与 Obsidian 比插件市场（11,844 插件 / 1,112 主题，2026-12-18 基线）与移动端；
- 不与 Joplin / SiYuan / AFFiNE 比发行包体积（150–275 MB 级 Electron/Flutter 客户端，2026-12-18 基线）与跨平台完整度；
- 不与 SiYuan 比块级引用、可视化数据库、图谱/Canvas；
- 不与 Notion AI / Mem 比云端 AI 协作与多端实时同步；
- 不做多人协作、多 vault 窗口、块级引用、PDF 嵌入、插件市场、WASM/dylib 插件、自定义 UI 面板、后台 hook。

## 4. 结论

**RuneNote 不靠功能体积赢，靠「轻 + 真源 + 原生 AI/MCP/Skills + 可自托管 Hub + 插件 recipe」。**

- 要一个能随身带走、不被厂商锁定的纯 Markdown vault → RuneNote（或 Obsidian / Logseq / Joplin）；
- 要成熟插件市场、移动端、图谱、Canvas → Obsidian / Logseq / Joplin / SiYuan / AFFiNE；
- 要云端 AI 协作、零运维多端同步 → Notion AI / Mem；
- 要轻量单文件、接任意 AI 网关、自托管 Hub、用 recipe 把竞品分析/变更台账等固化成提示词模板 → RuneNote。

> 数字基线：`README.md` §2，2026-12-18 抓取；★/fork/包体会随时间变化，最新数字以各项目仓库及发行页为准，本文不维护实时数字，亦不承诺任何竞品的现状。
