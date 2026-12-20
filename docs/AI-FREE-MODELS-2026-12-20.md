# 本地网关免费模型实测（L1 free-models，2026-12-20）

> 测试机：omarchy；网关：`http://127.0.0.1:3435/v1`（magpie，OpenAI 兼容）。
> 方法：`GET /v1/models` 读清单与 pricing → 对免费候选各发 2 次短中文请求 → 记录 HTTP、耗时、正文、finish_reason、usage。
> 边界：只测免费候选，不测任何付费模型；只写本文档，不改配置/代码，不写真实 key。

## 一句话结论

**主力（primary）用 `gemini-2.5-flash-lite`，兜底（fallback）用 `gemini-3.1-flash-lite`；Google 额度用尽时的第二兜底用 `intellect-4:free`。** 三个 Gemini flash-lite 实测都在 1 s 级、中文正常、正文非空；`gemini-4-helium` 偏慢且 reasoning 吃 token，`gemma-4-26b-a4b-it` 会把思考过程写进正文，不建议当主力/兜底。

## 1. 候选识别

`/v1/models` 共 29 个条目。免费候选的判定口径：

- `pricing` 为 `0` 或缺失，或 id 带 `:free`；
- Gemini 免费档：`bj-magpie/usa-magpie/generativelanguage-googleapis/gemini-*`，背后是 Google 免费档 key（清单里仍显示名义单价，见下）；
- **排除**一切 `pricing.prompt/completion > 0` 的路由组模型，例如 `bj-magpie/auto/deepseek-v4.1-flash`、`bj-magpie/auto/gemini-4-argon`、`bj-magpie/opencode-go/*` 等，一律不测。

本次实测的 6 个候选：

| # | 模型 id | 清单里的 pricing | 入选理由 |
|---|---|---|---|
| 1 | `bj-magpie/usa-magpie/openrouter/prime-intellect/intellect-4:free` | 无（网关 usage 报 `cost: 0`） | id 带 `:free`，OpenRouter 免费池 |
| 2 | `bj-magpie/usa-magpie/generativelanguage-googleapis/gemini-4-helium` | 无 | pricing 缺失 + Google 免费档 |
| 3 | `bj-magpie/usa-magpie/generativelanguage-googleapis/gemma-4-26b-a4b-it` | `0 / 0` | 明确 0 价 |
| 4 | `bj-magpie/usa-magpie/generativelanguage-googleapis/gemini-2.5-flash-lite` | 名义 `1e-7 / 4e-7` | Google 免费档，flash-lite 最小档 |
| 5 | `bj-magpie/usa-magpie/generativelanguage-googleapis/gemini-3.5-flash-lite` | 名义 `3e-7 / 2.5e-6` | Google 免费档 |
| 6 | `bj-magpie/usa-magpie/generativelanguage-googleapis/gemini-3.1-flash-lite` | 名义 `2.5e-7 / 1.5e-6` | Google 免费档 |

> pricing 说明：`generativelanguage-googleapis/gemini-*` 在 `/v1/models` 里带非零名义单价，但按任务前提这些请求走的是 **Google 免费档 key**，实际不按该单价计费；免费档额度按官方/已知约 **20–500 RPD**（随模型与地区不同），报告结论以此为准。真正的付费路由组（`auto/*`、`opencode-go/*`）未测。

`GET /v1/models` 不带 Authorization 也能返回；聊天请求用占位 `Authorization: Bearer local`。

## 2. 原始实测数据

统一 prompt（两轮）：第 1 轮「用一句话说明 1+1=2，然后只回答 pong」；第 2 轮「用一句话说明为什么天空是蓝色的，然后只回答 pong」。`max_tokens=2048`，`temperature=0`，timeout 60 s。所有请求均 **HTTP 200**，无 429/5xx，无重试。

| 模型（简写） | 轮次 | HTTP | 总耗时 | 正文非空 | finish_reason | prompt / completion / total tokens | 备注 |
|---|---|---|---|---|---|---|---|
| intellect-4:free | 1 | 200 | 11.76 s | 是 | stop | 32 / 1189 / 1221（reasoning 1140） | 推理吃 token |
| intellect-4:free | 2 | 200 | 6.39 s | 是 | stop | 30 / 791 / 821（reasoning 753） | 第二轮更快 |
| gemini-4-helium | 1 | 200 | 10.93 s | 是 | stop | 48 / 18 / 505 | total 远大于 prompt+completion，隐藏 reasoning |
| gemini-4-helium | 2 | 200 | 20.72 s | 是 | stop | 47 / 41 / 1214 | 延迟波动大 |
| gemma-4-26b-a4b-it | 1 | 200 | 13.67 s | 是 | stop | 16 / 10 / 611 | 正文 2004 字符，含 `<thought>` 思考泄漏 |
| gemma-4-26b-a4b-it | 2 | 200 | 48.99 s | 是 | stop | 15 / 1 / 1130 | 正文 4146 字符，几乎全是思考过程 |
| gemini-2.5-flash-lite | 1 | 200 | 0.70 s | 是 | stop | 16 / 30 / 46 | 干净、快 |
| gemini-2.5-flash-lite | 2 | 200 | 0.89 s | 是 | stop | 15 / 25 / 40 | 稳定 |
| gemini-3.5-flash-lite | 1 | 200 | 8.81 s | 是 | stop | 16 / 33 / 49 | 首轮疑似冷启动 |
| gemini-3.5-flash-lite | 2 | 200 | 1.32 s | 是 | stop | 15 / 25 / 40 | 热身后正常 |
| gemini-3.1-flash-lite | 1 | 200 | 0.89 s | 是 | stop | 16 / 25 / 41 | 干净、快 |
| gemini-3.1-flash-lite | 2 | 200 | 1.00 s | 是 | stop | 15 / 27 / 42 | 稳定 |

正文样例（截断）：

- `gemini-2.5-flash-lite`：「1+1=2 是最基本的算术公理……\n\npong」/「天空之所以是蓝色的，是因为空气分子散射太阳光中的蓝光……\n\npong」
- `gemini-3.1-flash-lite`：「1+1=2 是基于皮亚诺公理体系中对自然数加法定义的必然结果。\n\npong」
- `gemini-3.5-flash-lite`：「1+1=2 是基于皮亚诺公理体系和集合论……\n\npong」
- `gemini-4-helium`：「把一个单位与另一个相同的单位合并在一起，结果就是两个单位。\npong」
- `intellect-4:free`：「1+1=2 是因为根据自然数的定义，1 的后继数是 2……\n\npong」
- `gemma-4-26b-a4b-it`：正文开头即 `<thought>*   Task 1: Explain "1+1=2" in one sentence. ...`（思考泄漏）

## 3. 稳定性与延迟结论

- **全部 12 次请求 200 且正文非空**，不存在空正文或 5xx；本次没有触发 429。但这只是一次采样，免费池的 429 仍可能随时出现（尤其 OpenRouter 共享池）。
- **延迟分档**：
  - `gemini-2.5-flash-lite`（0.70 / 0.89 s）与 `gemini-3.1-flash-lite`（0.89 / 1.00 s）最稳，两轮都在 1 s 内；
  - `gemini-3.5-flash-lite` 首轮 8.81 s、次轮 1.32 s，判断为首轮冷启动，热身后同级；
  - `intellect-4:free` 6.39–11.76 s，且每次烧 750–1140 个 reasoning token；
  - `gemini-4-helium` 10.93–20.72 s，波动大，usage 里有大量隐藏 reasoning token；
  - `gemma-4-26b-a4b-it` 最差：13.67–48.99 s，且思考过程直接写进 `content`。
- **中文质量**：5 个模型的中文表述都正常；`gemma` 因思考泄漏不可用。
- **额度可持续性**：Google 免费档 RPD 有限（约 20–500/模型/天），三端如果共用同一把 key 会共享额度；`intellect-4:free` 是 OpenRouter 免费池，没有本地 RPD 概念但会 429、且推理消耗大。

## 4. 推荐

| 角色 | 模型 | 理由 |
|---|---|---|
| **primary 主力** | `bj-magpie/usa-magpie/generativelanguage-googleapis/gemini-2.5-flash-lite` | 两轮最快（<1 s）、非空稳定、中文正常、无 reasoning 开销，日常改/总结/检查够用 |
| **fallback 兜底** | `bj-magpie/usa-magpie/generativelanguage-googleapis/gemini-3.1-flash-lite` | 同为 1 s 级、两轮稳定；与主力分属不同模型，额度互不挤占 |
| 第二兜底（可选） | `bj-magpie/usa-magpie/openrouter/prime-intellect/intellect-4:free` | 唯一不依赖 Google 额度的免费池；慢一些、推理吃 token，适合前两者 429 时救急 |

如果更看重「最新一代」而不是极限延迟，可把 `gemini-3.5-flash-lite` 换进 fallback 位置（热身后 ~1.3 s）。不推荐 `gemini-4-helium`（慢且 reasoning 不可控）和 `gemma-4-26b-a4b-it`（思考泄漏）。

## 5. RuneNote 配置建议（占位，不在本 lane 落地）

RuneNote 的设置项是 Base URL / API Key / 模型（`src/state.rs` 的 `AiConfig`，请求打到 `{base_url}/chat/completions`，「测试连接」打 `{base_url}/models`）。三端建议一致：

```json
"ai": {
  "base_url": "http://127.0.0.1:3435/v1",
  "api_key": "local",
  "model": "bj-magpie/usa-magpie/generativelanguage-googleapis/gemini-2.5-flash-lite"
}
```

- `api_key` 必须是**非空占位**：`src/ai.rs` 在 key 为空时直接返回错误，网关本身不校验真实 key，填 `local` 即可。
- 兜底模型在 UI 里手动切换为 `.../gemini-3.1-flash-lite`；RuneNote 目前没有自动 fallback，需要人切或后续做多模型配置。
- `base_url` 必须以 `/v1` 结尾（代码会拼 `/chat/completions` 与 `/models`），不要带尾斜杠。

## 6. 注意事项

1. **隐私/数据策略（最重要）**：Google 免费档与 OpenRouter 免费模型都可能把请求内容用于产品改进/训练。RuneNote 会把笔记正文发给模型，**私有笔记请谨慎**；需要更强隐私时用付费档或本地模型。
2. **Google 免费额度**：约 20–500 RPD，按模型计；三端共用同一 key 时额度共享。白天正常使用足够，批量处理整库笔记会很快耗光，建议遇到 429 时切到 `intellect-4:free` 或等次日。
3. **OpenRouter 共享池**：`intellect-4:free` 高峰期可能 429 或排队；本次未复现，但要预期重试/切模型。
4. **reasoning 吃 token**：`intellect-4:free` 一个「1+1」就烧 750–1140 reasoning token；`gemini-4-helium`/`gemma` 的 `total_tokens` 也远大于可见 completion。RuneNote 默认 `max_tokens=4096`，长笔记总结时要留意被推理吃掉配额。
5. **清单里的 pricing 只是名义价**：`generativelanguage-googleapis/gemini-*` 显示非零单价，但实际走免费档 key；判断是否付费应以实际 key/账户为准，不要只看 `/v1/models`。
6. **`/v1/models` 不含 `:free` 标记以外的免费信息**：免费属性来自 pricing 缺失/0、id 后缀和已知 key 类型，未来清单变化需要重测。
7. 本次只是 2 次短请求采样；正式使用前建议让主线在三端各跑一次真实库冒烟（改/总结/检查/查笔记）。

## 7. 复现

```bash
# 1) 列模型与 pricing
curl -s http://127.0.0.1:3435/v1/models | python3 -m json.tool | less

# 2) 单次短请求（占位 key，不写真实 key）
curl -sS --max-time 60 http://127.0.0.1:3435/v1/chat/completions \
  -H 'Content-Type: application/json' \
  -H 'Authorization: Bearer local' \
  -d '{"model":"bj-magpie/usa-magpie/generativelanguage-googleapis/gemini-2.5-flash-lite","messages":[{"role":"user","content":"用一句话说明 1+1=2，然后只回答 pong"}],"max_tokens":2048,"temperature":0}'
```
