# Demo Recipe

一个最小的 `recipe` 插件示例：没有命令入口，只提供 Markdown 模板和说明，供人和 AI 直接读取使用。

- `templates/demo.md`：演示模板，占位符由使用方自行替换。
- 安装：把整个目录复制到 `app_dir/plugins/demo-recipe/`。
- 验证：`runenote plugins validate demo-recipe` 或 `runenote plugins test demo-recipe`。

recipe 插件适合放「写作套路 / 检查表 / 提示词」，不需要任何运行时依赖。
