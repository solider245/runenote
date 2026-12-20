# v0.3.10 AI 主线（2026-12-20）— 剩余内容并行处理

> 背景：三端 vault 已对齐 NAS `notes/Obsidian`（8126 篇），Hub 自动同步暂停并保留备份。
> 三端 AI config 目前仍是默认 `https://api.openai.com/v1` + `gpt-4o-mini` + 空 key，需要接本地网关免费模型并做真实库验收。

## 并行 lane

| Lane | 类型 | 任务 | 文件所有权 |
|---|---|---|---|
| L1 `free-models` | 实测 | 探测本地 magpie 网关（omarchy 3435）可用免费模型，跑短中文 prompt 测 HTTP/延迟/正文/稳定性，选主力+兜底，写 `docs/AI-FREE-MODELS-2026-12-20.md`；不改任何配置 | `docs/AI-FREE-MODELS-2026-12-20.md` |
| L2 `ai-chats-vault` | 代码 | 把 AI 对话从 `app_dir/ai-chats.json` 改为 Vault 内 `.runenote/ai-chats.json`（Vault 级同步，三端经 Syncthing 共享）；兼容旧 app_dir 文件迁移、Vault 切换保存/加载、写权限 0600 原子写、忽略隐藏目录不影响扫描；补测试 | `src/state.rs`, `src/acceptance_tests.rs`（必要时 `src/app.rs`） |
| L3 `multi-note-plan` | 方案 | 盘点当前 AI 仅附当前笔记的限制，给出最小「查笔记/相关笔记」多笔记检索方案（检索源、摘要预算、引用、UI 入口、安全/不可信内容框定、分阶段验收）；写 `docs/AI-MULTI-NOTE-PLAN-2026-12-20.md`；不改代码 | `docs/AI-MULTI-NOTE-PLAN-2026-12-20.md` |
| 主线 | 配置/验收 | 根据 L1 结果把三端 AI config 配到本地网关免费模型；用真实 8126 篇库做连通/AI 冒烟（改/总结/检查/查笔记能跑则验）与日志检查；合并 L2、全量测试、必要时 v0.3.10 发版与三端回落 | 三端 config、docs/changelog、release |

## 红线

- AI 只用免费模型；不写入真实 key（本地网关占位 `local` 即可）。
- 不改 Vault 内容/目录结构/文件名；不动 Hub 数据；旧副本不删。
- 不写真实 vault 的测试产物；测试用临时目录。

## 验收

- L1 报告有真实 HTTP/耗时/结论；L2 新测试 + 现有测试全过；L3 方案可直接拍板开工。
- 三端 AI 配置一致、base_url/免费 model 正确、真实库直接冒烟 200 且响应非空；有错误则写入日志。


## 进度（2026-12-20 傍晚）

- L1 完成：`docs/AI-FREE-MODELS-2026-12-20.md`；primary `gemini-2.5-flash-lite`（0.70/0.89s），fallback `gemini-3.1-flash-lite`，第二兜底 `intellect-4:free`。
- L2 完成：AI chats 移至 vault `.runenote/ai-chats.json`（旧 app_dir 启动迁移、vault 切换隔离、0600 原子写）；703 tests 通过。
- L3 完成：`docs/AI-MULTI-NOTE-PLAN-2026-12-20.md`，推荐 P0 显式「查笔记」只读检索。
- 主线配置/冒烟完成：三端 AI 统一本地网关 `gemini-2.5-flash-lite`（P16 LAN 用 magpie caller key），真实 `AI_GUIDE.md` 冒烟三端 HTTP 200 / 1.1–2.6s / 正文非空；见 `docs/AI-REAL-SMOKE-2026-12-20.md`。
- P0「查笔记」实现完成：`src/ai.rs`/`src/state.rs`/`src/view/right_panel.rs`/`src/view/mod.rs`/`src/acceptance_tests.rs`；新增 17 tests；全量 **720 passed / 4 ignored**，cargo check 0 warnings；`scripts/run-acceptance.sh` 全绿（260 秒）。


## 发布结果

- v0.3.10 tag `fc7f8b7`；Release run `50612002756` success；assets Linux `34d04c49…` / mac `6bcccca6…` / Windows `a63cb335…`；R2 latest sha `79f5da92…`。
- 三端升级 0.3.10（P16 pid 10516 扫描 8126 篇 655ms），AI/vault/sync 配置保留；Hub 升级 0.3.10（数据 8033/seq8044 未动）。
- 遗留：P1 多笔记自动附相关笔记/跨笔记写回、Google 免费额度/隐私注意、Hub 干净镜像未重建。
