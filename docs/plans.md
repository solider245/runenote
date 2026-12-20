# Deferred plans / 以后再做

One line each: what / why deferred / date / condition to come back.
来自 2026-12-20 Darkline 评估（`ops-inspection/docs/darkline-eval-2026-12-20.md`）的取舍见下。

- **UI-free core crate + 平台 feature 矩阵**：把 vault/search/sync/AI 逻辑与 Rune UI 拆开（像 Darkline 的 core/ffi/app），目前单 crate 约 1 万行、桌面三端够用；2026-12-20；等要上 Web/WASM、移动端或要单独 embed 时再拆，拆时加 `cargo tree` 守卫禁止 core 依赖 rune/winit/wgpu。
- **CLI→MCP 单一 schema + MCP server**：RuneNote 已有 CLI 和 MCP 客户端管理，但还没有对外 MCP server；2026-12-20；等要让远端 agent/Alma 通过 MCP 操作 vault 时再做，届时 input schema 从同一份 clap/command 定义生成，必须带 `--root` 约束、16MiB 结果上限、不可信笔记正文的 `UNTRUSTED` 前缀/`_meta.untrustedContent`。
- **Obsidian `![[图片.png]]` 真实嵌入解析**：目前 `wikilinks_to_markdown` 会把图片 embed 当普通链接；2026-12-20；等真实库出现指向库内图片/附件的 wiki embed（当前 0 处实际文件嵌入）再补，解析需支持按文件名/相对路径查库内附件。
- **Hub 重建干净镜像 / 手机外网入口**：当前 Hub 是旧的混合数据（8033 篇，含 17 篇测试笔记 + 不全上传），已备份并停写，日常用 NAS+Syncthing；2026-12-20；等要做手机或外网访问时，从 NAS `notes/Obsidian` 重建 Hub、清掉三端旧 `sync-state.json`，再决定是否把附件/只读 Web 放进 Hub。
- **Fluent i18n 多语言**：RuneNote 目前只做中文 UI；2026-12-20；等要发英文/多语言版本再做，届时用英文 `.ftl` 单一真源 + guardrail 检查其它 locale 只复用英文 placeables。
- **tear 风格 model-based seed/replay 测试**：当前 697 个测试覆盖关键路径；2026-12-20；等核心状态机（sync/AI/vault 切换）再出现难复现的序列 bug 时再做，要求失败自动缩到最短并带 replay token。
- **rune-view 可嵌入 widget**：Darkline 的 `rune-view` 是复杂可滚动 tile 视图范本；2026-12-20；等 RuneNote 需要做独立可嵌入的编辑器/阅读器组件或大 PDF/长文虚拟化时再参考。
- **更新点击 E2E / 旧二进制与旧 Vault 清理**：近期三端升级用官方二进制直换+指针+sync 验证；2026-12-20；等要改更新点击链时重跑 E2E；旧 Vault（RuneVault、P16 Documents\\Obsidian Vault）和旧二进制等用户明确确认不用后再清理。

- **多笔记检索 P1（自动附相关笔记 / 跨笔记改写写回 / 范围选择）**：P0 只读「查笔记」已上线（2026-12-20）；自动附相关笔记、跨笔记改写 diff 确认、当前文件夹范围等按 `docs/AI-MULTI-NOTE-PLAN-2026-12-20.md` 留到后续视使用情况再做。

- **虚拟视图新建/编辑表单**：v0.4.0 v1 支持 `.runenote/views.json` + 侧栏查看/过滤 + 设置删除；新建/编辑输入表单需在 state 增加表单字段后接 UI（2026-12-20 延后）。
- **布局自定义增强**：命名新建布局 UI、splitRatio 拖拽、reading 侧栏临时呼出快捷键；settings 分区未 key 的 Rune debug 警告；整库 embedding 索引（8126 次免费请求）待按需触发观察。
