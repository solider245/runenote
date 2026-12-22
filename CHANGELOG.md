# Changelog

## v0.6.2（未发布）

- **搜索丝滑收口（search-silky lane）**：结果页按「实际渲染内容」memo 化、pending 指示移入固定高度标题、文本变化即丢弃在途旧答案；8000 篇基准每键重建 321→169（搜索子树 157→0）。详见 `docs/PLAN-v062-search-silky.md`。
- **测试构建通道（不走正式 Release）**：新增 `.github/workflows/test-build.yml`，推送 `test-build` 分支或手动触发即可出三端（Linux x64 / macOS arm64 / Windows x64）测试包；复用正式 release 的构建矩阵与守卫，但只上传 GitHub Actions artifact（`test-build-<platform>-<short-sha>`，含 commit sha，保留 14 天），不 bump 版本、不打 tag、不建 GitHub Release、不写 R2 / `latest.json`。配套 `scripts/fetch-test-build.sh`（按 run id / commit / 平台下载）与 `docs/SYNC-DEPLOY.md` 第 11 节。正式发布流程不变。

## v0.6.1 — 2026-12-22

- **搜索丝滑（search-smooth lane）**：后台搜索 worker 独占 SQLite 索引（每 vault generation 只同步一次、查询不阻塞 UI、旧结果按 request id 丢弃、LRU 缓存）；短词（1–2 字）查询改 notes 驱动 + 提前退出；侧栏默认只渲染 30 条（显示更多）；`search:` 时间线日志。详见 `docs/PLAN-v061-search-smooth.md`。
- **搜索索引后台预热（search-warm lane）**：vault 安装/重扫后在启动任务落定后后台预同步当前 generation（首次 v2 重建也不等输入）；保存/重命名/重扫触发防抖增量回温；worker 内 warm 与查询串行合并（同 generation 只同步一次、查询复用预热、切换 vault 丢弃旧 warm），新增 `search: warm` 日志。详见 `docs/PLAN-v062-search-warm.md`。
- **启动丝滑（startup-smooth lane）**：`startup:` 时间线日志（首帧/cache load/install/link preload/last-note open/rescan merge/snapshot store）；vault 缓存读取解析、链接图预载、git 状态探测、安装后的 `config.json` 写入与重扫快照序列化全部移出/延后 UI 线程（后台线程 + poll，切换 vault 丢弃过期任务，快照仍只写 `app_dir`）。详见 `docs/PLAN-v061-startup-smooth.md`。
- **启动 I/O 收尾（startup-io lane）**：GUI shell 首帧前的 AI 对话读取与 vault 安装时的 `views.json` 读取改为后台线程 + poll 安装（headless/同步 setup 不变；切换 vault 丢弃过期结果；读盘期间的新会话不被覆盖），冷扫后的快照写盘也改走串行后台队列；`startup:` 时间线补 ai chats / views / snapshot 行。详见 `docs/PLAN-v062-startup-io.md`。
- 验收（2026-12-22 19:18）：`cargo check --bin runenote --tests` 0 warnings；全量 **1131 passed / 11 ignored**；`scripts/run-acceptance.sh` 全绿（662 秒）；`scripts/guardrails.sh` OK（含 iter2，并修复 deferred vault-load 测试的 rescan 竞态）。
- **发布（2026-12-22 19:5x）**：tag `v0.6.1`（commit `e408d45`）；Release run `51047797496` success；assets sha Linux `13bb859e…` / mac `31837d43…` / Windows `ba6256a3…`；`check_release_assets.sh 0.6.1` 全过；R2 `runenote-release` 5 对象同步，`latest.json` 回读 sha `0fcc240e…` 一致。Hub 与三端落机未做（留给主线后续安排）。

## v0.6.0 — 2026-12-22「性能 100x」

- **链接图持久增量缓存（links-cache lane，2026-12-22）**：`app_dir/link-cache/<vault-key>/` 按 vault + 笔记 rel + 内容 hash 保存每篇出链/反链/提及贡献（0600 原子写，manifest 索引）；启动预载缓存（不读正文），只重算 mtime 变化的笔记；缓存损坏/旧版本/删除笔记/切换 vault 自动回退全量，输出与 `LinkGraph::build` 等价；2000 篇基准 full 1.11s → warm 0.30s / 单篇变化 0.27s。详见 `docs/PLAN-v23-links-cache-2026-12-22.md`。
- **启动元数据缓存 + stale-while-revalidate（v23 vault-cache lane）**：扫描快照（notes/dirs + mtime/size/签名）存入 `app_dir/vault-cache/<vault-key>.json`（0600 原子写、绝不写 vault）；启动先秒装缓存让 UI 不等 SMB 全扫，后台线程重扫后按新增/删除/重命名/修改合并并刷新状态；损坏、旧版本、vault 不匹配一律回退全扫，切换 vault 丢弃旧重扫；2000 篇基准 冷扫 37ms vs 热启动 16ms（验收 <200ms）。详见 `docs/PLAN-v23-vault-cache-2026-12-22.md`。
- **打开笔记首帧加速（v23 open-fast lane）**：打开/切换先出一帧标签/标题/预览骨架，不在 UI 线程同步渲染大笔记预览；≥256KB 笔记暂停自动预览并给出「渲染预览」；body cache 命中时 `open_note` 只 stat 不重读整篇；后台限 2 并发预取最近/可见笔记正文。
- **大笔记分块编辑（2026-12-22）**：草稿 ≥128KB 自动进入分块编辑，按约 3KB/块（优先换行、UTF-8 安全、超长单行按字符边界）只把当前块交给 `TextArea`；编辑区顶部显示块信息、「上一块/下一块」与折叠式「跳块」（点击后输入块号回车/跳转），切块/保存/切模式前把当前块写回整篇草稿，保存仍写完整 Markdown，不迁移磁盘格式；小笔记走旧路径。455KB 预览→编辑首帧 debug 64.7s → **543ms（~119×）**，release **34.2ms**（156 块，目标 20–40ms）；`apply_target`/AI diff/粘贴图片/块内查找均按整篇或当前块映射。详见 `docs/PLAN-2026-12-22-large-editor-chunks.md`。
- 验收（2026-12-22 16:03，3KB 分块 + 跳块）：`cargo check --bin runenote --tests` 0 warnings；全量 **1105 passed / 10 ignored**；`scripts/run-acceptance.sh` 全绿（468 秒）；`scripts/guardrails.sh` OK。
- **持久搜索索引（v23 search-index lane）**：新增 SQLite FTS5 持久派生索引（`app_dir/search-index/<vault-key>/`，增量更新 / 损坏自动重建 / 绝不写 vault），正文搜索与虚拟视图过滤命中走索引，语义与线性扫描逐条一致；微基准见 `docs/PLAN-v23-search-index-2026-12-22.md`。
- 验收（2026-12-22 14:27，大笔记分块编辑后）：`cargo check --bin runenote --tests` 0 warnings；全量 **1105 passed / 10 ignored**；`scripts/run-acceptance.sh` 全绿（454 秒）；`scripts/guardrails.sh` OK。
- 验收（2026-12-22 13:2x）：`cargo check --bin runenote --tests` 0 warnings；全量 **1101 passed / 10 ignored**；`scripts/run-acceptance.sh` 全绿（691 秒）；`scripts/guardrails.sh` OK；四条 lane（links-cache / vault-cache / open-fast / search-index）已合入 main，文档见 `docs/PLAN-v23-*.md`。
- **发布（2026-12-22 16:3x）**：tag `v0.6.0`（commit `96ac538`）；Release run `51008675703` success；assets sha Linux `557ea604…` / mac `08776d07…` / Windows `095ab982…`；`check_release_assets.sh 0.6.0` 全过；R2 `runenote-release` 5 对象同步，`latest.json` 回读 sha `6cb21b62…` 一致。Hub 与三端落机未做（待真机实测）。

## v0.5.1 — 2026-12-22

- **首次引导砍成单页**：去掉步骤条与 Vault / 「开始」两步。AI 已配置时主按钮是「让 AI 接管当前笔记」：关闭引导并标记完成 → 打开右侧 AI 面板、勾选附加当前笔记、预填可编辑提示词并聚焦输入框；**不自动发送、不写 vault**。没有打开的笔记时先打开欢迎/最近一篇（空库则新建 `欢迎.md`）再接管。
- **未配置 AI 时同页填写**：Base URL / API Key / Model + 「保存并让 AI 接管」（Base URL 或模型为空显示内联错误，不关引导）+「跳过」。保存写入 `config.json` 后直接接管，不再要求先配 AI 再点下一步。
- 引导始终只写 `config.json`（`onboarding_done`），不发任何网络请求；命令面板 `onboarding` / `ai-takeover` 保留。
- **仓库级 AI 接入（v0.5.1 lane）**：新增根目录 `ONBOARDING.md`（AI 与人都能照做的最短路径），以及两个 headless 子命令：`runenote setup`（复用 `init`，幂等写入 AI / Hub 配置并标记 `onboarding_done`；支持 `--dry-run` / `--json` / `--vault` / `--ai-base-url` / `--ai-model` / `--ai-key-env` / `--hub-url` / `--hub-token-env` / `--force`；写前备份 `config.json`，key/token 只从环境变量读且永不打印）与 `runenote doctor`（只读体检，`--json` + 退出码 0/1/2）。
- **同步失败可见性与告警（v22 sync-status lane）**：`SyncState` 记录最后错误/连续失败/最后成功时间；状态栏云 chip 失败态（`云: 失败 ×N`）+ tooltip、设置同步中心显示连续失败/错误/上次成功并可「重试同步」；Telegram 失败告警每串失败只发一次，成功清零。
- **侧栏文件树缓存失效修复（v0.5.1 lane）**：`refresh_vault` 原地替换 notes/dirs 时现在会丢弃 `Vault.tree_index` 缓存（改走新的 `set_contents`），外部新增/删除笔记后树不再漏条目或下标越界；新增回归测试 `refresh_vault_invalidates_the_tree_index`。
- 验收（2026-12-22 04:5x）：`cargo check --bin runenote --tests` 0 warnings；全量 **1070 passed / 8 ignored**（v0.5.0 基线 1035）；`scripts/run-acceptance.sh` 全绿（495 秒）；`scripts/guardrails.sh` OK；CLI 冒烟 setup/doctor/embed-index 通过；Hub 重建测试 4/4、备份状态正常。
- **多笔记 P1 遗留收口**：自动附相关笔记按「提问 + 检索设置 + vault 代次」签名缓存 30 秒（同签名不重复全库校验，换提问/rescan/过期即失效）；正文检索在关键词 AND 零命中时回退 OR，按命中词种数、出现次数与标题命中加权排序（AND 有命中保持原语义）。
- **视图侧栏表单（v22 views-ui lane）**：侧栏「视图」支持新建/编辑/删除（名称/查询/文件夹/标签），写入 `.runenote/views.json`（0600 原子写），空名/重名内联报错；字段 Enter 提交、Esc 关闭，key 稳定可键盘操作；新增渲染与状态测试。
- **embed-index CLI**：新增 `runenote embed-index`（`--status` / `--dry-run` / `--apply` / `--limit N` / `--batch N` / `--json`），默认只读、显式 `--apply` 才请求；按 `(rel, sha256)` 断点续跑、每 `--batch` 条成功落盘、连续失败 3 次自动停；key 只显示是否配置与长度。详见 `docs/PLAN-v22-embed-cli-2026-12-22.md`。
- **Hub 干净镜像 + 入口/备份可见性（lane C，2026-12-22）**：新增 `scripts/deploy/hub-rebuild.py`（默认 dry-run；备份 → 临时 Hub 灌入 → 校验 → 换目录 → 改 bind → 重启 → 回滚文件）与集成测试；生产 Hub 从混合数据（8033）重建为 `/vol2/1000/notes/Obsidian` 的 8128 篇精确镜像（seq 8128），旧目录/备份保留、服务改绑 `0.0.0.0:8787`；`hub-backup.sh` 增加每次备份的状态文件、可选 Telegram 失败告警与 `status` 子命令。

- **发布与落机（2026-12-22 05:1x）**：tag `v0.5.1`（`94283aa`，commit `7ceb100`）；Release run `50896220920` success；assets sha Linux `ad623e847de22b1d14ef74daa5f4fa6b9268f571026d55709bd302527cbae95e` / mac `63693a7fbada1ca45f85e447a6ce63c16e56ac9cf85bfe5bcd74ff108a6e6788` / Windows `e833b69309b9d1603d7277db29e04ea8001d30b3d4be8232fea40f5eae9458e1`；`check_release_assets.sh 0.5.1` 全过；R2 `runenote-release` 5 对象同步，`latest.json` 回读 sha `07ce5c6d5f53975a3f266e5d1a79ede79b5ff3805e69e5873ea8d5242c360e0e` 一致。Hub **0.5.1**（旧二进制 `bin/runenote.bak-20261222-051612`；数据 8128 篇干净镜像、bind 0.0.0.0:8787；health notes8128/seq8128/version0.5.1）。omarchy / macmini / P16 / wow 均 **0.5.1**（current=0.5.1 / previous=0.5.0；官方 sha 与 `--version` 通过；配置/图标保留；未强杀 GUI）；wow 新 exe 冒烟 5/5 PASS（`SUMMARY|fail=0`）。

## v0.5.0 — 2026-12-21「日常顺手」

### v0.5.0 日常顺手

- **左侧栏降噪（shell）**：顶栏第一行从 6 个文字按钮收敛为「Vault（超长截断+tooltip） + `+` + `⋯` 菜单」；文件夹/折叠/排序/刷新移入 `sidebar-menu`；最近搜索 chips 仅在搜索框聚焦且空查询时显示；扫描摘要不再常驻（完成后收进菜单）；文件树/正文搜索加区块标题、当前笔记高亮。
- **长标题/多标签不再挤掉动作**：`editor-header` 标题与路径可伸缩省略 + tooltip，右侧「重命名/删除/编辑|预览」固定不可压缩；标签栏单标签限宽截断且横向滚动，右侧「命令/设置」始终保留。
- **设置中心 + 快速直达**：新增 `open_settings(section)` 统一入口（默认通用；`⌘,`/顶部/ribbon/命令面板/状态栏同走此门）；设置弹窗顶部加设置搜索（关键词命中分区并跳转：模型→AI、主题→通用、同步→同步、插件→插件…）；命令面板新增 7 条 `设置：通用/AI/同步/通知/Git/插件/关于`；在通用页展示 `app_dir/config.json` 与 vault `.runenote/layouts.json`/`views.json` 的位置和「打开应用数据目录」；ribbon 的 AI 换成独立 AI 图标；状态栏 `AI: 未配置 Key` 点击直达 AI 设置、未配置同步点击直达同步设置。
- **首次引导 + AI 接管**：`config.onboarding_done`（旧 config 缺失视为未完成，仅首次弹一次）；三步引导 Vault → AI（Base URL / Key / Model，可跳过/测试）→ 开始（写一篇 / 从剪贴板新建 / 让 AI 接管当前笔记）；引导只写 `config.json` 不写 vault；`begin_ai_takeover` 打开 AI 面板、勾选附加当前笔记、预填可编辑提示词，**不自动发请求、不写文件**；AI 面板空对话给出总结/检查/改写/接管快捷动作，未配置时给设置 CTA；命令面板新增 `onboarding` 与 `ai-takeover`。
- **打开新文件首帧性能（#2，open-perf）**：wow 定位为库在 SMB 映射 `N:\Obsidian`（8126 篇；SMB 单篇读 2–12ms，链接图后台构建 46.4s），UI 线程每次打开同步做预览首帧/字数/config 写入；新增 `open_note`/`switch_tab` 阶段耗时日志（仅 >16ms 写 `runenote.log`，只记路径长度/毫秒）；`remember_last_note` 改 1s 防抖落盘（关闭窗口仍立即保存），连开 5 篇 config 写 0 次→flush 恰好 1 次；`note_mtime` 改二分（8126 条 1000 次 1692µs）；链接图后台读每 128 篇让出 2ms；2k 临时库连开 20 篇 debug total 865µs / p50 36µs / max 150µs。
- 验证：`cargo check --bin runenote --tests` 0 warnings；全量 **1035 passed / 8 ignored**；`scripts/run-acceptance.sh` 全绿（364 秒，含冷编译；热态 323 秒）；`scripts/guardrails.sh` OK；截图 `out/01-home.png` / `out/04-settings.png` 已更新。并行开发：4 条免费 Savant 车道（shell / settings / onboarding / open-perf）独立 worktree，主线合并 + 复核 + 验收。
- **发布与落机（2026-12-21 23:5x）**：tag `v0.5.0`（`a525699`，commit `1f5d20e`）；Release run `50833785907` success；assets sha Linux `7bf0e84949065358438fb783b9eb58110b44322b60b921b8105302c1883d34d1` / mac `d972cd94ecb30bfaae614eb63064121f61b82d29c37e90e4c7c26b64aba9228c` / Windows `b200bdadd021f241fe3cc4f39cea1e35c7a2af0e6853b413a5fbf23acdde2309`；`check_release_assets.sh 0.5.0` 全过；R2 `runenote-release` 5 对象同步，`latest.json` 回读 sha `74b0b0480e8150562cdfa94436eb4ab798c852b15829c8f5b5ecb2d2489e99ca` 一致。Hub **0.5.0**（旧二进制 `bin/runenote.bak-20261221-234842`；health notes8033/seq8044/version0.5.0，数据未动）。omarchy / macmini / P16 / wow 均 **0.5.0**（current=0.5.0 / previous=0.4.3，官方 sha 与 `--version` 通过；配置/图标保留；未强杀运行中 GUI）。wow 新 exe 冒烟 5/5 PASS（`SUMMARY|fail=0`：version / check-note / layout / mcp-observe / mcp-allow-all）。

### 同时带入（v0.5.0 包含）

- **Windows 快捷方式图标修复（2026-12-21）**：新增 `assets/icon.ico`（16/24/32/48/64/128/256 多尺寸，由 `assets/icon.png` 生成）；`scripts/install/windows.ps1` 默认改用 `assets/icon.ico` 并复制到 `%APPDATA%\RuneNote\icon.ico`，快捷方式 `IconLocation` 指向 `icon.ico,0`（原默认 `icon.png` 不能被 Windows 快捷方式用作图标；wow 快捷方式指向的 exe 又无内嵌图标资源，导致两边空白）。wow/P16 现有快捷方式已修复。

- **自定义提问自动附相关笔记**：`send_ai` 用提问文本检索相关笔记并随请求附带；`ai_search.auto_attach` 默认开、Settings → AI 可关；零命中/无 vault 保持原行为；来源列表与日志显示附了哪些笔记（仅元数据，无正文/key）。
- **当前文件夹范围**：`ai_search.scope` = `vault` / `current_folder`，AI 面板与 Settings 可切换并持久化；当前笔记目录及子树；无打开笔记回退全库并有提示。
- **预算进 Settings**：`ai_search` 保存 `top_k`（1–20，默认 6）、`snippet_chars`（100–4000，默认 600）、`total_chars`（200–20000，默认 4000）；加载/使用时双重 clamp，旧 config 缺字段用默认值；检索、截断、提示、来源列表、日志统一使用新值。
- **跨笔记改写 diff 确认**：来源列表每条笔记「改写」→ 发送前确认 → `CrossRewrite` 回答气泡「预览改写」→ `ApplyPreview` 显示目标 rel、前后 sha、行级 diff 与 +/- 行数 → 用户确认才写盘；取消/外部改动 sha 冲突/打开 tab 未保存 draft 冲突均拒绝不写；支持已打开 tab（更新 draft/dirty 保存）与未打开笔记（原子写）；模型候选解析失败给可操作错误。
- 记录：`docs/AI-MULTI-NOTE-P1-2026-12-21.md`；分支 `feat/multi-note-p1`（`139b0d0`）合入 main（`3c66f7a`）；遗留整篇替换粒度、自动附带未节流（每问一次本地缓存校验）、关键词 AND 检索。
- 验证：check 0 warnings；全量测试 **1005 passed / 8 ignored**（首轮 1 条既存 `mcp::tests::failed_connection_includes_stderr_tail` 5s 超时 flaky，单测与全量重跑通过）；`scripts/run-acceptance.sh` 全绿（319 秒）；guardrails OK。未发版/未部署。

## v0.3.8 — 2026-12-20

- **多 Vault 切换（Obsidian 式列表）**：Config 新增 `recent_vaults`（最多 12 个，去重、最新在前、旧 config 兼容）；侧栏顶部 `文件 · <vault>` 改为可点击按钮、设置→通用加「切换 Vault…」、命令面板 `switch-vault`、快捷键 `⌘⇧O`；弹窗列出最近 Vault（当前标记 + 名字/完整路径）+「打开其他 Vault…」走系统文件夹选择器；`switch_vault` 先校验路径，保存当前 dirty tabs/flush，清旧 tabs/预览/正文/搜索/AI 会话关联后打开新 Vault 欢迎/首篇；失败（如路径不存在）保留旧 vault/tabs/配置/磁盘不变；空列表也可加。新增 15 个测试。
- **启动子进程收敛**：`git::is_git_repo` 在 `root/.git` 不存在时直接返回 false，不再每轮启动 spawn `git.exe`（含 Git for Windows wrapper 的隐藏/闪烁风险）；P16 启动监视不再出现 `git.exe`/新可见 console（`tasklist` 仅 stale lock 时隐藏调用）。
- 测试：**696 passed / 4 ignored**；`cargo check` 0 warnings；`scripts/run-acceptance.sh` 全绿（264 秒，15 场景 + 插件 CLI 冒烟 + secret scan）。
- 发布与落机：tag `v0.3.8`（`6088ee6`）；Release run `50594562636`（mac job 首次因 GitHub runner DNS 失败，rerun 后 success）；assets sha Linux `cedf3441…` / mac `450fbc5b…` / Windows `874808da…`；R2 latest.json sha `bbac673f…`。Hub 升至 0.3.8（旧二进制 `bin/runenote.bak-20261220-151438`）→ `/health` notes17/seq28/version0.3.8；omarchy/mac/P16 均 0.3.8（omarchy/mac previous=0.3.7，P16 previous=0.3.7），三端 sync seq28 skipped17 0 conflicts；P16 启动监视确认 0.3.8 只拉起 `wscript`+`runenote-0.3.8.exe`，不再出现 `git.exe`/`tasklist.exe`/新可见 console。

## v0.3.9 — 2026-12-20

- **修复「打开其他 Vault…」文件夹选择器失败**：Rune 依赖默认没开 `native-file-dialog` feature，`tx.open_folder` 落到占位实现返回 “native file dialogs aren't supported on this platform”；已在 `Cargo.toml` 为 Rune 启用 `features = ["native-file-dialog"]`（Windows/macOS/Linux 原生选择器）。
- **应用日志增强**：日志文件在应用数据目录 `app_dir/runenote.log`（默认 `C:\Users\xiebing\AppData\Roaming\RuneNote\runenote.log`，1 MiB 轮转到 `.1`）。现在除启动/扫描/panic 外，还会写：出错类 toast（失败/错误/无法/超时/不可用/冲突等，正常刷新不刷屏）、Vault 文件夹选择器请求/选中/取消/失败、Vault 切换目标；凭据仍先 redact 再写。
- **日志入口可见**：设置→关于显示完整日志文件路径和「打开应用数据目录（含日志）」按钮。
- 测试：**697 passed / 4 ignored**；`cargo check` 0 warnings；`scripts/run-acceptance.sh` 全绿（232 秒，15 场景 + 插件 CLI 冒烟 + secret scan）。
- 发布与落机：tag `v0.3.9`（`391c857`）；Release run `50597836521` success（含 native-file-dialog 后 mac 构建约 12 分钟）；assets sha Linux `e626d901…` / mac `cbc57381…` / Windows `497a410b…`；R2 latest.json sha `41d1e61c…`。Hub 升至 0.3.9（旧二进制 `bin/runenote.bak-20261220-160237`）→ `/health` notes17/seq28/version0.3.9；omarchy/mac/P16 均 0.3.9（previous=0.3.8），三端 sync seq28 skipped17 0 conflicts。P16 用独立 bench app 实测点击「打开其他 Vault…」：日志写入 `vault picker: 请求系统文件夹选择器` 且无失败记录（系统原生文件夹选择器已弹出等待选择），随后关闭测试实例并清理 bench 辅助文件。

## v0.3.10 — 2026-12-20

- **AI 对话跨端（Vault 级存储）**：AI 对话从 `app_dir/ai-chats.json` 迁到 `<vault>/.runenote/ai-chats.json`（0600 原子写，隐藏目录不参与 vault 扫描/sync；三端经 Syncthing 共享同一份对话）。启动时若旧 `app_dir/ai-chats.json` 存在且新文件缺失会一次性复制迁移（旧文件保留，不覆盖已有新文件）；Vault 切换先写回旧库再加载新库，来源不串。无 vault 安全回退。
- **AI「查笔记」P0（多笔记只读检索）**：右侧 AI 面板新增「查笔记」按钮与「查笔记包含当前笔记」开关；本地复用 `search_body` + `body_cache` 检索 top-k 6 篇、每篇 600 字、总预算 4000 字（去重、默认排除当前笔记、命中 0 不发 AI、空输入 toast）；system prompt `# Related Notes` 带 `[[rel]]` 引用与不可信内容框定；回答中 `[[rel]]` 可点打开、底部来源列表展示真实 rel/行号/片段（引用由 AI 生成请核对）；只读不写任何笔记（AI 引用不存在的 rel 只 toast，不新建文件）；失败沿用错误气泡+重试并重放同一批相关笔记；日志记录 query/hits/字符数/耗时（无正文/key）。
- 三端 AI 配置与真实库冒烟见 `docs/AI-REAL-SMOKE-2026-12-20.md`（本地网关免费 `gemini-2.5-flash-lite`，三端 HTTP 200 / 1.1–2.6s）；免费模型选型 `docs/AI-FREE-MODELS-2026-12-20.md`；多笔记方案 `docs/AI-MULTI-NOTE-PLAN-2026-12-20.md`。
- 测试：**720 passed / 4 ignored**；`cargo check` 0 warnings；`scripts/run-acceptance.sh` 全绿（260 秒，15 场景 + 插件 CLI 冒烟 + secret scan）。
- 发布与落机：tag `v0.3.10`；Release run `50612002756` success；assets sha Linux `34d04c49…` / mac `6bcccca6…` / Windows `a63cb335…`；R2 latest.json sha `79f5da92…`。Hub 升至 0.3.10（旧二进制 `bin/runenote.bak-20261220-182955`）→ `/health` notes8033/seq8044/version0.3.10（数据未动）；omarchy/mac/P16 均 0.3.10（previous=0.3.9），三端 vault=各自 `notes/Obsidian`、sync 停写、AI 统一 `gemini-2.5-flash-lite` 本地网关免费模型；P16 重启 0.3.10 pid 10516，扫描 8126 篇 655ms。

## v0.4.0 — 2026-12-20

- **AI 三槽位（chat / embedding / vision）**：`config.json` 的 `ai` 保留顶层 `base_url/api_key/model` 作为 chat 与默认网关；新增可选 `embedding` / `vision` 对象（各自可填 `base_url/api_key/model`，留空继承顶层；空 model = 该能力禁用）。一个地址配齐三模型、三个地址三把 key、混合继承都支持；旧 config 完全兼容，坏类型逐字段回退。新增 `docs/AI-MODEL-CONFIG.md` + `docs/ai-config.schema.json`；CLI `runenote ai-config --json|--check`（key 只显示是否配置，绝不输出内容）；设置→AI 增加 Embedding/Vision 字段、继承徽标、校验与 `发送前确认` 开关。
- **Embedding 相关笔记**：本地派生索引 `app_dir/ai-index/<vault-key>/`（`manifest.json` + `vectors.bin`，0600 原子写，损坏/版本不符安全回退；不进 Vault、不同步、可重建）；增量按 sha256 只重算变化、删除 stale；后台重建（进度/取消/失败保留旧向量/连续失败停止）；相关笔记优先语义 top-k，未配置/索引缺失时退回关键词/标题相关。实测免费：`gemini-embedding-2`（3072 维，1.7–3.0 s；`qwen3-embedding-8b` 404 不可用）。
- **Vision 看图**：只有明确点「让 AI 看图片」才发图（≤2 张，单张 ≤4 MiB，仅 vault 内 png/jpg/jpeg/gif/webp，拒绝路径穿越/隐藏目录/魔术数不符）；AI 面板新增入口，走发送前确认；实测 `gemini-2.5-flash-lite` / `gemini-3.1-flash-lite` 1.5 s 级正确读图。
- **自动链接**：右侧「链接」页签四段——出链（含未找到标记，不自动建笔记）、反向链接、未链接提及（标题/basename/frontmatter aliases，大小写不敏感，CJK≥2/ASCII≥3 阈值，排除代码块与已链接行，最多 50 条）、相关笔记（语义/关键词来源）。显式链接图按 vault/笔记变更懒加载缓存；未链接提及「转为链接」与相关「插入链接」均走 diff 确认，不直接写盘。
- **双确认**：所有一键 AI 动作（改写/总结/翻译/检查笔记/看图）默认先进入 `pending_ai` 确认卡（动作/目标/范围/字符数/角色·模型/host，无 key），`ai-pending-send` 才发请求、`ai-pending-cancel` 零副作用；`confirm_before_send` 可关但应用确认永不跳过。AI 回答写回一律先 `apply_preview` diff（追加/替换选区/插入链接）：`ai-apply-confirm` 才保存、`ai-apply-cancel` 字节不变、`ai-apply-copy` 仅复制；错误/空/越界/过期拒绝。
- **三套布局 + 自定义接口**：`workbench`（默认·阅读工作台：左树+预览+右链接/AI/大纲）、`reading`（沉浸阅读：隐藏左右/ribbon/tabs，居中阅读列 760）、`studio`（创作·AI：紧凑树+编辑/预览分栏+加宽 AI 栏）。`app_dir/layouts.json` 可改宽度/显隐/中栏模式/分栏比例/阅读宽并支持 `custom`；坏 JSON/未知值 clamp 回退；设置页可切换/调整/重置，命令面板可切三套；`docs/LAYOUT-CONFIG.md` + schema。
- **默认预览**：已有笔记默认以预览打开（`open_existing_in_preview` 默认 true），新建空白/每日笔记仍编辑；`⌘E` 切换。
- **虚拟视图 v1**：`vault/.runenote/views.json` 保存关键词/标题/文件夹/tags 查询；侧栏列出 saved views 并过滤结果（只读、不移动/建档）；设置页可打开/删除并显示路径；不生成软链接。
- 附带：`docs/layouts/` 三套 Elyx 静态稿；`docs/AI-ROLES-MODELS-2026-12-20.md`；`docs/EVAL-v0.4.0-2026-12-20.md`；`docs/QA-REAL-v0.4.0-2026-12-20.md`（真实 8126 篇库只读前后指纹一致、check-note 2.13s/1.06s）。
- 测试：**927 passed / 4 ignored**；check 0 warnings；`scripts/run-acceptance.sh` 全绿（297 秒，15 场景 + 插件 CLI 冒烟 + secret scan）。
- 发布与落机：tag `v0.4.0`（`33753e1`）；Release run `50641576184` success；assets sha Linux `e0941948…` / mac `c29b69ba…` / Windows `3f4a5d90…`；R2 latest.json sha `cb85f474…`。Hub 升至 0.4.0（旧二进制 `bin/runenote.bak-20261220-232946`）→ `/health` notes8033/seq8044/version0.4.0（数据未动）；omarchy/mac/P16 均 0.4.0（previous 0.3.10），config 备份 `config.json.bak-20261220-v040-ai-roles`；三端 AI 加 embedding `gemini-embedding-2` + vision `gemini-2.5-flash-lite`（地址/key 继承顶层 chat；`ai-config --check` 三端 exit 0，key 仅显示已配置长度）；P16 重启 0.4.0 pid 32660，扫描 8127 篇 649ms。

## v0.4.1 — 2026-12-20

- 补齐 setup/UI 入口：设置→AI→Embedding 区新增 **建立/重建相关笔记索引** 按钮（启用角色才显示；构建中显示 `processed/total` 进度与取消；空闲且已有索引时显示重置；禁用时显示提示）；`docs/PLAN` 中「按需重建 embedding 索引」现在用户可点。批量请求/免费额度/隐私/向量仅本机提示。
- 补齐虚拟视图 v1 新增表单：设置→虚拟视图区新增名称/关键词/文件夹/tags 输入 + **添加视图**（`.runenote/views.json` 持久化，成功后清空表单，错误 toast）；列表打开/删除保持；编辑已有视图暂仍手改 JSON。
- 验证：**929 passed / 4 ignored**；check 0 warnings；`scripts/run-acceptance.sh` 全绿（320 秒）。
- 发布与落机：tag `v0.4.1`（`2b485e7`）；Release run `50646737968` success；assets sha Linux `d9b213fd…` / mac `fb44bbd1…` / Windows `97fdf946…`；R2 latest sha `a450399b…`。Hub 升至 0.4.1（旧二进制 `bin/runenote.bak-20261221-001203`）→ `/health` notes8033/seq8044/version0.4.1（数据未动）；omarchy/mac/P16 均 0.4.1（previous 0.3.10），配置保留（chat/embedding/vision 三槽位、vault/sync 不变）；P16 重启 pid 15908，扫描 8127 篇 1044ms。

## v0.4.2 — 2026-12-21

- **修复大库「链接」页签卡顿**（真实 8127 篇库日志复现：`链接图重建 ... ms=17462`）：
  - 链接图改为**后台线程构建**（`request_links_build`/`poll_link_build` 经 `app::poll` 回收，200ms 唤醒进度；8k 库读盘 + 建图都不再阻塞 UI；完成前显示「正在后台建立链接索引…（可继续阅读，不会卡住）」）；小库（≤64 篇）与测试仍同步即时完成。
  - 停用 `open_note`/save 时的旧版 `vault::backlinks` 全库同步反链重算（新链接页签早已用 `LinkGraph`）；旧字段仅测试保留。
  - `LinkGraph`：trie `Vec` 线性子节点 → **Aho–Corasick**（失败/输出指针）+ 轻量 char hasher、无链接行快路径、无大写行 `Cow` 零分配、inline-code 按行一次计算；真实 8126 篇/90MB release 构建 8.9s→4.3s（读盘 4.5s 同步移入后台）。
  - 保存后旧图保留并显示「待更新 / 后台更新中…」+ 刷新改为后台重建，刷新期间不空白、不阻塞。
- 新增 `large_vault_link_build_runs_in_background_and_polls_in` 测试；全量 **930 passed / 4 ignored**；check 0 warnings；acceptance 全绿（352 秒）。
- 发布与落机：tag `v0.4.2`（`ea2c1ea`）；Release run `50656154644` success；assets sha Linux `f479b884…` / mac `5117aee1…` / Windows `1fad7eb0…`；R2 latest sha `cfe59229…`。Hub 0.4.2（旧二进制 `bin/runenote.bak-20261221-013748`，health notes8033/seq8044/version0.4.2，数据未动）；三端 0.4.2（previous 0.3.10；配置保留三槽位）；P16 0.4.2 pid 24484，扫描 8128 篇 445ms。

## v0.4.3 — 2026-12-21

### Agent 工具 + `runenote mcp-serve` v1

- 新增 stdio MCP 服务 `runenote mcp-serve [--vault <dir>] [--data-dir <dir>] [--access observe|allow-all] [--allow-tool <name>]...`，不打开窗口、不抢 GUI 单实例锁；支持 MCP 协议 `2025-06-18` / `2025-03-26` / `2024-11-05`，实现 `initialize` / `notifications/initialized` / `ping` / `tools/list` / `tools/call`；未知方法 `-32601`、未知工具/非法参数 `-32602`。
- 8 个工具（同一份 `Spec` + 严格解码 + handler，内置面板 v2 可复用）：`search_notes` / `read_note` / `list_notes` / `check_notes` / `list_conflicts` / `list_templates` / `preview_note_change` / `write_note`；`docs/mcp-serve.md` 与 `docs/AGENT-TOOLS-MCP-V1-2026-12-21.md`。
- 单一审批门：默认 `--access observe` 只允许 Read 工具；`--access allow-all` 才放开全部 Write，`--allow-tool <name>` 可逐个放行。`write_note` 强制 `base_sha` 乐观锁（写前复检）、`create:true` 只允许新建、原子写 0600；`.md` 白名单 + 拒绝绝对路径/`..`/隐藏组件/反斜杠。
- 限额与审计：单次成功输出 256 KiB、写入 8 MiB；每次已知调用写 `app_dir/agent-audit.log`（tool/kind/rel/ok/error/ms，0600，best-effort，不记 arguments/正文/key，整行 `log::redact`）。
- 真机验证：临时接入 Alma MCP 客户端列出 8 个工具，`read_note`/`search_notes`/`check_notes` 正常，`write_note` 在 observe 下被拒且不落盘（配置已恢复原样，未碰真实库）。

### 性能体检与修复

- Phase 1 免费模型 8 lane 体检（B1–B8，`docs/perf/` + `docs/PERF-AUDIT-2026-12-21.md`），Phase 2 7 条免费 lane 并行修复（`docs/PERF-FIX-2026-12-21.md`）：
  - `search_body`/`filter_notes` 去每行小写分配与 `Vec<char>` 分配（全库搜索分配 89MB→~1MB；标题过滤分配降两个量级）。
  - `state` 正文缓存信任扫描 mtime（热搜索 stat 8126→0）、quick/recent 去 O(N) 克隆、embedding 文本准备移后台、链接失效不重复建图；`compute_view_results` 改借用 `body_cache` + `views::apply_view_borrowed`（CJK 视图 1.2s→7–20ms，删除 90MB 克隆）。
  - AI 流式 O(n²) 克隆改增量 append + 尾增量消费（4MB 写线程 4.3s→~4ms；poll 不再整段克隆）。
  - `ai_confirm::preview_text` 前缀截断不 flatten 全 prompt；vision data URI 一次构建/user_message 移动值。
  - `EmbedIndex.by_rel` 索引 + 有界堆 top-k（8k×768 2.3×、entry 830×）；`links` 借用 frontmatter 去每篇两次 owned 切分（省 ~66MB 拷贝/次）。
  - `palette` 三个 overlay 关闭态 early-return、空查询命令表零分配。
- 遗留清理（`docs/PERF-FIX-LEFTOVER-2026-12-21.md`）：
  - 侧栏树 `Vault` 惰性 `TreeIndex` 预排序 + Recent 用 `NoteMeta.mtime`：8k 篇 Name 13.2ms→0.084ms / Recent 12.0ms→0.068ms，空闲帧无全库 stat。
  - 链接页 `RightPanelCache` 缓存 semantic/links/related（含索引/图版本失效）；8k×768 语义相关 147.7ms→0.16ms。
  - AI 消息渲染 `El` 缓存（内容+主题签名；流式末尾不缓存）；1.5MiB 回复 7.9s→29ms。
  - 查找栏 ASCII BMH + 非 ASCII 首字符候选、不克隆 draft + 内容哈希；1MiB 无命中 473.5ms→18.0ms。
  - 大笔记 preview key 只哈希实际渲染切片 + 总长度；5MB 未展开 11.07ms→0.422ms；`app.rs` poll 去无用 toast clone / `clone_from`；`flush_ai_chat` 未变化提前返回。
  - 新增 `scripts/wow-smoke.sh`（临时 vault 跑 `--version` / `check-note` / `layout` / MCP observe+allow-all，自动探测 `mcp-serve`）与 `docs/WOW-SMOKE-2026-12-21.md`；wow 基线冒烟 `SUMMARY|fail=0`。
- 已知限制：455KB 切编辑首帧 ~0.8–3s 的瓶颈在 rune 依赖内 TextArea 全量 shaping/layout，不在本层硬改；正文无索引/`pending` 摘要缓存/`scan_signature` 重复遍历留下轮。
- 验证：check 0 warnings；**995 passed / 8 ignored**；acceptance 247 秒全绿；guardrails OK。
- 发布与落机：tag `v0.4.3`（`ef42854`）；Release run `50763828695` success；assets sha Linux `c4253cad…` / mac `cf8d5cb8…` / Windows `12488be1…`；`check_release_assets.sh 0.4.3` 全过；R2 latest sha `f67b1d57…`（回读一致）。Hub 0.4.3（旧二进制 `bin/runenote.bak-20261221-171205`；health notes8033/seq8044/version0.4.3，数据未动）；三端 0.4.3（current=0.4.3 / previous=0.4.2，官方 sha 校验 + `--version` 通过，配置保留，未强杀运行中 GUI）。新 Windows exe 在 `wow` 冒烟全 PASS：`--version` / `check-note` / `layout` / `mcp-observe`（8 tools、write denied）/ `mcp-allow-all`（write ok），`SUMMARY|fail=0`。

## v0.3.7 — 2026-12-20

真实语料 bench + sync 软链接安全 + 粘贴反馈（小批，按日常随手用尺度）。

- **真实语料 bench**：新增 `scripts/bench-real-vault.py` + `docs/BENCH-real-vault-2026-12-20.md`；从 `~/notes` 只读硬链接 8,314 篇 / 88.4 MiB 到独立 `~/AlmaProjects/runenote-bench`（inode 一致 8314/8314，源 0 变化）；本地临时 Hub 首推 8,314 篇 **57.4 s**、无变更轮 **1.07 s**（serve 峰值 RSS 292MB，Hub 数据 94.7 MiB）；`check-note --all` 372.7ms/7.09s 两次；AI HTTP 冒烟用本地 magpie 免费模型 `bj-magpie/usa-magpie/openrouter/prime-intellect/intellect-4:free` HTTP 200 / 9.57 s / 正文非空；debug 0.3.6 headless home 10.0s / search 14.5s（release 0.3.5 的 headless 场景在本机超时，报告如实标注并说明仅 debug 场景数字）。
- **sync 软链接安全**：`sync::walk_syncable` 对齐 vault 扫描 #85：根 canonical、外部/坏软链接跳过不读、内部软链接跟随且 canonical visited 去重防环、路径按链接路径应用 `sync.ignore`；新增 9 个 symlink 测试（外部目录/文件、坏链、内部去重、循环等）；`docs/SYNC-DEPLOY.md §7.1`。
- **粘贴反馈**：`paste_image_bytes` 成功 toast 明确带 `assets/pasted-…` + 「切换预览 ⌘E 可看图」；编辑模式/未聚焦/预览模式均保证 editor.text、tab.draft、磁盘三处一致；编辑模式焦点回编辑器、光标在链接后；6 秒同图去重不变；新增预览模式粘贴测试等。
- 测试：**682 passed / 4 ignored**；`cargo check` 0 warnings；`scripts/run-acceptance.sh` 全绿（235 秒，15 场景 + 插件 CLI 冒烟 + secret scan）。
- 发布与落机：tag `v0.3.7`（`5c1e86e`）；Release run `50588943489` success；assets sha Linux `2388919d…` / mac `f66924bf…` / Windows `2b4f2c9c…`；R2 latest.json sha `f492aeb9…`。Hub 升至 0.3.7（旧二进制 `bin/runenote.bak-20261220-140748`）→ `/health` notes17/seq28/version0.3.7；omarchy/mac/P16 均 0.3.7（omarchy/mac previous=0.3.5，P16 previous=0.3.6）；mac/P16 sync seq28 skipped17 0 conflicts，omarchy seq28 skipped15（本地缺 `templates/daily.md`、`空.md`，见遗留）。新备份 `runenote-hub-20261220-140922.tar.gz` 经 hub-offsite.sh 上传 R2 回读 sha `3a0d3140…` 一致。

## v0.3.6 — 2026-12-20

窗口问题热修复：Windows 启动闪 cmd 窗 + 编辑器非焦点时图片粘贴静默无反应。

- **Windows 无控制台子进程（`src/winproc.rs`）**：`git`、`tasklist`、剪贴板 `cmd`/PowerShell、MCP 探测、插件子进程统一 `CREATE_NO_WINDOW`；修复启动扫描执行 `git rev-parse`（即使 vault 不是 git 仓库）与 stale lock 调 `tasklist` 时闪黑窗。
- **图片粘贴根兜底**：`root.on_paste_content` 不再在「Edit 标签打开」时无条件让给编辑器 hook；任何聚焦状态下都接住剪贴板图片，6 秒同图去重仍防重复交付；修复编辑器未聚焦（启动自动打开笔记/点过 AI 面板等）时 Ctrl+V 图片静默无反应。
- **测试**：新增 `winproc::tests::hide_console_accepts_a_command_on_every_platform` 与 `view::tests::pasting_an_image_with_unfocused_open_editor_still_saves_asset`；`cargo test` **672 passed / 4 ignored**；`cargo check` 0 warnings；acceptance 全绿（394 秒，15 场景 + 插件 CLI 冒烟 + secret scan）。
- **P16 快捷方式**：开始菜单 `RuneNote.lnk` 从旧 `RuneNote\launch-hidden.vbs` 指向 `RuneNote\bin\runenote-launcher.vbs`（与桌面/自启统一）。

- 发布与落机：tag `v0.3.6`（`b4459d6`）；Release run `50580199516` success；assets sha Linux `ccf2f2da…` / mac `6ce95e23…` / Windows `f3755f91…`；P16 已换装官方 0.3.6（bin sha `f3755f91…`，current=0.3.6 previous=0.3.5），开始菜单/桌面快捷方式均指向 `bin\runenote-launcher.vbs`；P16 实机隔离验证 0.3.6：编辑器未聚焦（启动自动打开笔记、无点击）时真实注册 PNG 剪贴板 + SendKeys Ctrl+V 成功生成 `assets/pasted-20261220-124132.png` 并写入 Markdown；0.3.6 仅先落 P16，omarchy/mac/Hub 仍 0.3.5，待用户确认后同步。

## v0.3.5 — 2026-12-20

基线：`cargo test` **670 passed / 4 ignored**；`cargo check` 0 warnings；`scripts/run-acceptance.sh` 全绿（228 秒，15 场景 + 插件 CLI 冒烟 + secret scan）。

- 发布与落机：tag `v0.3.5`（`e4433eb`）；Release run `50577630858` success；assets sha Linux `c85a2e2e…` / mac `20001bf6…` / Windows `9c377b11…`；`check_release_assets.sh 0.3.5` 全过；R2 latest.json sha `7f5dca90…`。Hub 升级 0.3.5（旧二进制 `bin/runenote.bak-20261220-115635`）→ health notes15/seq24/version0.3.5；三端升级 0.3.5（previous=0.3.4）；mac/P16 `0.3.4→0.3.5` 更新 E2E PASS；三端 sync 收敛 seq24 / 0 conflicts；最新备份 `runenote-hub-20261220-115756.tar.gz` 经 hub-offsite.sh 上传 R2 回读 sha `b935e924…` 一致；恢复演练 66 文件 sha256 与线上一致、临时端口 `/health` = notes15/seq24/version0.3.5。

### 性能 / 规模收口 + 插件生命周期

- **搜索内存优化（L1）**：`ensure_body_cache` 原地刷新，`refresh_search` 借用 `body_cache`（不再克隆全库 body），`search_body` 泛型化 + 标题 HashMap 去 O(n²) 查标题。8,000 篇 search 峰值 RSS **361MB → 281MB（−22%）**；时间在噪声内未宣称加速（`docs/PERF-v0.3.5-search.md`）。
- **Hub 大 vault 写入（L2）**：append-only `.runenote/journal.log`（每次 PUT/DELETE 追加 flush 后返回）+ 每 256 条/关闭折叠 `state.json`；history prune O(1)；accept 阻塞；delta 流式读取。500 篇首推 **31.6s → 6.5–7.0s**，2,000 篇 **200.8s → 24.7–30.9s**；崩溃/重启重放、state 损坏/缺失、torn journal、并发写、协议兼容测试（新增 11 常规 + 1 ignored；`docs/PERF-v0.3.5-hub.md`）。
- **sync 增量哈希（L3）**：manifest 记录 `sha256+size+mtime_ns`，仅在干净且精确匹配时复用；损坏/旧格式/时间戳/size 变化一律完整哈希；新增 15 测试（含同大小改动、mtime 回退、冲突、S3 mock、临时 Hub 三轮、`.bak`）。500 篇无变更轮 **1.8–2.4s → 58–95ms（−96–97%）**（`docs/PERF-v0.3.5-sync.md`）。
- **插件 remove（L4）**：`runenote plugins remove <id> [--dry-run] [--purge-data] [--json]`；默认保留 `plugin-data/<id>`，`--purge-data` 才删数据，symlink 不跟随/不越界，dry-run 零写入；新增 14 测试（plugins 61 passed）。
- **快捷记录 + 冲突清单（L5）**：`capture --clipboard`（mac pbpaste / Linux wl-paste/xclip/xsel / Windows PowerShell；`RUNENOTE_CLIPBOARD_CMD` 测试注入 + 超时/空/失败安全）；`runenote conflicts [--vault] [--json]` 只读列出 `.conflict-*`；`docs/QUICK-CAPTURE.md`；新增 capture 7 + conflicts 8 测试。
- 加强测试：总测试 **609 → 670**（+61），新增边界/失败/恢复/压力路径；验收见下方发布记录。

## v0.3.4 — 2026-12-20

基线：`cargo test` **609 passed / 3 ignored**；`cargo check` 0 warnings；`scripts/run-acceptance.sh` 全绿（15 场景 + 插件 CLI 冒烟 + secret scan，336 秒）。

- 发布与落机：tag `v0.3.4`（`9c457cc`）；Release run `50538843423` 成功；assets Linux `b76b744f…` / mac `dd957f6c…` / Windows `769485af…`；`check_release_assets.sh 0.3.4` 全过；R2 latest.json sha `a3d50bf4…`。Hub 与 omarchy/mac/P16 均升级 0.3.4（Hub health notes15/seq24/version0.3.4）；mac/P16 `0.3.3→0.3.4` 更新 E2E PASS；三端 sync 收敛 seq24 / 0 conflicts；最新备份 `runenote-hub-20261220-050614.tar.gz` 由 `hub-offsite.sh --apply` 上传 R2 并回读 sha `e9195dfa…` 一致；`runenote-hub-offsite.timer` 每日 03:40 已启用。

### 真实使用 / 规模 / 插件实战

- **大 vault 基准**：`scripts/bench-vault.py` + `docs/BENCH-v0.3.4.md`（8,000 篇 / 86.8MB 合成 vault 实测）：headless home 首帧 7.6–9.4s、search 首帧 9.6–12.7s / 峰值 RSS 361MB（搜索 body 克隆偏重）、`check-note --all` 6.36s；本地 Hub 500 篇首推 29.7–38.1s（`state.json` 每篇重写呈超线性）、no-op 2.1s；8000 篇 Hub 同步按成本外推 8–10min 已诚实标 skipped。这些是下一轮优化候选，本批不改核心。
- **AI-first 协议接入 AI 面板**：按当前笔记 frontmatter `kind` 自动追加对应 AI 指令（report/ledger/checklist 等，未知/note 不加）；AI 面板新增「检查笔记」（调用 `check::check_text` 规则生成检查/补全 prompt）与「导出对话」（写普通 Markdown `AI对话/<stem>.md`，同名加时间后缀不覆盖，可同步/可带走）。
- **插件安装 + 真实发布**：新增 `runenote plugins add <dir> [--dry-run] [--enable] [--force] [--json]`（校验 plugin.json、安全复制、拒绝符号链接/覆盖，--force 原子替换、保留 plugin-data）；`edgeever-publish` 升级 0.2.0（参数校验、--dry-run/--version、tags 修正、错误 JSON）并真实发布验证：`runenote plugins add` + `publish` 成功写入 EdgeEver `05-模型与网关`（memo `memo_74d5b521452746ada6051a5c49085e29`），重复发布按标题幂等跳过。
- **R2/S3 图片镜像脚本**：`scripts/deploy/assets-mirror.py`（Python 标准库、自写 SigV4、`push/pull`、dry-run、白名单/8MiB/路径安全、size/sha 跳过、pull 冲突不静默覆盖；manifest 只在 app_dir/plugin-data）+ 34 个本地 mock 单测；`docs/ASSETS-REMOTE.md` 用法/回滚/限制。不修改 Markdown，不真实写 R2。
- **备份/恢复自动化**：`scripts/deploy/hub-offsite.sh`（从 fnos-02 取最新备份 → R2 `notes-backup/runenote-hub/` → 回读 sha 校验；`install-timer` 每日 03:40）已 --apply 验证并安装 timer；`scripts/deploy/hub-restore-drill.sh` 在 NAS 经 ssh 恢复最新备份、65 个文件 sha256 与线上逐一一致、临时端口 `/health` 与线上一致（notes15/seq24/0.3.3）。

## v0.3.3 — 2026-12-20

图片粘贴修复版（真实剪贴板验证发现）：同一张剪贴板图片可能被平台重复投递两次，导致生成两个 `assets/pasted-*.png` 并把两个 Markdown 链接嵌套写坏。

- 编辑器聚焦时由 `TextArea.on_input_paste` 独占图片粘贴，root `on_paste_content` 不再重复处理；
- `paste_image_bytes` 增加 6 秒内相同图片 sha256 幂等去重（重复投递安静消费，不多写文件/不重复插入）；
- 新增单测 `duplicate_image_paste_is_deduped_within_window`；mac 隔离实例真实系统剪贴板 PNG 粘贴实测：只生成 1 个 `assets/pasted-YYYYMMDD-HHMMSS.png`，Markdown 链接完整（`![pasted image](assets/...)`）；
- `scripts/gui-smoke/macos-update-e2e.sh` 下载阈值从写死 >50MiB 改为 >20MiB（mac 资产约 43MiB，旧阈值会误判超时）；`scripts/gui-smoke/p16-update-e2e.ps1` helper 的 `$error` 变量改名 `$helperError`（避免 PowerShell 只读自动变量冲突）。

基线：`cargo test` **592 passed / 3 ignored**；`cargo check` 0 warnings；`scripts/run-acceptance.sh` 全绿（15 场景 + 插件 CLI 冒烟 + secret scan，275 秒）。

- 发布与落机：tag `v0.3.3`；Release run `50533462580` 成功；`check_release_assets.sh 0.3.3` 全过；R2 `runenote-release` 同步（latest.json sha `fbb2e846…`）；生产 Hub 与 omarchy/mac/P16 全部升级到 0.3.3；mac/P16 更新 E2E（0.3.2→0.3.3）PASS；三端同步收敛 `seq=24`（0 upload/0 download/0 conflicts）；真实附件 `assets/sync-check-20261220.png` 三端 sha `64c296a2…`；mac 真实剪贴板 PNG 粘贴只生成 1 个 `assets/pasted-20261220-041147.png` 与 1 条完整 Markdown。

## v0.3.2 — 2026-12-20

基线：`cargo test` **591 passed / 3 ignored**；`cargo check` 0 warnings；`scripts/run-acceptance.sh` 全绿（15 场景 + 插件 CLI 冒烟 + secret scan，263 秒）。

### 稳定收口与新能力（v0.3.2）

- **AI 写回与选区动作**：AI 面板助手消息可「追加到笔记」（追加到当前 tab draft、标 dirty、保存、toast；无笔记/空回答/错误安全处理）；编辑器右键选区菜单可「问 AI」（预填选区上下文，用户确认后发送）与「插入旁注块」（普通 Markdown 引用块 + `旁注：`）；旁注不新增数据模型/存储/同步类型。
- **图片粘贴 + 预览**：剪贴板图片粘贴保存到 `vault/assets/pasted-YYYYMMDD-HHMMSS[-n].png`（PNG 校验、≤8 MiB、原子写、短临时名），插入标准相对 Markdown `![pasted image](...)`；预览用 rune-kit `Markdown::images` 渲染本地图片（只允许 vault 内相对路径，拒绝 URL/越界/隐藏目录，缺失走 missing glyph，不联网）。
- **图片附件同步**：Hub + S3 同步支持 `assets/**` 下 png/jpg/jpeg/gif/webp（≤8 MiB、白名单、拒绝 `..`/隐藏/冲突名）；Hub `GET /api/notes` 默认只返回 `.md`（旧客户端兼容），新客户端带 `include_assets=1`；附件冲突副本本地保留不上传，`hub_delete=false` 删除保守；S3 兼容 R2 端点。
- **check-note 协议**：`runenote check-note [--vault] [--json] [--all | <rel>...]` 按 frontmatter `kind` 输出证据/回滚/未勾选项等提示，只提示不阻止；未知 `kind` 当 note；文件缺失/参数错非 0，正常 0。
- **recipe 与文档**：`examples/plugins/competitor-analysis`（竞品分析 recipe：模板+prompt+字段约定）、`examples/plugins/model-tracking`（模型追踪 recipe：model / model-watch 模板 + prompt）、`docs/recipes/marginalia.md`（旁注 Markdown 约定）；`docs/ROADMAP.md`（总路线/三面红旗/非目标）、`docs/PRODUCT-COMPARISON.md`（产品对比）、`docs/ASSETS-REMOTE.md`（R2/S3 同路径镜像方案，不改 Markdown 链接、不实现独立上传命令）、`docs/AI-FIRST-PROTOCOL.md`。
- **安装器稳定性**：macOS/Linux 的启动器也改为每次读 `bin/current`（与 Windows VBS 一致），自动更新后快捷入口/自启无需重装仍启动当前版本；旧静态路径版本重跑一次安装脚本即可。
- **运维验证**：生产 Hub 备份恢复演练通过（最新备份恢复到临时目录，54 个文件 sha256 与线上逐一匹配，临时端口恢复 Hub `/health` 正常，不动线上 8787），备份副本上传 R2 `notes-backup/runenote-hub/` 并回读 sha 一致。

### 此前未发布的 2026-12-20 生产同步落机

- **快捷记录 CLI**：`runenote capture [--vault <dir>] [--file <rel>] [--json] [text...]`（无窗口；无 text 时读 stdin；默认追加到 `Inbox/YYYY-MM-DD.md`，原子写、拒绝越界 `--file`、多行缩进、JSON 输出；14 个单测）。
- **生产 Hub 部署脚本**：`scripts/deploy/hub-nas.sh`（install/upgrade/status；默认 dry-run；备份旧二进制、token 0600 不打印、systemd user unit、健康检查、回滚提示）；`scripts/deploy/hub-backup.sh`（backup/restore/install-timer；cp 快照 + tar 校验 + 保留 N 份 + 原子恢复 + 每日 timer）。
- **安装/自启脚本 v2**：Windows 改生成 `runenote-launcher.vbs`（UTF-16LE；读 `bin\current` 启动当前版本、无控制台），快捷方式与 `RuneNoteAutostart` 均走 `wscript.exe //B`；`windows.ps1` 补 UTF-8 BOM 以兼容 PowerShell 5.1；macOS `macos.sh` 新增 `--sync-timer`（`com.runenote.sync` LaunchAgent，每小时）；Linux 提示改为 0.3.1+ 已含 `sync`。
- **更新 E2E 工具化**：`scripts/gui-smoke/p16-update-e2e.ps1`（隔离 AppDir、完整下载等待、状态栏芯片相对坐标、结果 JSON、进程清理；已补 BOM）与 `scripts/gui-smoke/macos-update-e2e.sh`（bash 3.2 兼容、`alma cu` 点击、结果 JSON）；`docs/GUI-TESTING.md` 增补「更新 E2E 自动化」。
- **文档**：`docs/SYNC-DEPLOY.md`（生产 Hub/备份/三端配置/验收/回滚/安全 + 2026-12-20 实际实施与验证记录）；`docs/serve-hub.md` 生产部署入口；`docs/INSTALL.md` 同步 Windows VBS/mac `--sync-timer`。

### 生产部署实测（2026-12-20）

- NAS fnos-02 生产 Hub `10.126.126.9:8787` 运行官方 v0.3.1（sha `9a9d44b0…`），`runenote-hub.service` active，`runenote-hub-backup.timer` 每日 03:20 保留 14；测试 Hub 8790 未动。
- 三端接入生产同步并落机：omarchy `.desktop` + hourly systemd sync timer；mac `~/Applications/RuneNote.app` + `com.runenote.{autostart,sync}` LaunchAgents，vault 迁至 `~/RuneVault` 规避 launchd TCC 对 `~/Documents` 的阻塞；P16 VBS 无黑窗启动器 + 快捷方式 + `RuneNoteAutostart` 实测拉起 0.3.1。
- 跨端验证 `Inbox/2026-12-20.md` 三端 sha256 一致（`b5f46256…`）；Hub 10 篇 / seq 12，P16 收敛后同步 0 上传 0 下载 0 冲突（本地保留 4 个冲突副本，Hub 无 conflict 文件）。

## v0.3.1 — 2026-12-19

基线：`cargo test` 524 passed / 3 ignored；`scripts/run-acceptance.sh` 全绿（15 场景，261 秒）。

### 日用化迭代

- **Windows GUI 子系统**：`src/main.rs` 加 `#![cfg_attr(all(windows, not(test)), windows_subsystem = "windows")]`，桌面/快捷方式/更新器启动不再弹控制台黑窗；CLI 输出在重定向/管道下保持正常（交互终端需重定向，文档已说明）；release CI 增加 PE Subsystem=2 守卫；不引入 unsafe。

- **超长文件名原子写修复**（真实 NAS 同步测试发现）：vault/Hub 原子写临时名改为不算目标 basename 的固定短名 `.runenote-tmp-<pid>-<seq>-<nanos>`；旧 `.tmp-*` 清理仍兼容；240+ 字节中文文件名保存与 Hub PUT/GET/DELETE 有回归测试。
- **AI 对话持久化**：`app_dir/ai-chats.json`（0600 原子写，每篇 200 条上限）按当前笔记保存；启动/切笔记恢复、清空仅删当前条目、损坏/缺失容错、改名迁移。
- **查找替换**：`⌘F` 查找条新增替换输入、替换当前、全部替换（空替换=删除、Unicode 边界安全、dirty 保存照旧）。
- **文件树/移动**：文件树「折叠全部」；笔记菜单「移动到文件夹…」带目标目录选择（同名/非法/不存在拒绝，dirty 先保存，不覆盖）。
- **日常小项**：新建笔记可按首个 H1 自动命名（默认关）；预览外链 hover 记录目标 URL；Telegram 发笔记头带标题/路径/字数；Git 历史行复制完整 SHA；`search.max_hits` 设置页输入（clamp 1..=1000）。
- **三端快捷入口/自启**：`scripts/install/{macos.sh,windows.ps1,linux.sh}`（默认 dry-run）生成 `.app`/快捷方式/`.desktop` 与可选 LaunchAgent/AtLogOn/systemd timer；见 `docs/INSTALL.md`。
- **无窗口 `runenote sync`**：`runenote sync [--vault <dir>] [--json]`，复用 Hub/S3 同步实现与 `sync-state.json`/`hub_seq` 游标；摘要输出、错误非 0，可被启动器/定时器调用。

## v0.3.0 — 2026-12-19

基线：`cargo test` 475 passed / 3 ignored；
`scripts/run-acceptance.sh` 全绿（15 场景）。

### v0.3.0 收尾批（2026-12-19）

- **同步**：`sync.ignore` 覆盖 Hub 模式（本地不推送、远端不拉取、删除/tombstone 不传播，manifest 清陈旧条目；S3 行为不变）。
- **窗口**：记住并恢复窗口大小/位置（`window.x/y/w/h`，旧 config 兼容，多显示器/拔屏 work-area 钳制；`on_placement` 防抖写回）。
- **UI 可发现性**：状态栏云/Git/主题 chip hover 完整状态；Esc 统一逐层关闭浮层（不误关编辑器）；空 vault 首屏「新建第一篇笔记」CTA；长标签标题省略 + hover 全名。
- **性能**：预览按 `(rel, mtime, width, theme, …)` 缓存并在编辑/删除/刷新/切 vault/主题字号变化失效；文件树默认前 500 行 +「显示更多」；增量分帧扫描 +「扫描中… 已 N 个文件」进度；扫描日志 `scan N notes in M ms`。
- **健壮性**：原子写临时名随机化（兼容旧清理规则）；崩溃提示带日志完整路径 + 命令面板「打开应用数据目录」；正常重载/刷新不再写日志噪声。
- **发布**：`release.yml` 支持 `workflow_dispatch` 的 `publish=false`（仅构建三端 + 打包 dist artifact，不创建 GitHub Release；tag push 行为不变）；`docs/RELEASE-CHECKLIST.md` 增加 RC 预发布/真机验收流程。

### 应用图标

- 新增 `assets/icon.png`（512×512，Kubai Icons `book-sparkle`，MIT）；GUI 启动前调用 `rune::set_app_icon`，用于 macOS Dock、Windows 标题栏/任务栏、Linux 窗口图标。

### AI-first 文本协议与模板

- **frontmatter `kind`**：9 个内置模板（`report` / `ledger` / `daily` / `decision` / `checklist` / `handoff` / `runbook` / `lesson` / `glossary`），未知或缺失按 `note` 处理；模板自带 `status: draft`、`date: {{date}}` 等骨架。
- **模板发现顺序**：`vault/templates/<name>.md` > `app_dir/plugins/<id>/templates/<name>.md` > 内置模板。
- **模板 CLI**：`runenote template list|show|new`；`new` 支持 `--title` / `--out` / `--vault` / `--json`。

### 插件协议 v1

- **目录即插件**：`app_dir/plugins/<id>/plugin.json` 必需，可选 `README.md` / `templates/` / `prompts/`；私有配置与状态在 `app_dir/plugin-data/<id>/config.json`，启停记录在 `app_dir/plugins.json`（`enabled` / `bindings`）。
- **三种类型**：`recipe`（模板 + 提示词，无运行入口）、`publish`（发布一篇笔记）、`command`（CLI 动作）。
- **子进程 JSON stdio**：`command` 是参数数组、不走 shell，cwd 为插件目录；stdin 输入 JSON，stdout 最后一行返回结果 JSON，stderr 作为日志；环境变量带 `RUNENOTE_APP_DIR` / `RUNENOTE_VAULT` / `RUNENOTE_PLUGIN_ID` / `RUNENOTE_PLUGIN_DATA_DIR` / `RUNENOTE_PLUGIN_API=1`。
- **权限声明**：`vault.read` / `vault.write` / `net` / `process`，在设置页展示（只是声明与展示，不是 OS 沙箱）。
- **timeout / dry-run**：默认 30s，`timeout_secs` 可覆盖（上限 3600）；`--dry-run` 只预览、不真正发布。
- **config 覆盖**：manifest 的 `config` 默认值被 `plugin-data/<id>/config.json` 覆盖后，作为 stdin 的 `config` 传给插件。

### CLI 与界面

- **插件 CLI**：`runenote plugins list|validate|test|enable|disable|run` 与 `runenote publish <id> <note-path>`；`list` / `validate` / `test` / `run` / `publish` 支持 `--json`，`--vault` 可全局或子命令后给。
- **设置页**：新增「插件」分区，列出 id / 版本 / 类型 / 权限 / 可编辑配置，可启停、刷新并显示清单错误。
- **headless**：新增 `plugins` 场景；acceptance 现为 15 个场景。

### P3 使用体验

- **`runenote init [--vault <path>] [--json]`**：幂等创建 vault、`templates/`、欢迎/使用说明与默认 config（不覆盖已有内容，不写密钥）。
- **插件配置可编辑**：设置页插件卡片按 `plugin.json` 的 `config` 字段生成输入框，「保存配置」持久化到 `plugin-data/<id>/config.json`（string/number/boolean/json 类型解析，保留未知 key，原子 0600 写，损坏文件不覆盖，解析失败不写入）。
- **MCP / Skills 自动重载**：窗口回前台时按 `mcp.json` 与 `skills/` 树签名检测外部改动并重新加载（含选中 skill 被删后的安全清空），不用重启。
- **AI 错误可操作化**：401/403、429、404、5xx 与超时/连接失败给出中文下一步提示，同时保留 HTTP code 与截断后的原始详情；测试连接错误同样适用。
- **全局 `--vault`**：`runenote --vault <V> init|template|plugins|publish …` 与子命令后置写法都可用，不再误入 GUI。
- **CLI `--json` 统一**：模板 / 插件 / init 的参数错误在 `--json` 下输出 `{"ok":false,"error":"…"}` 并非 0 退出；`plugins enable/disable` 支持 `--json`。
- **剪贴板新建 `⌘⇧V`**：命令面板 / 快捷键读取剪贴板纯文本，按 `# ` 标题或首行派生文件名（重名自动 `-2`/`-3` 不覆盖），写入 vault 根目录并打开。
- **复制当前笔记**：命令面板新增「复制当前笔记 Markdown」，优先当前编辑器缓冲、否则读磁盘。
- **关于页**：新增「打开应用数据目录」「打开 Vault 目录」按钮。
- **Syncthing**：扫描自动忽略 `*.sync-conflict-*` 冲突文件（`.stfolder`/`.stversions`/`.trash` 等点目录原本已忽略）。

### #44 / #45 快速切换与搜索历史

- **⌘O 空查询列最近笔记**：`AppState` 新增最近打开笔记列表（最多 5 条，最新在前，只保留 vault 中仍存在的 rel，在 `open_note` 与 tab 切换后更新）；快速切换空查询时优先展示最近 5 篇，非空查询保持全库模糊搜索；渲染与键盘导航共用 `quick_open_matches`，避免选中索引错位。
- **搜索历史**：`SearchState` 新增最近 5 条搜索查询历史（session 级，提交时记录，trim 去重、最新在前、空串忽略）；搜索框为空时在下方展示可点击的最近搜索 chips，点击填入并立即执行搜索，无历史时不显示。

### 8-lane 优化批次（2026-12-19）

- **发布 / CI**：Linux release 构建加 GLIBC ≤ 2.35 守卫（忽略 definition 段与 GLIBC_PRIVATE，非数字 GLIBC_ABI_* 视为过新失败）；`[profile.release] strip = "symbols"`；CI 校验 `Cargo.toml` 版本出现在 CHANGELOG；新增 `docs/RELEASE-CHECKLIST.md` 与 `scripts/check_release_assets.sh`（匿名校验 checksums/latest.json/三端资产，支持 HEAD 回退 Range 206）。
- **Hub (`runenote serve`)**：`/health` 补 `notes`（保留 version/seq）；PUT body 上限 8 MiB，超限 413 且不改 state（Content-Length 与 chunked 都限制）；token 比较改 SHA-256 固定摘要常量时间；新增 `--token-file <path>`（与 `--token` 互斥，优先级与错误脱敏有测试）；鉴权日志不回显 token；SSE 开头写 `retry: 3000`。
- **MCP**：`app_dir/mcp-state.json` 持久缓存上次测试摘要（ok/tools/elapsed_ms/tested_at，不含 env/token/stderr/command），启动/重载自动恢复、完成测试写回、删除 server 后 prune；卡片副标题显示 `command + args` 80 字符截断预览。
- **同步 / Git**：同步设置页顶部显示上次失败摘要 + 「复制错误」；`sync-state.json` 原子写并保留 `.bak`；`git init` 缺 `.gitignore` 时自动写 `.runenote/` 与 `*.conflict-*`。
- **安全 / 隐私**：`log::redact` 覆盖 `RUNENOTE_*` 值与 ≥32 位 hex token；Unix 私有文件写入后强制 0600（含已有 0644 文件）；加载 config/mcp 时发现权限过宽自动收紧并记录脱敏日志；vault 扫描跳过指向 vault 外/无法解析的 symlink（含循环链接防护）。
- **更新**：manifest/资产下载对 5xx/超时/连接失败重试一次（4xx 不重试）；更新前清理 `bin/` 旧版本（保留 current/previous/最近 2 个/运行中版本）；下载前检查可用磁盘 ≥ 2× 资产大小（Unix 用 `df`）；About 显示本次会话上次检查时间。
- **快速切换 / 搜索**：⌘O 空查询列最近 5 篇（session 内去重、缺失自动 prune）；搜索提交记录最近 5 条历史并在空查询时展示可点击 chips。
- **文档 / 工程**：README 加 Release/CI/License 徽章、15 张 `out/` 截图总览与启动注意事项；AGENTS 补 hub/log/instance/plugins/templates/init 模块地图；新增 `justfile`（check/test/acceptance/scene/hub-local）。

### 下一轮 8-lane 优化（2026-12-19）

- **编辑**：`⌘F` 当前笔记查找条（输入框、命中 `当前/总数`、上一个/下一个、Enter/Shift+Enter、Esc、切换笔记清理；真实设置选区，`TextArea` 无滚动定位 API 时按行高近似滚动）。
- **AI 面板**：reasoning 折叠/展开/复制（只复制 reasoning 原文）；测试连接显示耗时（成功/失败）；复制当前对话 Markdown（`## User` / `## Assistant`，空对话不写剪贴板）；temperature 预设 `0.2 / 0.7 / 1.0`；可选历史预算提示。
- **同步 / Git**：`sync.ignore` glob（`*`/`?`/`**`，上传/下载/删除统一过滤；非空模式不崩溃）；同步摘要附耗时/速度/字节；S3 测试连接显示对象数/首 key/权限提示；`sync.interval_minutes` 定时自动同步（默认关、不重叠/失败退避）；`RUNENOTE_TG_BOT_TOKEN` 优先于 config；Git 历史复制等既有能力保持。
- **Vault / 搜索**：反链仅右侧面板激活时计算；正文搜索跳过 >1MB 文件（标题仍可搜）；启动/刷新清理 >1h 的 `.tmp-*` 原子写临时文件；`search.max_hits`（默认 100，1..=1000）；body cache 刷新时回收已删除笔记。
- **设置 / 快捷键**：`⌘+`/`⌘-`/`⌘0` 调字号（10–28，持久化）；同步模式徽标 `Hub / S3 / 未配置`；`⌘1/2/3` 切换右侧 AI/大纲/反向链接；每分区「恢复此分区默认」+ 5 秒二次确认（只重置配置/未保存插件草稿，不删 vault/插件数据）。
- **插件安全**：敏感权限插件首次启用需在设置页确认（列 id + 权限，取消不启用；CLI enable 保持显式动作）；插件执行写脱敏审计 `plugin-audit.log`（时间/id/action/dry_run/ok/错误摘要，不含 env/token/正文，256KiB 轮转）；`plugins config get|set <id> …` JSON/非 0 错误。
- **文档 / 验收**：`docs/serve-hub.md` 补 `--token-file`、`/health`、8MiB/413、SSE retry、日志脱敏与 systemd/curl 示例；`scripts/run-acceptance.sh` 末尾总耗时 + `--fast`（跳截图但保留 check/test/CLI 冒烟/密钥扫描）；`docs/GUI-TESTING.md` 与 `scripts/gui-smoke/{README, macos.sh, p16-smoke.ps1, REPORT-template.md}` 固化 computer-use + TailRemote/Motty MCP 的 GUI 冒烟；README 徽章/15 张截图总览/justfile；AGENTS 模块地图更新。

### 参考插件与文档

- **`edgeever-publish`**（publish）：通过 EdgeEver MCP 写入 notebook；dry-run 不联网不需要 token；按标题幂等（已存在则跳过）；token 只从 `EDGEEVER_TOKEN` 或 `~/.config/alma/secrets/edgeever.env` 读取，不打印。
- **`competitor-analysis`**（recipe）：`report` 模板 + 竞品分析提示词，无 `command`、无权限。
- **`docs/recipes/*`**：竞品分析、变更台账、故障复盘三页配方 + `docs/recipes/README.md` 索引。
- **`fixtures/plugins/demo-*`**：recipe / publish / command 三类测试插件。

### 验证

- `cargo test`：430 passed / 3 ignored。
- `scripts/run-acceptance.sh`：全绿（15 场景）。

## v0.2.1 — 2026-12-19

- Fix single-instance lock on macOS/Windows: a leftover `lock` file from a force-killed process no longer blocks startup for 12 hours; the PID is checked with `kill -0` (Unix) / `tasklist` (Windows).
- Test-only: the L4 git test configures a local `user.name` / `user.email` in its temp repo, so it passes on CI runners without a global git identity.

## v0.2.0 — 2026-12-19

86 条改进一次收口（清单剩余项，分组与 `docs/PLAN-v0.2.0-max-parallel-2026-12-19.md`
一致），外加 `runenote serve` 同步中心。基线：`cargo test --bin runenote` 255 passed
(v0.1.2: 106)，`cargo check --bin runenote` 0 warnings；版本号 `0.2.0`。

### 核心：Vault / 编辑器 / 搜索 / 每日笔记 / 性能（L1）

- **搜索**（#4）：正文搜索支持多词 AND；命中片段围绕关键词居中显示。
- **搜索排序**（#3）：标题搜索打平时按修改时间（mtime）排序。
- **搜索上限**（#75）：命中达到 100 条即提前结束扫描，大 vault 不再卡。
- **原子保存**（#6）：写入改成「临时文件 → rename」，写失败不会毁掉原文件。
- **Wikilink**（#7）：`[[标题#小节]]` 直接跳到对应标题。
- **外部链接**（#5）：点击不再无反应，给出复制链接 / 提示的处理。
- **编辑体验**（#10）：编辑器字号、行高可在设置里调。
- **会话恢复**（#14）：记住上次打开的笔记与标签。
- **每日笔记**（#11）：模板支持 `{{time}}` / `{{weekday}}` 占位符。
- **每日笔记翻页**（#12）：可跳到上一天 / 下一天。
- **文件命名**（#9、#89）：清理 Windows 非法字符，并过滤 `CON`/`PRN`/`NUL` 等保留名。
- **命令面板**（#13）：补「复制 wikilink」「删除当前笔记」「在文件夹中显示」三项。
- **大笔记预览**（#72）：超过 200KB 的笔记预览截断，并提供「查看全文」。
- **统计开销**（#73）：词数 / 字数只在保存时计算，输入不再卡顿。
- **扫描排除**（#74）：vault 扫描忽略 `target/`、`vendor/`、`dist/`。

### AI 面板（L2）

- **temperature 可配**（#16）：设置 → AI，或 `config.json` 的 `ai.temperature`。
- **推理内容**（#17）：`reasoning_content` 单独分块展示，不和正文混在一起。
- **空回复提示**（#18）：`content` 为空且 `finish_reason=length` 时明确提示 `max_tokens` 用尽。
- **超时**（#19）：连接 10s、读取 90s，不再无限等待。
- **失败重试**（#20）：重试时保留上一条 prompt，不用重新输入。
- **历史裁剪**（#21）：只发送最近 12 条或 24k 字符，长对话不再撑爆上下文。
- **用量显示**（#22）：请求 `include_usage`，显示 tokens 与耗时。
- **模型列表**（#23）：`/models` 结果做成下拉，点一下就能选模型。
- **Skills 长度上限**（#24）：拼进系统提示词总长超过 20k 字符时截断并提示。
- **复制回复**（#25）：AI 回复加复制按钮。
- **附加笔记截断**（#26）：附加的当前笔记过长时截断并提示。

### MCP + Skills（L3，#29–#36、#39–#46）

- MCP：测试连接时显示「测试中」状态；支持「全部测试」；显示上次测试耗时 ms；工具名以 chips 展示；服务器 `name` 去空格并去重；支持 `cwd` 字段；粘贴 JSON 批量导入；一键打开配置目录。
- Skills：全部启用 / 全部停用；可改 slug；整个目录批量导入；显示启用数与总字符数；system prompt 预览弹窗；已启用的排前面；复制路径 / 打开目录；中文名用 hash / 时间戳生成 slug。

### 同步 / Telegram / Git（L4，#48–#70）

- **S3 同步**：4 并发上传 / 下载；XML entity 解码；同步进度；可取消；失败重试一次；prefix 规范化；相对时间显示；最近 5 条同步日志；`.MD` 大写后缀识别；删除同步可选（默认关）；manifest 清理。
- **Telegram**：超过 3900 字自动拆条；发送失败重试 + 错误提示；快捷键发送当前笔记；请求超时 10s；「测试发送」调 `getMe` 显示 bot 名；60s 内的同类事件合并。
- **Git**：一键 `git init`；commit 模板可配；缺 `user.name` / `user.email` 时给出提示；状态栏短 SHA 可复制；自动提交防抖可配；最近 5 条 commit 弹窗。

### UI / UX / 稳健性（L5）

- **首帧**（#71）：先画界面壳，vault 扫描挪到 `on_ready`，启动不再白等。
- **外部修改**（#76）：回到前台时检测磁盘上的外部改动并刷新。
- **文件树排序**（#8）：可切换为按最近修改排序。
- **新建笔记**（#78）：自动聚焦到编辑器。
- **右键菜单**（#79）：复制 wikilink / 文件路径。
- **标签页右键**（#80）：关闭其他、移到右侧。
- **搜索空结果**（#81）：给出空状态与清空按钮。
- **专注模式**（#82）：`⌘/Ctrl+\` 隐藏侧栏，只留编辑区。
- **快捷键一览**（#83）：快捷键速查弹窗。
- **状态栏**（#84）：显示上次保存时间。
- **日志**（#85）：写入 `app_dir/runenote.log`，1MB 滚动。
- **脱敏**（#86）：日志与 toast 里的 `api_key` / token 自动打码。
- **config 原子写**（#87）：`config.json` 同样是「临时文件 → rename」。
- **单实例锁**（#88）：重复启动不会开出第二个编辑同一 vault 的进程。
- **panic 处理**（#90）：panic 写入日志，下次启动提示上次异常退出。

### 工程 / 发布 / CI（L6）

- **CI clippy**（#91）：新增 clippy job，只记录 warning 数（首测 34；合并 v0.2.0 后 47，`cargo clippy --bin runenote`），暂不卡合并。
- **格式化配置**（#97）：新增 `rustfmt.toml` 与 `.editorconfig`。
- **协作模板**（#98）：`.github/ISSUE_TEMPLATE/`（bug / feature）与 PR 模板。
- **Windows CI**（#99）：CI 增加 windows-latest job，x64 上 `cargo check` / `cargo build` / 编译测试目标。
- **许可证清单**（#100）：`THIRD_PARTY_LICENSES.md` + `scripts/gen_third_party_licenses.sh`（由 `cargo metadata` 生成，169 个第三方 crate，CI 校验是否过期）。
- **文档**：README（中 / 英）、AGENTS 测试基线（≥150 passed）、`scripts/run-acceptance.sh` 新增 `keys-help` / `focus-mode` / `search-empty` 场景。

### `runenote serve` 同步中心（Track S）

- 同一个 `runenote` 二进制新增 `runenote serve --bind 127.0.0.1:8787 --data <dir> --token <token>`（token 也可用 `RUNENOTE_HUB_TOKEN`）：无窗口 HTTP 服务，`/api/*` 与 `/events` 走 Bearer token 鉴权（`/health` 开放）。
- 服务端只做 vault 文件 + 权威 `seq` 变更日志（`.runenote/state.json`）+ `.runenote/history/<seq>/` 快照；`GET /events?since=seq` 走 SSE 实时通知；`PUT/DELETE /api/note?path=` 原子写/墓碑，默认保守不传播删除。
- 客户端：设置 → 同步新增 Hub URL / Hub Token / 传播删除（`sync.hub_url` 非空即走 Hub 模式；`RUNENOTE_HUB_TOKEN` 可覆盖），按 `since=seq` 拉取差异、sha 比较推送本地修改，冲突仍生成 `*.conflict-*` 副本并排除同步（`sync.hub_delete` 默认关）。
- 不做网页端、多账号或用户体系；协议与数据格式见 `docs/serve-hub.md`。

## v0.1.2 — 2026-12-18

Pre-publish demo polish:

- AI: `max_tokens` is configurable (config.json + Settings → AI, default 4096);
  default AI base URL/model are now neutral (`https://api.openai.com/v1`, `gpt-4o-mini`).
- MCP: unknown fields in `mcp.json` (e.g. `type`, `url`, `headers`) are preserved on save;
  failed connection tests now include the last 5 stderr lines.
- Skills: frontmatter block scalars (`>` / `|`) parse into full descriptions; `skills/<slug>/SKILL.md`
  folders are scanned and edited in place alongside flat `skills/*.md`.
- Sync: `*.conflict-*` copies are no longer synced.
- Performance: note bodies are cached by mtime+size for search/backlinks; body search is debounced 150ms.
- UI: sidebar widths read from `config.json` (`left_width` / `right_width`).
- Updates: default update URL points at GitHub Releases `latest.json`; the startup check now
  fires from app init instead of waiting for a rendered frame (works when the window is hidden).
- CLI: `--version` / `-V` and `--help` / `-h`.
- First-run vault notes now document where to customize config, MCP and skills.

## v0.1.1 — 2026-12-18

- Bumped version; release workflow builds linux-x64, macos-arm64 and windows-x64 binaries plus
  `latest.json` and `checksums.txt`; private R2 mirror for automatic updates.

## v0.1.0 — 2026-12-18

- First demo release: Markdown editor with preview, search, backlinks, daily notes, AI panel
  (SSE streaming), MCP manager, skill manager, S3-compatible sync, Telegram notifications,
  Git auto-commit, portable self-update.
