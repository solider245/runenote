# RuneNote v0.4.3

- **Agent 工具 + `runenote mcp-serve`（v1）**：新增 stdio MCP 服务，向 Alma / Codex / Claude Code / OpenCode 暴露 8 个工具（`search_notes`、`read_note`、`list_notes`、`check_notes`、`list_conflicts`、`list_templates`、`preview_note_change`、`write_note`）。默认 `--access observe` 只读；`--access allow-all` 或 `--allow-tool <name>` 才允许写入。`write_note` 用 `base_sha` 乐观锁、原子写 0600；每次调用写脱敏审计 `agent-audit.log`；输出 256 KiB / 写入 8 MiB 限额；支持协议 2025-06-18 / 2025-03-26 / 2024-11-05。用法见 `docs/mcp-serve.md`。
- **大库性能第二轮收口**：
  - 侧栏树惰性索引 + Recent 用扫描 mtime：8k 篇 Name 13.2ms→0.084ms、Recent 12.0ms→0.068ms；
  - 链接页 semantic/links/related 缓存：8k×768 语义相关 147.7ms→0.16ms；
  - AI 长回复渲染缓存：1.5MiB 回复 7.9s→29ms；
  - 查找栏 ASCII BMH + 不克隆 draft：1MiB 无命中 473.5ms→18.0ms；
  - 5MB 大笔记 preview key 只哈希显示切片：11.07ms→0.422ms；
  - 搜索分配 89MB→~1MB、CJK 视图 1.2s→7–20ms、AI 流式 4MB 写 4.3s→~4ms、链接建图省 ~66MB 拷贝/次、`palette` 关闭态 early-return。
- **wow 冒烟工具**：`scripts/wow-smoke.sh <exe> [vault]` 可在 Windows 测试机复用跑 CLI / MCP 冒烟（临时目录，不碰真实库）。
- **验证**：995 passed / 8 ignored；check 0 warnings；acceptance 全绿（247 秒）。
- **已知限制**：455KB 切编辑首帧约 0.8–3 秒来自 Rune TextArea 全量 shaping/layout，本版未改；正文搜索仍为线性扫描（已去分配与 stat）。
