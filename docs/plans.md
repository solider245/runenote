# Deferred plans / 以后再做

One line each: what / why deferred / date / condition to come back.
来自 2026-12-20 Darkline 评估（`ops-inspection/docs/darkline-eval-2026-12-20.md`）的取舍见下。

- **UI-free core crate + 平台 feature 矩阵**：把 vault/search/sync/AI 逻辑与 Rune UI 拆开（像 Darkline 的 core/ffi/app），目前单 crate 约 1 万行、桌面三端够用；2026-12-20；等要上 Web/WASM、移动端或要单独 embed 时再拆，拆时加 `cargo tree` 守卫禁止 core 依赖 rune/winit/wgpu。
- **CLI→MCP 单一 schema + MCP server**：v1 已落地（2026-12-21，`runenote mcp-serve` 8 工具、默认 observe、base_sha 乐观锁、脱敏审计、256KiB/8MiB 限额，见 `docs/mcp-serve.md`）；仍待把 CLI 与 MCP input schema 收敛到同一份定义，并按需扩工具/`UNTRUSTED` 标记。
- **Obsidian `![[图片.png]]` 真实嵌入解析**：目前 `wikilinks_to_markdown` 会把图片 embed 当普通链接；2026-12-20；等真实库出现指向库内图片/附件的 wiki embed（当前 0 处实际文件嵌入）再补，解析需支持按文件名/相对路径查库内附件。
- **Hub 重建干净镜像 / 手机外网入口**：已重建干净镜像（2026-12-22，8128 篇，备份/回滚保留，bind 0.0.0.0:8787，token 保护；三端旧 sync-state 已备份并清）；**Tailscale（100.120.8.71:8787，客户端同步）+ Cloudflare Tunnel+Access（hub.565600.xyz，邮箱 OTP）已配好**；附件/只读 Web 与 RuneNote 客户端 Access service token 支持待定。
- **Fluent i18n 多语言**：RuneNote 目前只做中文 UI；2026-12-20；等要发英文/多语言版本再做，届时用英文 `.ftl` 单一真源 + guardrail 检查其它 locale 只复用英文 placeables。
- **tear 风格 model-based seed/replay 测试**：当前 697 个测试覆盖关键路径；2026-12-20；等核心状态机（sync/AI/vault 切换）再出现难复现的序列 bug 时再做，要求失败自动缩到最短并带 replay token。
- **rune-view 可嵌入 widget**：Darkline 的 `rune-view` 是复杂可滚动 tile 视图范本；2026-12-20；等 RuneNote 需要做独立可嵌入的编辑器/阅读器组件或大 PDF/长文虚拟化时再参考。
- **更新点击 E2E / 旧二进制与旧 Vault 清理**：近期三端升级用官方二进制直换+指针+sync 验证；2026-12-20；等要改更新点击链时重跑 E2E；旧 Vault（RuneVault、P16 Documents\\Obsidian Vault）和旧二进制等用户明确确认不用后再清理。

- **多笔记检索 P1（自动附相关笔记 / 跨笔记改写写回 / 范围选择 / 预算进 Settings）**：已随 v0.5.1 发版（2026-12-22）；自动附带 30 秒签名缓存、关键词 AND 零命中 OR 加权回退已收口（v22 ai-leftovers lane）；仍遗留跨笔记改写整篇替换粒度、打开目标笔记清空跨笔记上下文。

- **虚拟视图新建/编辑表单**：v0.4.0 v1 只读；v0.5.1 已补侧栏新建/编辑/删除表单（v22 views-ui lane）。
- **布局自定义增强**：命名新建布局 UI、splitRatio 拖拽、reading 侧栏临时呼出快捷键；settings 分区未 key 的 Rune debug 警告；整库 embedding 索引（8126 次免费请求）已提供 `runenote embed-index` 限额/断点 CLI（v0.5.1），全量构建仍待按需触发观察。
