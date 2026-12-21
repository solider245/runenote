# Lane A · v05-shell（侧栏信息架构 + 长标题/标签栏溢出）

目标：解决 #1 左侧栏处理不好、#3 标题过长挤掉预览/重命名/编辑。

## 允许修改的文件（仅限你的独立 worktree）
- `src/view/sidebar.rs`
- `src/view/editor.rs`
- `src/view/mod.rs`（tab_bar / 必要布局与状态栏无关区域）
- `src/state.rs`（仅当需要侧栏菜单状态，例如 `sidebar_menu_open: bool` 及初始化；不要改 SettingsSection/Config/onboarding 相关代码）
- 可在 `src/view/sidebar.rs` / `src/view/editor.rs` / `src/view/mod.rs` 末尾 tests 模块加测试；不要动 `src/acceptance_tests.rs`。

## 必须实现
### 1) 左侧栏（`sidebar.rs`）
- 第一行只保留：Vault 切换按钮（名称过长截断，完整名称 tooltip/help）+ 紧凑 `+`（新建笔记）+ `⋯` 更多菜单按钮。
- 「文件夹 / 折叠 / 排序 / 刷新」收进 `⋯` 菜单（用 `Dialog` 或现有菜单组件，状态放 `AppState` 新 bool；菜单动作复用现有方法 `new_folder/collapse_all_tree/toggle_tree_sort/refresh_vault`）。
- 搜索框保持；最近搜索 chips 仅在 `search.query.focused && query 为空` 时展示（避免常驻挤占）；扫描摘要不再常驻侧栏（正在扫描时保留进度，或移到状态栏/仅 idle 隐藏，不要移除 `sidebar-scan-summary` 的测试语义需要同步更新）。
- 视图区/文件树加清晰区块头（如「视图」「文件」）；树行保持可点、当前笔记高亮明显；不要改树数据逻辑。
- 保留关键 test key：`sidebar`、`vault-switcher-button`、`sidebar-new-note`、`sidebar-search`、`search-mode`、`tree`、`tree-note-*`，新增 `sidebar-more` / `sidebar-menu` 等；更新旧的 sidebar tests，使其验证新结构。

### 2) 编辑器标题栏 + 标签栏（`editor.rs` / `mod.rs`）
- `editor-header`：标题 + 路径放进可伸缩容器（`min_w(0)`/`grow`），两者 `.truncate()`，`.help(full)`；右侧动作区（重命名/删除/编辑|预览/退出沉浸）固定在右侧 `shrink_by(0)`，长标题/长路径不得挤掉。
- 标签栏：每个 tab 设最大宽度/更短截断（可保留 tooltip），右侧 `命令 ⌘K`、`设置 ⌘,` 固定不被挤；标签多时标签区可横向滚动或安全截断，不得溢出。
- 不改 `open_note`/`switch_tab`/preview 逻辑；不要动状态栏 AI/同步 chip（Lane B 会改）。

## 测试与验收
- `cargo check --bin runenote --tests` 0 warnings。
- `cargo test --bin runenote` 全量通过；至少新增：
  - 长标题 + 长路径时 `editor-rename`、`mode-toggle`、`editor-delete` 仍在渲染树中；
  - 多标签长标题时 `open-palette`、`open-settings` 仍在渲染树中；
  - 点击 `sidebar-more` 打开菜单，菜单内可触发排序/折叠/刷新等动作（或验证菜单项存在并 click 一个）；
  - 原有 sidebar 搜索/树/视图测试更新后通过。
- `scripts/guardrails.sh` OK。
- 不 commit/push；完成后回传改动摘要、测试命令与结果、遗留。
