# RuneNote v0.3.2

稳定收口批：AI 写回/选区动作、图片粘贴与附件同步、AI-first 检查工具、recipe 插件与路线文档，以及三端安装器/同步运维收口。

## 重点

- **AI 写回 / 选区**：AI 助手回答可「追加到笔记」；编辑器选中文本右键可「问 AI」或「插入旁注块」（普通 Markdown，旁注不新增数据模型/同步类型）。
- **图片粘贴与预览**：⌘V / Ctrl+V 剪贴板图片保存到 `vault/assets/`，插入标准相对 Markdown 并本地预览；≤8 MiB、PNG、原子写、路径安全。
- **附件同步**：Hub 与 S3（含 R2 兼容端点）同步 `assets/**` 图片附件；Hub 默认 `.md` 保持旧客户端兼容，`include_assets=1` 新协议；冲突副本不上传、删除保守。
- **check-note**：`runenote check-note [--vault] [--json] [--all | <rel>...]` 按 `kind` 提示证据/回滚/未勾选项（只提示不阻止）。
- **竞品分析 / 模型追踪 / 旁注**：新增 recipe 插件 `competitor-analysis`、`model-tracking` 与 `docs/recipes/marginalia.md`；`docs/ROADMAP.md` 固化总路线与三面红旗；`docs/PRODUCT-COMPARISON.md` 与 `docs/ASSETS-REMOTE.md`。
- **安装器**：macOS/Linux 启动器动态读 `bin/current`，自动更新后快捷入口/自启仍指向当前版本；Windows VBS 启动器无黑窗。
- **同步 / 运维**：生产 NAS Hub、三端同步/自启、恢复演练（54 文件 sha 一致）与 R2 备份副本（`notes-backup/runenote-hub/`）。

## 验证

- `cargo test --bin runenote`：**591 passed / 3 ignored**
- `cargo check --bin runenote`：0 warnings
- `scripts/run-acceptance.sh`：15 场景截图 + 插件 CLI 冒烟 + 密钥扫描全绿
- 生产 Hub 备份恢复演练：临时端口恢复 `/health` 正常、54 个文件 sha256 与线上逐一一致
- 三端更新 E2E：mac / P16 / Linux 见 `docs/gui-smoke-2026-12-19.md` / `docs/SYNC-DEPLOY.md`
