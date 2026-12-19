# Demo Publish

一个最小的 `publish` 插件示例：从 stdin 读取笔记 JSON，向 stdout 输出一行结果 JSON。

- 权限：`vault.read`（只读笔记内容，不写 vault，不联网）。
- `config.notebook`：演示设置页的只读配置展示，实际值可写在 `app_dir/plugin-data/demo-publish/config.json`。
- 安装：复制目录到 `app_dir/plugins/demo-publish/`，然后
  `runenote plugins enable demo-publish`。
- 试跑：`runenote plugins test demo-publish --dry-run --json`。
- 发布：`runenote publish demo-publish <note-path> --dry-run`。

输出固定为 `{"ok":true,"message":"demo publish"}`，不会真的写入任何地方。
