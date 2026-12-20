# RuneNote v0.3.8

- 多 Vault 切换：最近 Vault 列表（最多 12 个）、侧栏顶部点击 / 设置按钮 / 命令面板 / `⌘⇧O`、弹窗选择 + 系统文件夹选择器、切换安全保存并清理旧状态。
- 启动零 git 进程：非 git vault 直接跳过 `git rev-parse`，避免 Git wrapper 控制台闪烁。
- 验证：696 passed / 4 ignored；cargo check 0 warnings；acceptance 全绿（264 秒）。
