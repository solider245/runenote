# Demo Command

一个最小的 `command` 插件示例：从 stdin 读取 `{"action":"run","args":[...]}`，向 stdout 输出一行结果 JSON。

- 权限：`vault.read` + `vault.write`（演示设置页的高风险权限提示；示例本身不写任何文件）。
- 安装：复制目录到 `app_dir/plugins/demo-command/`，然后
  `runenote plugins enable demo-command`。
- 试跑：`runenote plugins test demo-command --json`。
- 运行：`runenote plugins run demo-command --json -- --hello`。

输出固定为 `{"ok":true,"message":"demo command"}`。
