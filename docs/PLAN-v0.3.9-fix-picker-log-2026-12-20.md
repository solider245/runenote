# v0.3.9 修复：文件夹选择器失败 + 应用日志增强（2026-12-20）

- 根因：rune 依赖缺少 `features = ["native-file-dialog"]`，`tx.open_folder` 占位实现返回 “native file dialogs aren't supported on this platform”。
- 修复：Cargo.toml 启用 `native-file-dialog`；日志落 `app_dir/runenote.log`，记录出错类 toast、vault picker 请求/选中/取消/失败、Vault 切换，redact 后写入；设置→关于展示日志路径 + 打开目录按钮。
- 验证：697 passed / 4 ignored；acceptance 全绿（232 秒）；发版/落机见 CHANGELOG。
