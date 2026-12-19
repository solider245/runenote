# RuneNote v0.3.0

这一版把插件框架 P1–P3 体验、8-lane 优化批次和 v0.3.0 收尾批合并为一个正式版本。

## 重点

- **编辑 / 查找**：笔记内 `⌘F` 查找条（命中计数、上一个/下一个、Enter/Shift+Enter、Esc）。
- **AI 面板**：reasoning 折叠/复制、测试连接耗时、复制当前对话 Markdown、temperature 预设、历史预算提示。
- **同步 / 运维**：`sync.ignore`（S3 + Hub 一致）、同步耗时/速度、桶信息测试、定时自动同步、Telegram token 环境变量覆盖、Hub `serve` 文档补全。
- **插件安全**：敏感权限首次启用确认、脱敏审计日志、`plugins config get/set` CLI。
- **大 Vault**：预览缓存、增量分帧扫描与进度、文件树 500 行分批、`search.max_hits`、残留临时文件清理、body cache 回收。
- **界面**：窗口几何记忆、状态栏 tooltip、Esc 统一逐层关闭、空 vault CTA、长标签省略 + hover 全名、各设置分区恢复默认、字号与右侧面板快捷键。
- **健壮性**：原子写临时名随机化、崩溃提示带日志路径、日志降噪。

## 验证

- `cargo check --bin runenote`：0 warnings
- `cargo test --bin runenote`：475 passed / 3 ignored
- `scripts/run-acceptance.sh`：15 场景截图 + 插件 CLI 冒烟 + 密钥扫描全绿
- 三端 GUI 冒烟与更新 E2E 按 `docs/GUI-TESTING.md` 执行（受平台条件限制的记录在 `docs/gui-smoke-*.md`）

## 资产

- `runenote-0.3.0-linux-x64`（glibc ≤ 2.35 守卫）
- `runenote-0.3.0-macos-arm64`
- `runenote-0.3.0-windows-x64.exe`
- `latest.json` / `checksums.txt`
