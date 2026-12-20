# v0.3.9 修复：文件夹选择器失败 + 应用日志增强（2026-12-20）

- 根因：rune 依赖缺少 `features = ["native-file-dialog"]`，`tx.open_folder` 占位实现返回 “native file dialogs aren't supported on this platform”。
- 修复：Cargo.toml 启用 `native-file-dialog`；日志落 `app_dir/runenote.log`，记录出错类 toast、vault picker 请求/选中/取消/失败、Vault 切换，redact 后写入；设置→关于展示日志路径 + 打开目录按钮。
- 验证：697 passed / 4 ignored；acceptance 全绿（232 秒）；发版/落机见 CHANGELOG。


## 发布结果

- v0.3.9 tag `391c857`；Release run `50597836521` success；R2 latest sha `41d1e61c…`；assets Linux `e626d901…` / mac `cbc57381…` / Windows `497a410b…`。
- Hub + omarchy/mac/P16 全部 0.3.9，三端 sync seq28 skipped17；P16 独立 bench app 点击「打开其他 Vault…」日志出现 `vault picker: 请求系统文件夹选择器`、无失败（原生选择器弹出）。
- 遗留：更新点击 E2E 未重跑；P16 正式 app 需关闭旧实例重开才是 0.3.9。
