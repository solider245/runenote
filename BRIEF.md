# RuneNote — Obsidian 风格笔记 + AI / MCP / Skill 管理器

**一次性开发文稿（给 mac 上的 agent，一口气开发 + 自测 + 自验收）**

日期：2026-12-18 · 框架：Rune（anomalyco/rune） · 目标机器：macmini（macOS 15.6, arm64）

---

## 0. 给执行者（先读）

- 你在一台 mac 上用 **Rune** 从零写一个桌面 app，名字 `RuneNote`。自己写、自己测（headless 截图 + `cargo test`）、自己按 §7 的验收清单逐条打勾。**不要停下来问人**，遇到 Rune API 和本文档不一致，以 Rune 仓库的 rustdoc / `examples/` 为准（本文档只是依据文档写的）。
- 工作目录：`~/AlmaProjects/runenote`（不存在就建）。
- 最终交付：可编译可运行的 app + `REPORT.md` + `out/*.png` 验收截图（清单见 §7）。
- 有不明确的细节：选简单的那条路，写进 `REPORT.md` 的「已知取舍」。**不要过度设计**（§1 非目标里列的东西一律不做）。

---

## 1. 目标 / 非目标

### 要做到（v0.1）
1. **Obsidian 的壳和手感**：左侧 ribbon + 文件树、顶部标签页、中间 Markdown 编辑/预览、右侧面板（AI / 大纲 / 反链）、底部状态栏、命令面板、设置弹窗、浅/深主题。
2. **兼容 Obsidian vault**：打开任意普通文件夹；纯 `.md`；YAML frontmatter 原样保留；`[[wikilink]]` 原样保留并能点击跳转；**不读写 `.obsidian/`**；app 自己的配置放 app 数据目录。
3. **AI**：右侧对话面板，OpenAI 兼容接口，SSE 流式；可把当前笔记 / 选中文本发给模型；3 个固定动作（改写 / 摘要 / 翻译）。**AI 不写文件**。
4. **MCP 管理**：`mcp.json` 增删改 server（name / command / args / env），「测试连接」走 stdio JSON-RPC `initialize` + `tools/list`，显示状态和工具列表；「会话启用」开关只读不执行工具。
5. **Skill 管理**：markdown + frontmatter 的 skill 文件，列表 / 新建 / 编辑 / 删除 / 启停；**启用的 skill 正文拼进 AI 对话的 system prompt**（这是最小「挂到对话」）。
6. **S3 同步（R2 / S3 / MinIO 都行）**：设置里配 endpoint / region / bucket / prefix / access key / secret key；「测试连接」（ListObjectsV2）和「立即同步」；**双向同步 `.md`**（上传新/改、下载新/改、内容相同跳过、冲突留两份 `name.conflict-<时间戳>.md`）；**v0.1 不传播删除**；同步摘要进 toast + 状态栏。用 S3 SigV4 直接签（PUT / GET / ListObjectsV2 三个操作，`ureq` 就够，不必引 aws-sdk）。
7. **Telegram 通知**：设置里配 bot token + chat id；「测试发送」；事件开关：同步完成/失败、AI 出错（默认只开同步相关）；命令面板加「把当前笔记发到 TG」（`sendMessage`，超 3900 字截断并注明）。
8. **Git 自动提交（可选开关）**：如果 vault 是 git 仓库，保存后防抖 2 秒执行 `git add -A && git commit -m "runenote: <笔记名> <时间>"`；状态栏显示上次 commit；不是 git 仓库时开关置灰并提示。
9. **每日笔记 + 快速切换**：`⌘D` 打开/新建 `daily/YYYY-MM-DD.md`（有 `templates/daily.md` 就套模板）；`⌘O` 模糊搜索全部笔记标题跳转（和 `⌘K` 命令面板分开）。
10. **安全与省心**：删除走 vault 内 `.trash/`（还原原相对路径，不永久删）；编辑停止 2 秒自动保存（dirty 才写）；切 tab / 关窗也先落盘。
11. **全文搜索**：左侧搜索框输入后除了文件名，还可切到「正文」模式（对当前 vault 的 `.md` 做子串匹配，显示命中的行号和片段，点击跳转）。

### 非目标（v0.1 一律不做）
图谱、Canvas、插件系统、移动端、多 vault 同时打开、图片/PDF 嵌入、Vim 模式、MCP 工具真正执行、AI 自动改文件、i18n、自动更新、代码签名、**同步的自动合并 / 删除传播 / 端到端加密 / 定时后台同步**（只在启动时和手动点的时候同步）。
vault 文件变化不写 watcher：只在切 tab / 切回窗口 / 手动刷新时重扫。

---

## 2. 环境与启动

macmini 现状：`rustc 1.89.0`，没有 `rune` CLI，磁盘 34G 空闲。Rune 的 `rust-toolchain.toml` 要 **1.99.1**。

```bash
# 1) 工具链
rustup toolchain install 1.99.1
# （项目里的 rust-toolchain.toml 会自动选它；不用改 default）

# 2) Rune CLI（用 upstream dev 最新 rev）
cargo install --git https://github.com/anomalyco/rune --branch dev rune-cli
# 装不上（编译太久/网络）就跳过，直接用 cargo 也一样：
#   cargo run -- --snap out/x.png ...

# 3) 脚手架
cd ~/AlmaProjects
rune new runenote
cd runenote
rune check
cargo run              # 确认窗口能起来
rune bundle            # 最后打包用（可选）

# 4) headless 截图（不需要显示器）
cargo run -- --snap out/home.png --size 1440x900 --scene home
cargo run -- --tree out/home.json --scene home
```

- 依赖写进 `Cargo.toml`：`rune`（脚手架已 pin）、`rune-kit`、`rune-theme-opencode`（可选，用来拿 `Kit`；也可用 `Kit::from_palette` 自定义）、`serde`、`serde_json`、`ureq`（阻塞 HTTP，后台线程里跑流式读；若 Rune 自带 http 够用就优先用，参考 `examples/fetch`）、`sha2` + `hmac`（S3 SigV4 与 content sha256；不想引 crate 自己写也行，但别引入 aws-sdk）。
- **API 提示**（以 rustdoc 为准）：
  - 视图：`fn view(s: &State, cx: &mut Cx<State>) -> El`；状态就是普通 Rust struct，不用 signals/entity。
  - 交互：`.on_press(|s: &mut State| ...)`；需要后台结果时 `rune::task::spawn` + 回调更新状态（看 `examples/fetch`）。
  - 组件：`rune-kit` 的 `Sidebar` / `SplitView` / `TabStrip` / `Toolbar` / `TextArea` / `Select` / `Dialog` / `Menu` / `Toast` / `Combobox` / `Markdown`（`markdown` feature）/ `SidebarRow`。overlay 类 `.build(&k, &mut layer)` 并 `rune_kit::root(body, layer)`。
  - 多行编辑器必须 `.return_inserts_newline(true)`（否则回车是提交）。
  - `main` 第一行 `rune::prewarm_gpu()`（macOS）。
  - 块 IO 不许放 `view` 里。
  - 主题用 `Kit::from_palette(PaletteSeed { bg, fg, accent })`，把 Obsidian 的色值喂进去（见 §4 配色）。

---

## 3. 数据模型 & 存储

```rust
struct AppState {
    vault: Option<Vault>,          // root PathBuf, notes: Vec<NoteMeta>, expanded_dirs
    tabs: Vec<Tab>,                // { id, note_path, draft: String, dirty: bool, mode: Edit|Preview }
    active_tab: Option<usize>,
    left_width: f32, right_width: f32,
    right_tab: RightTab,           // Ai | Outline | Backlinks
    palette_open: bool, settings_open: bool, view: View, // View = Notes | Mcp | Skills
    ai: AiState,                   // base_url, api_key, model, messages, streaming, include_note
    mcp: Vec<McpServer>,           // 从 mcp.json 读
    skills: Vec<Skill>,            // 从 skills 目录扫
    theme: Theme,                  // System | Light | Dark
    sync: SyncState,               // 配置 + 运行中/结果（↑上传 ↓下载 =跳过 ~冲突 错误）
    notify: NotifyState,           // tg 配置 + 最近发送结果
    git: GitState,                 // 是否 git 仓库 / 自动提交开关 / 上次 commit
    search: SearchState,           // 查询串 + 文件名/正文模式 + 结果
    toast: Option<String>,
}
```

**app 数据目录** `~/Library/Application Support/RuneNote/`（允许用环境变量 `RUNENOTE_APP_DIR` 覆盖，方便测试/截图）：
- `config.json` — `{ vault_path, theme, ai: { base_url, api_key, model }, window: {w,h}, sync: { enabled, endpoint, region, bucket, prefix, access_key, secret_key }, notify: { enabled, bot_token, chat_id, on_sync, on_ai_error }, git: { auto_commit }, autosave: true }`
- `mcp.json` — `{ "mcpServers": { "<name>": { "command": "...", "args": ["..."], "env": {"K":"V"} } } }`（和 Claude/Codex 的格式一致）
- `skills/*.md` — frontmatter `name` / `description`，正文是 skill 内容
- `sync-state.json` — `{ last_sync: ts, files: { "<relpath>": { "<sha256>", last_synced_mtime } } }`（同步清单，只记 `.md`）
- 默认 vault：`~/Documents/RuneVault/`（不存在就建，并写一篇 `欢迎.md`，里面放一个 `[[使用说明]]` wikilink 和 1 个 `# 标题`）
- **不要创建/修改 vault 里的 `.obsidian/`**；config 放 app 数据目录。
- frontmatter 解析做最小版：只认文件开头 `---\n...\n---\n`；保存时**字节级保留**原文（只改正文部分）。
- wikilink：从正文里扫 `[[...]]`（取 `|` 前、`#` 前的部分），和 vault 里 `.md` 文件的 basename（不含扩展名）/ 相对路径匹配；点击打开或新建（不存在就新建成空笔记）。

**S3 同步规则（写死，别发挥）**：
- 只同步 `*.md`，相对路径即 S3 key（`{prefix}/{relpath}`）；跳过 `.obsidian/`、`.trash/`、`.runenote/`。
- 先 `ListObjectsV2`（`max-keys=1000` + `continuation-token` 翻页）拉远端清单，再扫本地：
  - 本地有远程无 → PUT 上传；远程有本地无 → GET 下载；两边都有且内容相同（比 sha256）→ 跳过；
  - 两边都有但内容不同 → 比 last-modified（本地 mtime vs 远端 `LastModified`）：较新的一方覆盖另一方，**差值在 60 秒内或双方自上次同步后都改过 → 冲突**：本地保持原名，远端内容另存为 `name.conflict-YYYYMMDD-HHMMSS.md` 并下载。
  - **不删远端也不删本地**（v0.1）。
- SigV4：access_key/secret_key 走标准 AWS4-HMAC-SHA256，`region="auto"` 对 R2 可用；payload 用 sha256 明文头 `x-amz-content-sha256`。自己写（约 150 行，只用标准库 + 一个 sha256 实现——可用 `sha2` crate）。**测试不要打真 S3**：`tests/mock_s3.py` 提供 ListObjectsV2 / PUT / GET 的最小 HTTP 实现，endpoint 指 `http://127.0.0.1:<port>`，`RUNENOTE_S3_ENDPOINT` 可覆盖。
- 触发：启动后若 enabled 自动同步一次（后台）+ 设置里的「立即同步」。进度/摘要进 toast，失败也进 toast（不弹窗）。
- 凭据不打印、不写日志、截图里掩码。

**Telegram 通知**：
- Bot API `POST {api_base}/bot{token}/sendMessage`，`{ chat_id, text }`（纯文本，不解析 Markdown）。
- 默认 `api_base = https://api.telegram.org`，测试时用 `RUNENOTE_TG_API_BASE` 指向 `tests/mock_tg.py`。
- 事件：同步完成（`同步: ↑3 ↓1 ~5 ⚠0`）、同步失败、AI 请求失败（开关控制）。
- 「把当前笔记发到 TG」：命令面板命令，取当前笔记正文，>3900 字符截断加 `…（已截断）`。
- 后台线程发包，结果进 toast，不阻塞 UI。

---

## 4. 布局与配色（抄 Obsidian）

```
┌──────────────────────────────────────────────────────────────────────────┐
│ ●●●   [ 笔记 ] [ 使用说明 × ] [ + ]                         ⌘K 命令面板   │  ← 顶部 tab strip 36px（macOS 红绿灯留 78px 左内边）
├────┬───────────────┬───────────────────────────────────┬─────────────────┤
│ ▦  │  文件树        │                                   │  AI | 大纲 | 反链│
│ 40 │  ▸ 文件夹      │   正文编辑 / 预览 (Markdown)       │                 │
│ px │    ▪ 欢迎.md   │                                   │  （右侧 320px）  │
│    │    ▪ 使用说明  │                                   │                 │
│ 🔍 │               │                                   │                 │
│ ⚙  │               │                                   │                 │
├────┴───────────────┴───────────────────────────────────┴─────────────────┤
│  1,204 字 · 42 字符 · RuneVault · AI: deepseek-v4.1-flash · ☁ ↑3 ↓1 · ⌥ a1b2c3d │  ← 状态栏 24px
└──────────────────────────────────────────────────────────────────────────┘
```

- 窗口默认 1280×800，最小 960×600；左右栏可拖拽（`SplitView`）。
- **左栏** 260px：顶部输入框 + 模式切换（文件名 / 正文）+ 「新建笔记」「新建文件夹」按钮；`SidebarRow` 列表，目录可折叠，选中行高亮；右键菜单（重命名 / 删除 / 发到 Telegram）；底部或 ribbon 进 MCP、Skills、设置。正文模式下输入框下方显示命中的笔记（标题 + 行号 + 片段）。
- **ribbon** 40px：文件（当前） / 搜索（聚焦左栏过滤框） / Skills / MCP / 设置。
- **标签页**：`TabStrip`；每 tab 显示标题 + dirty 小圆点 + 关闭 ×；`⌘W` 关闭，`⌘T` 新建。
- **编辑器**：`TextArea` 等宽或正文体，占满；`⌘E` 切编辑/预览；`⌘S` 保存；停手 2 秒自动保存（dirty 才写）；切 tab / 关窗也先保存 dirty；预览用 `rune-kit` 的 `Markdown` 渲染，wikilink 在预览里可点（用标题/链接回调映射到 vault 笔记）。
- **右侧面板** 320px：顶部三段 `SegmentedControl`：AI / 大纲 / 反链。
  - 大纲：扫 `^#{1,6} ` 行，缩进显示。
  - 反链：扫所有 `.md` 里包含 `[[<当前 basename>]]` 的笔记，可点击跳转。
  - AI：见 §5。
- **状态栏**：当前笔记字数（按汉字+英文单词粗算即可）/ 字符数 / vault 名 / AI 模型名 / 同步摘要（`云: ↑3 ↓1`，未配置不显示；点击触发同步）/ 上次 git commit 短 sha（启用且是仓库时）/ 主题切换小按钮。
- **配色（Obsidian 风）**：
  - 暗：bg `#1e1e1e`，侧栏 `#262626`，边框 `#3a3a3a`，文字 `#dcddde`，次要文字 `#999999`，accent `#8a5cf5`（紫）。
  - 亮：bg `#ffffff`，侧栏 `#f6f6f6`，边框 `#e0e0e0`，文字 `#222222`，次要文字 `#666666`，accent `#6f42c1`。
  - 用 `Kit::from_palette` + `PaletteSeed`，浅/深各一套；主题 = System / Light / Dark，设置里能切。
- **命令面板**（`⌘K` 或 `⌘P`）：`Dialog` + `Combobox` 模糊过滤，命令至少：新建笔记、新建文件夹、切换编辑/预览、切换主题、打开设置、AI 面板、MCP 管理器、Skill 管理器、刷新 vault、保存、**立即同步、把当前笔记发到 TG、打开/新建今天的每日笔记、快速切换**。
- **快速切换**（`⌘O`）：单独一个 `Dialog` + `Combobox`，只搜笔记标题/路径，Enter 打开。
- **每日笔记**（`⌘D`）：打开 `daily/YYYY-MM-DD.md`；不存在就新建（有 `templates/daily.md` 就套，没有就用 `# YYYY-MM-DD\n\n` 模板）；打开后光标进正文。
- **设置弹窗**：`Dialog`，分五段（可以左边一列小节名、右边内容）：
  - 通用：vault 路径（只读显示 + 「打开文件夹」用 `native-file-dialog`，可先只显示路径）、主题单选、自动保存开关。
  - AI：base_url（默认 `http://127.0.0.1:3435/v1`——本机 magpie）、api_key（密码框，显示为圆点，绝不写进日志/截图）、model（文本框）、「测试连接」按钮（GET `/models` 或一个 1-token 请求）。
  - **同步（S3）**：启用开关；endpoint / region（默认 `auto`）/ bucket / prefix（默认 `runenote/`）/ access key / secret key（密码框）；「测试连接」按钮（ListObjectsV2 `max-keys=1`）；「立即同步」按钮 + 最近同步时间 + 最近一次摘要。
  - **通知（Telegram）**：启用开关、bot token（密码框）、chat id、「测试发送」按钮、事件复选（同步完成 / 同步失败 / AI 出错）。
  - Git：自动提交开关（非 git 仓库时置灰并显示提示）。
  - 关于：版本、Rune rev。

**快捷键一览**：`⌘K`/`⌘P` 命令面板 · `⌘O` 快速切换 · `⌘D` 每日笔记 · `⌘T` 新标签 · `⌘W` 关标签 · `⌘S` 保存 · `⌘E` 编辑/预览 · `⌘,` 设置 · `⌘Q` 退出（macOS 菜单项见 §2 API 提示）。

- **MCP 页面（全屏 view 或右侧大弹窗）**：
  - 列表：每行 名称 / 状态点（灰未测、绿已连、红错误）/ 工具数 / 启用开关 / 「测试」「删除」。
  - 添加表单：name、command、args（空格分隔）、env（每行 `K=V`）。
  - 「测试」：后台启动子进程，发 `{"jsonrpc":"2.0","id":1,"method":"initialize",...}` → 等响应 → 发 `notifications/initialized` → 发 `tools/list` → 收工具名列表 → 5 秒超时 → 杀掉子进程。结果写回状态。
  - 会话启用开关只存到 app 状态里（不执行工具），在 AI 面板里推送给模型的手段**不做**。
- **Skill 页面**：
  - 左列表（名称 + 描述 + 启用 `Switch`），右侧编辑区（name、description 单行输入，body `TextArea`，`return_inserts_newline(true)`），保存写回 `skills/<slug>.md`（frontmatter + body）。
  - 「新建 skill」→ 写模板文件并选中；「删除」带确认。
  - AI 请求时：所有 enabled 的 skill 正文拼到 system prompt 末尾（用 `\n\n---\n\n# Skill: name\n...` 分隔）。
- **AI 面板**：
  - 头部：模型名（点击从设置改）、`[✓] 带上当前笔记` 复选框、清空对话按钮。
  - 消息区：`virtual_rows` 或普通滚动列；assistant 消息用 `Markdown` 渲染；streaming 时带光标/Spinner。
  - 输入区：多行 `TextArea`，`⌘Return` 发送；发送时拼 messages：
    `system` = 基础提示 + enabled skills 正文 +（可选）当前笔记全文（截断到 24k 字符）；`user` = 用户输入。
  - 三个快捷动作按钮（改写 / 摘要 / 翻译）放在消息区上方：如果有选中文本（能从 `TextEdit` 选区拿到；拿不到就要求用户先在输入框粘贴/或直接对当前笔记全文做动作），点击自动组一条指令发送。
  - 请求：`POST {base_url}/chat/completions`，`{"model": ..., "stream": true, "messages": [...]}`，`Authorization: Bearer <key>`；**后台线程**里用 `ureq` 读 SSE，逐行解析 `data: {...}`，把 delta 内容累积回状态（节流刷新）；`[DONE]` 结束；错误显示成红色气泡。
  - 超时/取消：有 Stop 按钮（取消后保留已收到的内容）。

---

## 5. 文件结构（建议，可微调）

```
runenote/
  Cargo.toml
  rune.toml
  src/
    main.rs          // AppSpec、--scene/--snap/--vault/RUNENOTE_APP_DIR 处理、App 初始化
    state.rs         // AppState + 各种小类型
    vault.rs         // 读写 md、frontmatter、wikilink、outline、backlinks（纯函数，好测）
    ai.rs            // SSE 解析 + ureq 请求（纯解析函数 + 后台执行）
    mcp.rs           // mcp.json IO + stdio JSON-RPC 测试
    skills.rs        // skills 目录扫描/读写/frontmatter
    sync.rs          // S3 SigV4 + List/Put/Get + 双向比对 + sync-state.json
    notify.rs        // Telegram sendMessage（mock 可指 endpoint）
    git.rs           // 是否 git 仓库 + add/commit（Command）
    daily.rs         // 每日笔记路径/模板
    search.rs        // 文件名过滤 + 正文子串搜索（纯函数）
    theme.rs         // obsidian 配色 → Kit
    view/
      mod.rs         // 根布局 + 路由
      sidebar.rs, tabs.rs, editor.rs, right_panel.rs, palette.rs,
      settings.rs, mcp_view.rs, skills_view.rs
  fixtures/
    vault/           // 验收用固定 vault：欢迎.md、使用说明.md、文件夹/嵌套.md、空.md、daily/、templates/daily.md
    vault-git/       // 一个已 git init + 至少 1 个 commit 的 fixture（测自动提交）
    skills/          // 2 个样例 skill
    mcp.json         // 指向 tests/mock_mcp.py
  tests/
    mock_mcp.py      // 最简 MCP stdio server：initialize / tools/list 返 2 个工具
    mock_sse.py      // /v1/chat/completions SSE 3 chunk + /v1/models
    mock_s3.py       // ListObjectsV2 / PUT / GET / HEAD（内存存对象，可选落临时目录）
    mock_tg.py       // /bot<token>/sendMessage：记录请求，回 {"ok":true}
    model_test.rs (或 src 内 #[cfg(test)])
  out/               // 验收截图
  REPORT.md
```

**测试脚手架**：
- 所有纯逻辑（frontmatter、wikilink、backlinks、outline、SSE 解析、config round-trip、skill 解析、mcp 配置解析、SigV4 签名已知向量、同步比对决策、正文搜索、TG 请求体拼装）写单元测试。
- UI 交互测试用 Rune 的 headless `Runtime<State>`（参考 `examples/hello`）：`rt.find("key")` 拿坐标 → `rt.pointer_down/up` → `rt.frame(1/60)` → 断言 state。
- 需要一个 **mock SSE 服务**：放 `tests/mock_sse.py`（25 行 Python，`/v1/chat/completions` 回 SSE 3 个 chunk；`/v1/models` 回 JSON），用于 AI 端到端验收，**不依赖真实 API key**。
- **mock S3** `tests/mock_s3.py`：内存 dict 存对象，实现 `GET ?list-type=2`（回 XML）、`PUT`、`GET`、`HEAD`；**不校验签名**（签名正确性单独用已知向量单测）；`RUNENOTE_S3_ENDPOINT=http://127.0.0.1:<port>` 覆盖 endpoint。
- **mock TG** `tests/mock_tg.py`：任何 `POST /bot<token>/sendMessage` 记录 JSON 并回 `{"ok":true,"result":{"message_id":1}}`；`RUNENOTE_TG_API_BASE=http://127.0.0.1:<port>`。
- 这三四个 mock 都是几十行 Python 标准库，用 `scripts/run-acceptance.sh` 起停，**不要引 pytest/第三方**。

**headless `--scene` 支持**（必须做，验收靠它）：`home`（暗色，打开 欢迎.md）、`preview`、`light`、`palette`（命令面板开）、`settings`（AI 段）、`ai`（带一条 mock 回复的对话）、`mcp`（fixture mcp，已连接 2 工具）、`skills`（列表选中一个）、`sync-settings`（同步段，有上次同步摘要）、`search`（正文搜索有结果）、`daily`（打开今日笔记）。另外支持 `--vault <path>`、`RUNENOTE_APP_DIR=<path>` 指向 fixture，保证截图确定不依赖真实 home。

---

## 6. 开发顺序（一口气做完，每步都保持可编译）

1. **M1 壳**：`rune new` → 1.99.1 工具链 → 三栏布局 + ribbon + 状态栏 + 暗色 token + `--snap/--scene home` 出第一张图。
2. **M2 Vault + 文件树 + 标签页 + 编辑/预览**：打开/新建/重命名/删除（进 `.trash/`）、`⌘S`、停手 2 秒自动保存、切 tab 保存、状态栏计数。
3. **M3 右侧（大纲/反链）+ 命令面板 + 快速切换 + 每日笔记 + 设置 + 主题切换 + 正文搜索**。
4. **M4 AI 面板**：设置 + mock 流式 + skills 拼 system prompt + 3 个快捷动作。
5. **M5 MCP 管理器 + Skill 管理器**（含 mock stdio 测试）。
6. **M5.5 S3 同步 + TG 通知 + Git 自动提交**：SigV4 单测（已知向量）→ mock_s3 端到端（上传/下载/跳过/冲突）；mock_tg 端到端；fixture vault-git 里跑自动提交。这三块**独立于 UI**，先写 `sync.rs`/`notify.rs`/`git.rs` + 单测，再挂到设置和命令面板。
7. **M6 收纳**：跑全部测试 → 11 张 `--scene` 截图 → `REPORT.md` →（可选）`rune bundle`。

---

## 7. 验收清单（逐条在 REPORT.md 里打勾 + 证据）

| # | 检查项 | 证据要求 |
|---|---|---|
| 1 | `cargo check` 通过；`cargo test` 全绿 | 贴命令输出摘要（测试数 ≥ 30） |
| 2 | 11 张 headless 截图都存在且不是空白：`out/01-home.png` `02-preview.png` `03-palette.png` `04-settings.png` `05-ai.png` `06-mcp.png` `07-skills.png` `08-light.png` `09-sync-settings.png` `10-search.png` `11-daily.png` | 文件大小 ≥ 60KB，`file` 认 PNG；REPORT 列路径 + 一句描述 |
| 3 | **Vault 兼容**：fixture vault 里 `欢迎.md` 的 frontmatter 和 `[[使用说明]]` 原样保留；点击 wikilink 打开 `使用说明.md`；`.obsidian` 目录（放一个假的 `app.json`）内容前后哈希一致 | 测试 + 一条说明 |
| 4 | **编辑持久化**：改一行 → `⌘S`（或切 tab）→ 重新读文件内容变了；不 dirty 时切 tab 不写盘；停手 2 秒自动保存生效 | 单测（临时目录） |
| 5 | **AI 流式**：对着 mock SSE 服务器发请求，面板里出现完整回文；请求体里包含 enabled skill 正文 +（勾选时）当前笔记 | 单测断言请求体 JSON；截图 `05-ai.png` |
| 6 | **AI 无 key 不崩**：未配置 key 时点发送显示错误气泡、不 panic | 单测/手工说明 |
| 7 | **MCP**：`mcp.json` 增删改后能读回；「测试」对 `tests/mock_mcp.py` 返回 connected + 2 个工具名；错误命令显示 error 不崩 | 单测 + 截图 `06-mcp.png` |
| 8 | **Skill**：新建/编辑/启停落盘到 `skills/*.md`；重启（重读状态）后保持 | 单测 + 截图 `07-skills.png` |
| 9 | **命令面板**：`⌘K` 能开，≥12 条命令，过滤能用，Enter 执行 | headless Runtime 测试 + 截图 `03-palette.png` |
| 10 | **主题**：暗/亮两套 token 都生效（对比两张截图的主背景色不同） | 截图 01 vs 08 |
| 11 | **S3 同步逻辑**：mock_s3 上跑两轮——①本地 2 个新文件 → 上传 2 个、跳过 0；②远端改 1 个 + 新加 1 个 → 下载 2 个、上传 1 个、跳过 1 个；③双方同一文件都改且超 60 秒 → 名字新的一方覆盖；60 秒内 → 生成 `*.conflict-*.md` 且本地原文件不变；④本地删除不删远端 | 单测 + mock 端到端输出；`09-sync-settings.png` 有上次摘要 |
| 12 | **SigV4 签名**：用 AWS 官方文档的已知测试向量验一个 GET 和一个 PUT 的 `Authorization` 头（不依赖真 AWS） | 单测精确断言 |
| 13 | **TG 通知**：mock_tg 收到 sendMessage，请求体 chat_id/text 正确；同步完成后触发（开关打开时）；「发到 TG」命令截断逻辑 ≥3900 字符测试 | 单测 + mock 端到端 |
| 14 | **Git 自动提交**：fixture vault-git 里保存一篇笔记后出现新 commit（`git log -1 --format=%s`），非 git vault 不报错、开关置灰 | 单测 + 命令输出 |
| 15 | **每日笔记 & 快速切换**：`⌘D` 生成 `daily/YYYY-MM-DD.md`（套模板）；`⌘O` 搜标题打开目标笔记 | headless Runtime 测试 + `11-daily.png` |
| 16 | **删除进回收站**：删除后文件在 vault 的 `.trash/<相对路径>`，原路径不存在 | 单测 |
| 17 | **正文搜索**：搜一个只出现在正文里的词，结果带笔记/行号/片段，点击打开 | 单测 + `10-search.png` |
| 18 | **无私密泄露**：截图和日志里 API key / secret key / TG token 不出现明文字符串 | grep 一下 `out/` 和日志，说明 |
| 19 | **REPORT.md**：做了什么 / 文件地图 / 怎么跑 / 测试输出 / 截图清单 / Rune pinned rev / 已知取舍与未做项 | 文件存在，段落齐全 |

**收尾报告格式（REPORT.md）**：
```
# RuneNote 交付报告
## 结论（一行）
## 怎么跑（命令）
## 文件地图
## 测试与验收（逐条对照 §7 表：✓ + 证据）
## 截图（路径 + 一句描述）
## 已知取舍 / 未做 / 踩到的 Rune 坑（给下一个人的提醒）
```
写完后只在终端回复三行：做了什么 / 证据（测试数、截图路径）/ 遗留。

---

## 8. 参考（少走弯路）

- Rune 仓库：`https://github.com/anomalyco/rune` — 先看 `examples/hello`（视图/状态/headless 测试）、`examples/settings`（多页设置）、`examples/kit-gallery`（所有 rune-kit 组件 + `--scene`/`--snap`/`--tree` 用法）、`examples/fetch`（后台 HTTP）、`examples/react-port` 或 `examples/electron-port`（桌面 app 骨架）。
- `crates/rune/README.md`（布局、动画、文本、键路由、窗口/菜单）、`crates/rune-kit/README.md`（组件清单 + `Kit` token）、`crates/rune-cli/README.md`（`rune new/dev/check/bundle`）。
- 本机（omarchy）的 Roadmap 参考：`docs/runenote-oneshot-2026-12-18.md` 就是本文档；有疑问看 Rune 的 rustdoc，别照抄本文档里的函数名当圣旨。
- macmini 上真实可用的本地模型网关是 `http://127.0.0.1:3435/v1`（OpenAI 兼容）；AI 端到端验收**以 mock SSE 为准**，真实模型只作为手工烟测。
- S3（R2/S3/MinIO）和 Telegram 的真实凭据**不要**写进仓库或截图；端到端验收全部走 `tests/mock_s3.py` / `tests/mock_tg.py`。真机烟测只在用户本机配了 `RUNENOTE_S3_ENDPOINT` / `RUNENOTE_TG_API_BASE` 时可选做。
- 凭证字段一律掩码显示（`sk-…` 风格或圆点），任何 `dbg!` / 日志里不得打印完整值。
