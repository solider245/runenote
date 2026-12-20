# v0.3.8 小批：多 Vault 切换 + 启动子进程收敛（2026-12-20）

> 基线：`main@099f622`（v0.3.7 + bench 配置修复文档）。
> 用户 2026-12-20：P16 启动疑似仍弹 cmd 窗口；Vault 切换藏得太深，想做 Obsidian 式多仓库地址列表切换。

## Lane

- L1 `vault-switcher`（developer）：Config 新增 `recent_vaults: Vec<String>`（serde default）；AppState 增加 `vault_switcher_open` / 文件夹选择 pending；记录最近/已用 vault；`switch_vault(path)` 保存当前笔记、清理 tabs/缓存/搜索/AI 会话关联后切换并更新配置，失败不破坏旧状态；侧栏顶部当前 vault 可点击打开弹窗；设置→通用 Vault 路径旁加「切换 Vault…」；命令面板加 `switch-vault`（`⌘⇧O`）；弹窗列出最近 vault（当前标记、名称+路径）、「打开其他 Vault…」（Rune `tx.open_folder` 文件夹选择器）、取消；测试覆盖记录/去重/上限/切换清理/失败保留/命令/弹窗/文件夹回调。
  文件所有权：`src/state.rs`, `src/app.rs`, `src/view/sidebar.rs`, `src/view/palette.rs`, `src/view/settings.rs`（必要时 `src/view/mod.rs`）；可新增 tests 在同文件。
- 主线：`src/git.rs` `is_git_repo` 无 `.git` 时早退不 spawn git（非 git vault 启动零 git 进程），测试；P16 启动进程复测（launch 后不再出现 git/tasklist，确认无可见 console）；合并、全量测试、acceptance、发版/落机/台账。

## 验收

- 现有测试全过 + 新增测试；`cargo check` 0 warnings；acceptance 全绿。
- P16 实际启动不再 spawn git（RuneVault 无 `.git`）；无新可见 console 窗口。
- 多 Vault 切换入口明显（侧栏顶部可点 + 设置按钮 + `⌘⇧O` + 命令面板），最近列表持久化。


## 执行结果（2026-12-20 14:5x）

- L1 多 Vault 切换完成（state/app/sidebar/palette/settings，新增 15 测试）：最近列表持久化/去重/上限 12；侧栏标题、设置按钮、命令面板、⌘⇧O 四个入口；弹窗 + 系统文件夹选择器；切换失败保留旧状态。
- 主线：`git::is_git_repo` 无 `.git` 早退不 spawn git；全量测试 **696 passed / 4 ignored**，check 0 warnings；acceptance 全绿（264 秒）。


## 发布结果

- v0.3.8 tag `6088ee6`；Release run `50594562636`（mac 首次 DNS 失败 rerun success）；R2 latest sha `bbac673f…`；assets Linux `cedf3441…` / mac `450fbc5b…` / Windows `874808da…`。
- Hub + omarchy/mac/P16 全部 0.3.8；三端 sync seq28 skipped17；P16 启动监视只出现 `wscript` + `runenote-0.3.8.exe`（无 git/tasklist 新进程）。
