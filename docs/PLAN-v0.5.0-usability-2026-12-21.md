# v0.5.0「日常顺手」开发与验收计划

日期：2026-12-21 · 基线：`main@bd7cb68`（v0.4.3 + 图标修复）· 状态：**已发布 v0.5.0 并落机（tag `a525699`，Release run `50833785907`）**
总路线：`docs/ROADMAP.md`（v0.5.0「日常顺手」）· 并行车道契约：`docs/lanes/v05-*.md`

## 1. 背景与目标

用户真实使用后反馈 6 个日常问题：

1. 左侧栏处理得不好：顶部控件拥挤、搜索/最近搜索/扫描摘要/视图/文件树层级混乱。
2. 点开新文件卡顿：在 wow（Windows VM，vault = SMB 映射 `N:\Obsidian`，8126 篇）上点开新文件首帧卡，打开后顺畅。
3. 标题过长把「预览/重命名/编辑」等动作挤出：`editor-header` 的标题/路径无收缩约束；标签栏固定宽度无上限。
4. 配置信息不够集中：设置分 7 页，`config.json`、vault 的 `layouts.json`/`views.json` 又各自散落。
5. 无法快速找到配置界面及修改：AI 与设置共用滑块图标；设置默认停在 AI；命令面板只有「打开设置」；状态栏 AI/云不能直达设置。
6. 无首次引导，也无法一键让 AI 接管当前笔记：只有静态 `欢迎.md`/`使用说明.md`，AI 未配置时无 CTA。

目标：不新增重型能力，把每天都会碰到的 UI/入口/首帧/引导做顺手；保持三面红旗（纯 Markdown 真源、核心小、可验证可回退），AI 写回仍走显式确认。

## 2. 问题 2 的初步定位（wow 实机）

- wow RuneNote 0.4.3 配置 `vault_path = N:\Obsidian`（SMB 映射，8126 篇）；笔记在 NAS 上，不在本地测试库。
- `runenote.log`：切库扫描 8126 篇耗时 **4595 ms**；19:57:31–19:58:18 链接图后台构建耗时 **46394 ms**。
- 在 wow 交互桌面会话（session 2）实测 SMB 单篇读取仅 **2–12 ms**（3–22KB 笔记），根目录列表 10.5 ms → **不是单次 SMB 读取慢**。
- 代码路径：`open_note` / `switch_tab` 在 UI 线程同步做读文件 + frontmatter + `Tab::new` 字数统计 + `load_editor_for_active` + `remember_last_note`（每次打开都 `persist_config()` 写 `config.json`）；预览模式首帧还在 UI 线程做 `preview_key`（含 O(N) `note_mtime` 线性查找）+ `wikilinks_to_markdown` + `Markdown::build`。链接图后台构建同时全速读 8126 篇 SMB 文件，会放大首帧卡顿。
- 处理方向（Lane D）：加阶段计时日志（> 阈值写 `runenote.log`）；去掉每次打开新笔记的同步配置写入（延迟/退出落盘）；`note_mtime` 改二分；对后台链接图构建做小批量让出降低 I/O 冲击；把打开路径的 state 级测试耗时钉住；发布后看 wow 日志确认。**先测量再宣称加速**。

## 3. 车道拆分（文件所有权不重叠）

| Lane | 负责 | 主要文件（worktree 内） | 契约 |
|---|---|---|---|
| **Lane A · shell** | #1 侧栏信息架构 + #3 长标题/标签栏溢出 | `src/view/sidebar.rs`, `src/view/editor.rs`, `src/view/mod.rs`, `src/state.rs`（仅 sidebar menu 状态，如必须） | `docs/lanes/v05-shell.md` |
| **Lane B · settings** | #4 配置集中 + #5 设置快速直达 | `src/view/settings.rs`, `src/view/palette.rs`, `src/view/icons.rs`, `src/state.rs`（SettingsSection/COMMANDS/快速入口）, `src/view/mod.rs`（仅状态栏/AI 图标/设置入口相关行） | `docs/lanes/v05-settings.md` |
| **Lane C · onboarding** | #6 首次引导 + AI 接管入口 | 新 `src/view/onboarding.rs`, `src/state.rs`（Config/引导/接管方法）, `src/view/mod.rs`（根 overlay）, `src/view/right_panel.rs`（AI 空态/接管） | `docs/lanes/v05-onboarding.md` |
| **Lane D · open-perf** | #2 打开新笔记首帧性能 + 测量 | `src/state.rs`（open_note/remember_last_note/note_mtime/link build）, `src/app.rs`（config 延迟落盘）, `src/view/editor.rs`（仅 preview key/测量） | `docs/lanes/v05-open-perf.md` |

集成顺序（主线）：A → B → C → D（或先合并改动小的 D 再用测试兜底）；每个 lane 独立 worktree、独立分支、不得 commit/push、不得碰主工作区；冲突由主线解决。四个 lane 可同时开发，互不抢工作区；合并后主线跑全量测试与 acceptance。

## 4. 用户可见验收标准（逐条）

### #1 左侧栏
- 顶栏第一行只保留：Vault 切换（名称过长截断）+ `+` 新建 + `⋯` 更多菜单（文件夹/折叠全部/排序/刷新放菜单）。
- 最近搜索 chips 仅在搜索框聚焦且查询为空时显示；扫描摘要不再常驻占用侧栏（扫描中/状态栏可见即可）。
- 视图区和文件树有明确分区标题；当前笔记高亮清楚；空库/无结果状态清晰。
- 不再出现 6 个文字按钮挤在一行。

### #2 打开新文件
- `open_note` / `switch_tab` 增加阶段耗时日志（仅超过阈值写 `runenote.log`，含 read/split/tab/editor/config/total ms 与 rel）。
- 打开新笔记不再同步重写 `config.json`：`last_note` 通过延迟落盘（≤1s 防抖 + 窗口关闭持久化）保存；连续打开多个笔记只写一次。
- `note_mtime` 用二分查找（或缓存）替代 8126 线性扫描。
- 链接图后台构建对 SMB 大库按小批让出（每 128 篇 sleep 2ms 级别），不阻塞 UI。
- 单测：连续打开 N 篇笔记只触发一次 config 落盘；8126 篇打开路径测试 p95 不超过基线阈值（不靠感觉）；`cargo test` 全量通过。

### #3 长标题
- `editor-header` 标题/路径可收缩并省略，完整文本 hover tooltip；右侧 `重命名/删除/编辑|预览` 始终保留（`shrink_by(0)`）。
- 标签栏每个标签有最大宽度/截断，标签很多时不会挤掉右侧「命令/设置」；活动标签可辨认。
- 测试：长标题 + 长路径 + 多标签渲染后动作 key（`editor-rename`, `mode-toggle`, `open-settings`, `open-palette`）仍存在。

### #4/#5 设置集中与直达
- 设置弹窗顶部有设置搜索框；输入「模型/Key/主题/字号/同步/插件/引导/布局」可匹配并跳转对应分区。
- 打开设置默认进入「通用」；命令面板新增 `设置：通用 / AI / 同步 / 通知 / Git / 插件 / 关于` 直达命令。
- AI 与设置图标区分（AI 用对话/星火类图标，设置用滑块/齿轮）；状态栏 `AI: 未配置 Key` 点击直达设置→AI，同步未配置点击直达设置→同步。
- 设置内明确展示配置文件位置（`app_dir/config.json`、vault `layouts.json`/`views.json`），提供打开目录/高级说明；手改 JSON 的入口不再隐身。
- 测试：搜索匹配、命令直达、默认分区、状态栏点击、旧重置逻辑全部通过。

### #6 首次引导 + AI 接管
- 首次启动（`config.onboarding_done != true`）显示轻量引导卡/弹窗，三步：确认 Vault → 配 AI（可跳过）→ 开始（写笔记 / 从剪贴板新建 / 让 AI 接管当前笔记）。
- 引导状态只写 `config.json`，不写 vault；跳过、完成都能关闭；命令面板可重新打开引导。
- 编辑器/AI 面板提供「AI 接管当前笔记」入口：打开 AI 面板、勾选附加当前笔记、预填可编辑的接管提示词（不自动发请求）；AI 未配置时显示去设置→AI 的 CTA。
- AI 面板空对话显示快捷动作（总结/检查/改写/查相关笔记）而不是空白。
- 测试：首次显示、跳过持久化、AI 字段保存、接管动作不改文件不自动发请求、无 API Key 安全提示。

## 5. 总体验收门禁（合并后主线执行）

1. `RUSTUP_TOOLCHAIN=1.99.1 cargo check --bin runenote --tests` → **0 warnings**；
2. `RUSTUP_TOOLCHAIN=1.99.1 cargo test --bin runenote` → 全绿（预期基线 995 + v0.5 新增；8 ignored 保持或更新文档）；
3. `./scripts/run-acceptance.sh` → 全绿（含新场景/secret scan）；
4. `./scripts/guardrails.sh` → OK；
5. 新增测试覆盖：按第 4 节各 lane 的测试 + `src/acceptance_tests.rs` 至少补 1 条“首次引导 → AI 接管 / 设置直达”路径；
6. 截图/场景：`out/05-ai.png`、`out/04-settings.png` 更新检查；如新增 onboarding scene，保存截图确认不崩；
7. CHANGELOG 增加 `## Unreleased — v0.5.0 日常顺手`，`docs/ROADMAP.md` 状态同步。

## 6. 红线

- 不改 vault 真源格式；引导状态只写 `config.json`，不进 vault。
- 不自动发 AI 请求、不自动写笔记；写回必须确认。
- 不加新 crate 依赖；`#![deny(unsafe_code)]` 保持。
- 不碰 P16/wow/NAS 运行中配置与真实笔记；开发测试只用临时目录 fixture。
- 不发布、不部署（除非用户后续明确要求发版）。

## 7. 实施结果（2026-12-21）

- 4 条免费 Savant 车道在独立 worktree 并行完成后合入 main（合入 commit：`50f0b8e` open-perf、`b9ffa8e` shell、`ed2b024` settings、`1e04dfa` onboarding）；onboarding 与 settings 在 `COMMANDS` 表的一处冲突已主线合并保留两者。
- 主线额外收口：`⌘,` 走 `open_settings(General)`；headless 场景 `reset_overlays` 关闭 onboarding/sidebar 菜单；`Esc` 将 `onboarding_open` 视为 overlay。
- 测试：`cargo check --bin runenote --tests` **0 warnings**；全量 **1035 passed / 8 ignored**；`scripts/run-acceptance.sh` **全绿（323 秒）**；`scripts/guardrails.sh` **OK**；新增 acceptance 集成测试 `v05_onboarding_to_ai_takeover_and_settings_direct_entries`。
- open-perf 基准：2k 笔记临时库连开 20 篇 debug p50 **36µs** / max 150µs / total 865µs；期间 config 写入 0 次；`note_mtime` 8126 条 1000 次 1692µs；链接图后台构建每 128 篇让出 2ms（8k 约 +126ms，对 46s 整轮无感）。
- wow 根因结论：库为 `N:\Obsidian`（SMB 8126 篇），单篇 SMB 读 2–12ms 不是瓶颈；慢在打开新笔记的 UI 线程首帧同步工作（预览构建/字数/config 写入）与 46s 后台链接图构建叠加；上述日志+延迟落盘+二分+让出已落地，发布后看 `runenote.log` 的 `open_note:` 行复核。
- 发布（2026-12-21 23:5x）：tag `v0.5.0`（`a525699`，commit `1f5d20e`），Release run `50833785907` success；assets sha Linux `7bf0e849…` / mac `d972cd94…` / Windows `b200bdad…`；`check_release_assets.sh 0.5.0` 全过；R2 5 对象同步，latest.json 回读 sha `74b0b048…` 一致；Hub 0.5.0（旧二进制 `bin/runenote.bak-20261221-234842`；health notes8033/seq8044/version0.5.0）；omarchy/macmini/P16/wow 均 0.5.0（current=0.5.0/previous=0.4.3；配置/图标保留；未强杀运行中 GUI）；wow 冒烟 5/5 PASS（SUMMARY|fail=0）。
