# RuneNote 总路线（ROADMAP）

本文固化 RuneNote 的产品与技术路线，供 AI 与维护者参考；与 `CHANGELOG.md` 保持一致，以仓库现状为准。
已发布基线：**v0.5.1**（2026-12-22，tag `94283aa`，commit `7ceb100`；单页引导 + ONBOARDING/setup/doctor + vault 索引修复 + 同步失败可见性/告警 + 多笔记检索回退 + embed-index CLI + 视图表单 + Hub 干净镜像；1070 passed / 8 ignored）。
当前 main：**v0.5.1 已发布并落机**（Release run `50896220920`；Hub 0.5.1 + 8128 篇干净镜像；omarchy/macmini/P16/wow 均 0.5.1；wow 冒烟 5/5 PASS；acceptance 495 秒）；其上**未发布性能工作**（2026-12-22：FTS 搜索索引、链接/元数据持久缓存、打开首帧/后台预取；大笔记分块编辑 455KB debug 64.7s→543ms / release 34.2ms（3KB 块 + 跳块）；1105 passed / 10 ignored；acceptance 454 秒；计划 `docs/PLAN-2026-12-22-performance-100x.md`、`docs/PLAN-2026-12-22-large-editor-chunks.md`）。

## 总路线

1. **AI 方便为主、用户辅助**：AI 面板、Skills、MCP、插件模板/提示词都为用户服务；AI 建议、用户决定；AI 不默默改文件，写回与选区动作需显式确认。
2. **本地优先纯 Markdown**：vault 是纯 `.md` + `assets/`；文件即 API，可被任意编辑器、人类、agent 直接读写；不自动改写链接；不依赖云端才能用。
3. **核心最小、插件即扩展**：core 只做文件、编辑/预览、搜索、模板、插件宿主、AI 面板、更新、Hub 同步；业务集成（竞品分析、模型追踪、发布到 EdgeEver……）以 `recipe` / `publish` / `command` 插件形式外置；旁注也不进 core。
4. **自有底座、便携更新**：单二进制 + `app_dir` + vault + `runenote serve` Hub；S3 兼容同步可选；自建更新源（`latest.json` + sha256）+`bin/current|previous|ignored` 版本指针，可回滚，可离线 dry-run。
5. **日常顺手（v0.5.0 起）**：轻量不等于粗糙；侧栏/标题/设置/引导这些“每天都碰到”的地方必须可发现、可预期、不卡首帧；UI 收口优先于继续堆新功能。

## 三面红旗（不可破）

### ① 数据真源不锁死

**可检查标准**
- vault 下仅为 `.md` 与 `assets/` 下的普通文件（png/jpg/jpeg/gif/webp 等）；图片引用为标准 Markdown 相对路径，不使用 `file://`/base64/私有协议，不自动改写链接。
- 可被任意文本编辑器与 agent 直接读写；导出即复制整个 vault 目录。
- SQLite/本地索引仅可做可丢弃的派生索引（`app_dir/`，可从 vault 重建，不进 vault，不参与同步）；永远不作为笔记真源。
- S3/Hub 只做同步/镜像，Markdown 链接不改；删除传播默认关闭，冲突留 `.conflict-*` 本地副本。

**当前状态（v0.4.3）**
- vault 纯 Markdown；图片 `vault/assets/pasted-YYYYMMDD-HHMMSS.png`，≤8 MiB，原子写；附件同步白名单 `assets/**`。
- 未引入以 SQLite 为真源的存储；embedding 索引保存在 `app_dir/ai-index/`，可重建。
- S3 双向同步与 `runenote serve` Hub 存在；`include_assets=1` 才包含附件；2026-12-21 Hub 数据保持 notes8033 / seq8044 未动。

### ② 核心小、插件长

**可检查标准**
- core 不包含任何具体业务集成（EdgeEver/Notion/飞书/特定公司流程）；
- 旁注、竞品分析、模型追踪等业务约定以普通 Markdown + recipe 插件存在（`types: ["recipe"]`，无 `command`，无权限声明）；
- 插件声明权限（`vault.read/vault.write/net/process`），用户确认后启用；`publish/command` 通过子进程 JSON stdio 运行，超时与输出上限受控；
- 插件不是 vault 唯一读写者。

**当前状态（v0.4.3）**
- plugin v1 宿主已实现：`runenote plugins list|validate|test|enable|disable|run`，`runenote publish <id> <note>`；
- Agent 能力走独立 `runenote mcp-serve`（stdio JSON-RPC，8 工具，默认 `observe` 只读，`allow-all` / `--allow-tool` 才写；写前 `base_sha` 乐观锁，审计脱敏 `agent-audit.log`），不进 GUI 核心业务逻辑；
- 参考插件与 recipe 保留在 `examples/plugins/`、`docs/recipes/`。

### ③ 可验证可回退可带走

**可检查标准**
- 每项功能有单测/干跑/验收（`cargo check --bin runenote --tests` 0 warnings；`cargo test --bin runenote` 全过；`scripts/run-acceptance.sh` 全绿；secret scan 通过）；
- vault 备份与 Hub 备份有恢复演练（恢复到临时目录比对 sha，不动线上）；
- 发布有校验（`checksums.txt` + `latest.json`），三端更新 E2E，About 页可切换/回滚已下载版本（`bin/current` / `bin/previous` / `bin/ignored`）；
- 机器改动有台账（EdgeEver 台账）；发布前有回退点（tag + 记录的前一 commit）。

**当前状态（v0.5.1）**
- v0.5.1：**1070 passed / 8 ignored**；acceptance 495 秒；check 0 warnings；guardrails OK；tag `94283aa`（commit `7ceb100`）；Release run `50896220920` success；Hub 0.5.1 + 干净镜像 8128（health notes8128/seq8128/version0.5.1）；omarchy/macmini/P16/wow 已落机（current=0.5.1/previous=0.5.0）；wow 冒烟 5/5 PASS；Hub 重建测试 4/4；
- v0.5.0：**1035 passed / 8 ignored**；acceptance 364 秒（热态 323 秒）；check 0 warnings；guardrails OK；tag `a525699`（commit `1f5d20e`）；Release run `50833785907` success；Hub + omarchy/macmini/P16/wow 已落机（Hub health notes8033/seq8044/version0.5.0；wow-smoke 5/5 PASS）；
- v0.4.3：995 passed / 8 ignored；acceptance 247 秒；tag `ef42854`，Release run `50763828695`；
- 测试基线已提高；验收脚本覆盖新增的 UI/引导/打开性能测试；
- 发布回退点：`rollback/pre-v0.5.0-20261221`；v0.5.1 可回滚至 v0.5.0（各端 `previous=0.5.0`；Hub 旧二进制 `bin/runenote.bak-20261222-051612`；Hub 旧数据 `hub-old-20261222-032833` / 备份 `runenote-hub-20261222-032833-pre-rebuild.tar.gz`）。

## v0.5.0「日常顺手」范围（2026-12-21）

来源：用户在真实 wow / P16 使用后反馈的 6 个日常问题，详见 `docs/PLAN-v0.5.0-usability-2026-12-21.md`：
1. 左侧栏信息层级乱、控件多；
2. 点开新文件首帧卡顿（wow，库在 SMB `N:\Obsidian`）；
3. 长标题/路径把预览、重命名、编辑等动作挤出；
4. 配置分散（设置页 + `config.json` + vault `layouts.json`/`views.json`）；
5. 找不到配置入口、不能快速直达；
6. 首次使用无引导，不能一键“让 AI 接管当前笔记”。

原则：不新增云端/账号/重型插件系统；不碰 vault 真源格式；AI 写回仍走 diff 确认；引导状态只写 `config.json` 不写 vault；性能先加测量再改，不以“感觉快了”作为验收。

## 稳定期非目标（v0.4.x/v0.5.x 不做）

以下能力明确暂缓，不作为验收项；未来如需上，需先有可验证的需求与性能基准：

- 知识图谱 / Canvas / 块级数据库（块存储、块引用数据库化）
- 插件市场服务器、付费、账号体系、一键订阅第三方插件
- 自定义 UI 面板、Rust dylib / WASM 插件 ABI、后台自动 hook（`on_save` 等）
- i18n（界面保持中文）
- 移动端（iOS/Android）
- 签名/公证/安装器 / 注册签名（macOS Gatekeeper、Windows SmartScreen 保持手动放行；README §5 已写明）
- Notion / 飞书等双向 API 同步（继续走 Markdown/剪贴板/导出单向）
- **AI 静默自动写文件**（AI 写回必须显式确认或经由 mcp-serve 显式 `allow-all` / `--allow-tool` + `base_sha` 乐观锁）
- 超大 vault 全量 SQLite 索引（只有实测达阈值才评估 `app_dir/index.sqlite` 可丢弃派生索引）

## 后续方向（v0.5 之后按需评估）

- `app_dir/index.sqlite` 可丢弃派生索引（FTS5、标签/大纲/链接），触发条件：vault 规模或延迟实测达阈值；损坏自动回退重建，不进 vault/同步（`docs/PLUGIN-FRAMEWORK-PLAN-2026-12-19.md` §7）。
- 虚拟视图编辑/布局命名新建表单（v0.5 先把配置入口集中；完整编辑表单仍可后置）。
- 更多 recipe：故障复盘、决策记录、发布配方，见 `docs/recipes/`。
