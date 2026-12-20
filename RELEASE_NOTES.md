# RuneNote v0.3.6

Windows 热修复：

- 启动不再闪 cmd/黑窗：Git、tasklist、插件/MCP/剪贴板子进程统一 `CREATE_NO_WINDOW`。
- 图片粘贴根兜底：编辑器未聚焦时 Ctrl+V 也能保存 `assets/pasted-*.png` 并插入 Markdown（6 秒同图去重保留）。
- P16 开始菜单快捷方式统一切到 `bin\runenote-launcher.vbs`。

验证：672 passed / 4 ignored；`cargo check` 0 warnings；acceptance 全绿（394 秒）。
