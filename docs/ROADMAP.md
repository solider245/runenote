# RuneNote 总路线（ROADMAP）

本文固化 RuneNote 的产品与技术路线，供 AI 与维护者参考；与 `CHANGELOG.md` 保持一致，以仓库现状为准。当前稳定期为 `v0.3.x`（v0.3.7 真实语料 bench + sync 软链接安全 + 粘贴反馈已发布；回退点 `main@8248ed7`；任务书见 `docs/PLAN-v0.3.2-stabilize-2026-12-20.md`）。

## 总路线

1. **AI 方便为主、用户辅助**：AI 面板、Skills、MCP、插件模板/提示词都为用户服务；AI 建议、用户决定；AI 不默默改文件，写回与选区动作需显式确认。
2. **本地优先纯 Markdown**：vault 是纯 `.md` + `assets/`；文件即 API，可被任意编辑器、人类、agent 直接读写；不自动改写链接；不依赖云端才能用。
3. **核心最小、插件即扩展**：core 只做文件、编辑/预览、搜索、模板、插件宿主、AI 面板、更新、Hub 同步；业务集成（竞品分析、模型追踪、发布到 EdgeEver……）以 `recipe` / `publish` / `command` 插件形式外置；旁注也不进 core。
4. **自有底座、便携更新**：单二进制 + `app_dir` + vault + `runenote serve` Hub；S3 兼容同步可选；自建更新源（`latest.json` + sha256）+`bin/current|previous|ignored` 版本指针，可回滚，可离线 dry-run。

## 三面红旗（稳定期不可破）

### ① 数据真源不锁死

**可检查标准**
- vault 下仅为 `.md` 与 `assets/` 下的普通文件（png/jpg/jpeg/gif/webp 等）；图片引用为标准 Markdown 相对路径，不使用 `file://`/base64/私有协议，不自动改写链接。
- 可被任意文本编辑器与 agent 直接读写；导出即复制整个 vault 目录。
- SQLite 仅可做可丢弃的本地派生索引（`app_dir/index.sqlite`，可从 vault 重建，不进 vault，不参与同步）；永远不作为笔记真源。
- S3/Hub 只做同步/镜像，Markdown 链接不改；删除传播默认关闭，冲突留 `.conflict-*` 本地副本。

**当前状态（v0.3.x 稳定期）**
- vault 已是纯 Markdown（`src/vault.rs`：扫描/读写/frontmatter/wikilinks/反链）；图片粘贴走 `vault/assets/pasted-YYYYMMDD-HHMMSS.png`，≤8 MiB，原子写（`docs/PLAN-v0.3.2-stabilize-2026-12-20.md` L2）。
- 未引入 SQLite（`docs/PLUGIN-FRAMEWORK-PLAN-2026-12-19.md` §7：暂不上，未来只做可丢弃派生索引）；
- S3 双向同步与 `runenote serve` Hub 已存在，`.md` 兼容，`include_assets=1` 才包含附件（`docs/PLAN-v0.3.2-stabilize-2026-12-20.md` L3）。

### ② 核心小、插件长

**可检查标准**
- core 不包含任何具体业务集成（EdgeEver/Notion/飞书/特定公司流程）；
- 旁注、竞品分析、模型追踪等业务约定以普通 Markdown + recipe 插件存在（`types: ["recipe"]`，无 `command`，无权限声明）；
- 插件声明权限（`vault.read/vault.write/net/process`），用户确认后启用；`publish/command` 通过子进程 JSON stdio 运行，超时与输出上限受控；
- 插件不是 vault 唯一读写者。

**当前状态（v0.3.x 稳定期）**
- plugin v1 宿主已实现：`runenote plugins list|validate|test|enable|disable|run`，`runenote publish <id> <note>`（`src/plugins.rs`，`docs/PLUGIN-FRAMEWORK-PLAN-2026-12-19.md` §3）；
- 参考插件：`edgeever-publish`（publish）、`competitor-analysis`（recipe，新增 `templates/competitor.md` + `prompts/analyze.md`）、`model-tracking`（recipe，新增 `templates/model.md`、`templates/model-watch.md`、`prompts/update.md`）；
- 旁注约定见 `docs/recipes/marginalia.md`，不新增 core 代码、数据模型或同步类型。

### ③ 可验证可回退可带走

**可检查标准**
- 每项功能有单测/干跑/验收（`cargo test --bin runenote` 全过；`scripts/run-acceptance.sh` 全绿；secret scan 通过）；
- vault 备份与 Hub 备份有恢复演练（恢复到临时目录比对 sha，不动线上）；
- 发布有校验（`checksums.txt` + `latest.json`），三端更新 E2E，About 页可切换/回滚已下载版本（`bin/current` / `bin/previous` / `bin/ignored`）；
- 机器改动有台账（EdgeEver 台账）；发布前有回退点（tag + 记录的前一 commit）。

**当前状态（v0.3.x 稳定期）**
- 682 个测试 + 3 个 `#[ignore]` 真网烟测（`AGENTS.md`）；CI 做 `cargo check`（0 warning）+`cargo test` + 许可证新鲜度校验；
- `rollback/pre-v0.3.2-stabilize-20261220`（`main@8248ed7`）为 v0.3.2 批回退点；v0.3.2 已发布并完成三端更新 E2E；
- 生产 Hub 备份恢复演练已完成（54 个文件 sha 逐一匹配，临时端口健康检查通过），备份副本已上传 R2 `notes-backup/runenote-hub/`（见 `docs/SYNC-DEPLOY.md` 第 8 节）。

## 稳定期非目标（v0.3.x 稳定期不做）

以下能力在稳定期明确暂缓，不作为验收项；未来如需上，需先有可验证的需求与性能基准：

- 知识图谱 / Canvas / 块级数据库（块存储、块引用数据库化）
- 插件市场服务器、付费、账号体系、一键订阅第三方插件
- 自定义 UI 面板、Rust dylib / WASM 插件 ABI、后台自动 hook（`on_save` 等）
- i18n（界面保持中文）
- 移动端（iOS/Android）
- 签名/公证/安装器 / 注册签名（macOS Gatekeeper、Windows SmartScreen 保持手动放行；README §5 已写明）
- Notion / 飞书等双向 API 同步（继续走 Markdown/剪贴板/导出单向）
- MCP 工具执行（MCP 只做管理/连通测试，`README.md` §4）
- AI 自动写文件（AI 只建议，写回由用户确认，`docs/PLAN-v0.3.2-stabilize-2026-12-20.md`）
- 超大 vault 性能基准（现有正文缓存、搜索上限与防抖，尚无基准测试，README §10）

## 后续方向（稳定期后可按需评估）

- `app_dir/index.sqlite` 可丢弃派生索引（FTS5、标签/大纲/链接），触发条件：vault 规模或延迟实测达阈值；损坏自动回退重建，不进 vault/同步（`docs/PLUGIN-FRAMEWORK-PLAN-2026-12-19.md` §7）。
- 插件 `plugins add <dir>` 安装命令（v1 先手动复制目录 + `validate`/`test`）。
- 更多 recipe：故障复盘、决策记录、发布配方，见 `docs/recipes/`。
