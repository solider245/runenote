# RuneNote

Obsidian-style notes app built on [Rune](https://github.com/anomalyco/rune) — note vault (plain `.md`), AI panel, MCP manager, skill manager, S3 sync, Telegram notifications.

**Start here → [`BRIEF.md`](BRIEF.md).** It is the one-shot spec: goal, non-goals, layout, data model, milestones, and the acceptance checklist the implementation must pass.

## 快速开始

```bash
# 检查 + 测试（93 个测试，含 mock S3/TG/SSE/MCP 端到端）
cargo check --bin runenote
cargo test --bin runenote

# 一键验收：mock 服务器 + 测试 + 11 张 headless 截图 + 截图检查 + 密钥扫描
./scripts/run-acceptance.sh

# 运行（默认 vault ~/Documents/RuneVault；可用 --vault 或 RUNENOTE_VAULT 指定）
RUNENOTE_APP_DIR=fixtures cargo run -- --vault fixtures/vault
```

完整交付说明、文件地图、逐条验收证据与已知取舍见 [`REPORT.md`](REPORT.md)。
