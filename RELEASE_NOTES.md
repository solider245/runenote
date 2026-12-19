# RuneNote v0.3.4

真实使用 / 规模 / 插件实战批：AI-first 协议接入 AI 面板、插件安装与真实发布、大 vault 基准、R2 图片镜像脚本、备份/恢复自动化。

## 重点

- **AI 面板按 kind 提示**：当前笔记 frontmatter `kind` 自动注入对应指令；新增「检查笔记」（复用 check-note 规则并给 AI 补全提示）与「导出对话」（普通 Markdown `AI对话/<stem>.md`，可同步可带走）。
- **插件实战**：`runenote plugins add <dir> [--dry-run] [--enable] [--force] [--json]` 安全安装插件；`edgeever-publish` 0.2.0 真实发布验证通过（EdgeEver `05-模型与网关`，同标题幂等）。
- **规模基准**：8,000 篇合成 vault 实测（scan/search/CLI/本地 Hub sync），报告 `docs/BENCH-v0.3.4.md`；发现搜索内存与 Hub state.json 重写超线性下轮优化候选。
- **图片远程镜像**：`scripts/deploy/assets-mirror.py` 标准库 SigV4 push/pull/dry-run + 34 测试，方案见 `docs/ASSETS-REMOTE.md`。
- **运维自动化**：`hub-offsite.sh` 每日 03:40 把最新 Hub 备份同步 R2 并回读 sha；`hub-restore-drill.sh` 全量 sha 对比 + 临时端口 health 演练（65 文件一致）。

## 验证

- `cargo test --bin runenote`：**609 passed / 3 ignored**
- `cargo check --bin runenote`：0 warnings
- `scripts/run-acceptance.sh`：15 场景 + 插件冒烟 + secret scan 全绿
- EdgeEver 真实发布：成功 + 重复幂等跳过；备份 R2 回读 sha 一致；恢复演练 65 文件 sha 一致
