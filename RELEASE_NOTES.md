# RuneNote v0.3.9

- 修复多 Vault「打开其他 Vault…」文件夹选择器失败：启用 Rune `native-file-dialog`。
- 应用日志增强：出错类 toast、Vault 选择器请求/结果/错误、Vault 切换写入 `app_dir/runenote.log`；设置→关于显示日志路径并可直接打开目录。
- 验证：697 passed / 4 ignored；cargo check 0 warnings；acceptance 全绿（232 秒）。
