# RuneNote AI 三端配置与真实库冒烟（2026-12-20）

## 配置（三端统一）

- 主模型：`bj-magpie/usa-magpie/generativelanguage-googleapis/gemini-2.5-flash-lite`（本地网关免费档；实测 0.7–0.9s）
- 兜底模型（手动切换）：`.../gemini-3.1-flash-lite`；第二兜底（Google 额度耗尽时）：`bj-magpie/usa-magpie/openrouter/prime-intellect/intellect-4:free`
- 三端 `ai.max_tokens=4096`、`temperature=0.2`；config 备份 `config.json.bak-20261220-ai-align`（各自 app 目录）
- omarchy：`base_url=http://127.0.0.1:3435/v1`，`api_key=local`
- macmini：`base_url=http://127.0.0.1:3435/v1`，`api_key=local`
- P16：`base_url=http://192.168.1.214:3435/v1`，`api_key` = magpie caller key（`bendi`，只存在本机 0600 config，不写文档/日志；LAN 请求需要它，`local` 只对 loopback 生效）

## 真实库冒烟

素材：真实 Obsidian 库 `notes/Obsidian`（8126 篇）中的 `AI_GUIDE.md`（1,273 字节），通过各自机器已配置的 base_url/model/key 发一条「请用 2-3 条要点总结这篇笔记」的非流式请求（system 里附当前笔记；不打印笔记正文）。

| 端 | 结果 | 耗时 | 正文 | usage |
|---|---|---:|---|---|
| omarchy | HTTP 200，JSON 正常 | 1.22 s | 非空 177 字符，中文正确 | prompt 407 / completion 96 / total 503 |
| macmini | HTTP 200，JSON 正常 | 1.28 s | 非空 185 字符，中文正确 | prompt 407 / completion 98 / total 505 |
| P16 配置端点 | HTTP 200（从 omarchy 用同 endpoint/key 复核，UTF-8 正常） | 1.08 s | 非空 167 字符，中文正确 | prompt 407 / completion 92 / total 499 |
| P16 本机 PowerShell | HTTP 200，`non_empty=true`（Windows PowerShell 5 控制台显示有编码乱码，不影响 app 的 UTF-8 JSON 解析） | 2.59 s | 非空 | — |

补记：P16 随后按新配置重启 0.3.9（pid 30116，`scan 8126 notes in 482 ms`），vault 为 `C:\Users\xiebing\notes\Obsidian`。

## 注意 / 限制

- Google 免费档约 20–500 RPD，三端共用同一个 key/项目会共享额度；超限时手动在设置里切到 `gemini-3.1-flash-lite` 或 `intellect-4:free`（RuneNote 目前单选模型，无自动 fallback）。
- 免费档可能把输入用于产品改进；私有笔记请谨慎，需要更强隐私时改用付费或本地模型。
- 以上为直接 HTTP 冒烟（等价于 RuneNote `ai.rs` 的请求形状），不是逐按钮 GUI 点击 E2E；AI 面板按钮/会话 UI 由单元与 acceptance tests 覆盖。


## 发布后状态（v0.3.10）

- 三端升级 v0.3.10 后配置保留：omarchy/mac/P16 的 vault=`notes/Obsidian`、sync 停写/hub 空、AI `gemini-2.5-flash-lite`。
- P16 重启 v0.3.10 pid 10516 → `scan 8126 notes in 655 ms`。
- Hub 升级 0.3.10 但数据未动：`notes=8033 / seq=8044`；旧二进制备份 `bin/runenote.bak-20261220-182955`。


## v0.4.0 三槽位落机（2026-12-20 深夜）

- 三端 config 均新增 `ai.embedding.model=bj-magpie/usa-magpie/generativelanguage-googleapis/gemini-embedding-2`、`ai.vision.model=.../gemini-2.5-flash-lite`，`base_url/api_key` 留空继承顶层 chat（omarchy/mac 走 127.0.0.1:3435，P16 走 192.168.1.214:3435 + LAN caller key）。`confirm_before_send=true`。
- `runenote 0.4.0 ai-config --check`：三端 exit 0；redacted 输出三角色均启用、key 仅“已配置（N 字符）”；备份 `config.json.bak-20261220-v040-ai-roles`。
- 说明：`gemini-embedding-2` 不在网关 `/v1/models` 清单中，设置界面下拉看不到，需手填完整 id；`qwen3-embedding-8b` 404 不可用（见 `docs/AI-ROLES-MODELS-2026-12-20.md`）。
