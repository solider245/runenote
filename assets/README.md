# RuneNote 应用图标

- 文件：`icon.png`（512×512 RGBA PNG，透明圆角）。
- 图形来源：**Kubai Icons** 的 `book-sparkle`（`default` 风格，MIT 许可）——本地库 `~/.local/share/kubai-icons`，取出命令：
  `kubai-icons get book-sparkle --style default`
- 底色：浅蓝渐变圆角方块（`#F8FBFF → #C7DDFF`），加白色内描边与淡蓝外沿，保证在浅色桌面也看得见。
- 用途：`src/main.rs` 在 GUI 启动前调用 `rune::set_app_icon(include_bytes!("../assets/icon.png"))`，用于 macOS Dock、Windows 标题栏/任务栏、Linux 窗口图标。
- 重新生成：用 `rsvg-convert -w 1024 -h 1024` 渲染 Kubai SVG，再用 Pillow 合成圆角底、把 glyph 缩到画布 62% 并 LANCZOS 缩到 512×512。
