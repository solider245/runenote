# RuneNote v0.3.10

- AI 对话改为 Vault 级 `.runenote/ai-chats.json`，随 Vault 通过 Syncthing 跨端共享；旧 `app_dir/ai-chats.json` 首次启动自动迁移且不覆盖新文件。
- 新增 AI「查笔记」：本地检索 top-k 6 篇笔记片段附给 AI 作答，回答内 `[[rel]]` 可点击、底部来源列表可点开核对；只读不写笔记，命中 0 不发 AI，失败可重试。
- 三端 AI 统一本地网关免费 `gemini-2.5-flash-lite`（真实库冒烟 1.1–2.6s / 正文非空）；文档见 `docs/AI-*.md`。
- 验证：720 passed / 4 ignored；cargo check 0 warnings；acceptance 全绿（260 秒）。
