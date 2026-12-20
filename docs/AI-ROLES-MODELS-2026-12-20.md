# AI 角色模型实测（embedding / vision，2026-12-20）

> Lane：`eval-roles-models`（Wave 1，只写本文档）。
> 依据：`docs/PLAN-v0.4.0-ai-model-links-layout-2026-12-20.md` §1.1–§1.3/§2/§3、`docs/AI-FREE-MODELS-2026-12-20.md`。
> 测试机：omarchy；网关：`http://127.0.0.1:3435/v1`（magpie，OpenAI 兼容）。
> 边界：只测免费候选，**不测任何付费模型**；不改配置/代码；不写真实 key（文中 key 一律为占位 `local` 或 `<...>`）。
> 方法：`GET /v1/models` 识别候选 → 每个候选最多 2 次短请求 → 记录 HTTP/耗时/维度或内容。

## 一句话结论

- **Embedding 主力：`gemini-embedding-2` 可用**（3072 维、L2 归一化、1.7–3.0 s、无 NaN）；`qwen3-embedding-8b` **不可用**（404，opencode-go 路由在 Magpie 里已关闭，属付费路由组）。**目前没有第二个可用的 embedding 兜底** → 兜底槽位建议留空、失败时退回关键词。
- **Vision 主力：`gemini-2.5-flash-lite`；兜底：`gemini-3.1-flash-lite`**。两者都能通过 OpenAI 兼容 `content:[{type:"text"},{type:"image_url",...}]` 正确读图，均在 1.5 s 级。
- **Chat 保持 `gemini-2.5-flash-lite`**（前一 lane 已实测，本文不重复）。

## 1. 候选识别（`GET /v1/models`）

`GET /v1/models`：**HTTP 200，0.46 s，共 29 个条目**。关键事实：

- **清单里没有任何 embedding 模型**（无 `*embedding*` id）。`gemini-embedding-2` 虽然可用，但**不在清单里**，所以设置界面若从 `/v1/models` 拉列表可能看不到它，需要手填 id。
- vision 候选在清单里：`gemini-2.5-flash-lite`、`gemini-3.1-flash-lite`（同属 `bj-magpie/usa-magpie/generativelanguage-googleapis/`）。

| 角色 | 模型 id | 清单 pricing（名义） | 入选/排除理由 |
|---|---|---|---|
| embedding | `bj-magpie/usa-magpie/generativelanguage-googleapis/gemini-embedding-2` | 不在清单，无 pricing 字段 | 任务指定候选；Google 免费档 key |
| embedding | `bj-magpie/usa-magpie/opencode-go/qwen3-embedding-8b` | 不在清单；`opencode-go/*` 是付费路由组 | 任务指定候选；实测被拒（见下） |
| vision | `bj-magpie/usa-magpie/generativelanguage-googleapis/gemini-2.5-flash-lite` | prompt `1e-7` / completion `4e-7` | Google 免费档；chat 主力同款，已证中文与延迟 |
| vision | `bj-magpie/usa-magpie/generativelanguage-googleapis/gemini-3.1-flash-lite` | prompt `2.5e-7` / completion `1.5e-6` | Google 免费档；前一 lane chat 实测 1 s 级 |

> pricing 说明沿用 `docs/AI-FREE-MODELS-2026-12-20.md`：`generativelanguage-googleapis/gemini-*` 显示的是名义单价，这些请求走 Google 免费档 key，实际不按该单价计费；真正的付费路由组（`auto/*`、`opencode-go/*`）一律不测。

## 2. 实测数据

请求统一：`Authorization: Bearer local`，`temperature=0`，timeout 90 s。测试图片为程序生成的 320×200 PNG（1.3 KB，非真实笔记截图）：白底、左上红色矩形、右上黑色横条、左下绿色三角形、右下蓝色椭圆。

### 2.1 Embedding（`POST /embeddings`）

| 模型（简写） | 尝试 | 输入 | HTTP | 耗时 | dim | NaN | 备注 |
|---|---|---|---|---|---|---|---|
| `gemini-embedding-2` | 1 | `["测试文本","第二句"]` | **200** | 2.99 s | **3072** | 否 | `usage` 为 `null` |
| `gemini-embedding-2` | 2 | `"单条输入检查"` | **200** | 1.67 s | **3072** | 否 | L2 norm = 1.0000（已归一化） |
| `qwen3-embedding-8b` | 1 | `["测试文本","第二句"]` | **404** | 0.31 s | — | — | 见下方原因；不再重试 |

`qwen3-embedding-8b` 的 404 正文（截断）：

> `OpenCode Go is switched off in Magpie, so "opencode-go/qwen3-embedding-8b" is not served; switch it on again in Magpie's Providers to use it …`

结论：该 id 当前不可用；`opencode-go` 属于付费路由组，即使开启也不符合「只用免费」的前提，**不配置**。

### 2.2 Vision（`POST /chat/completions`，图片消息）

| 模型（简写） | HTTP | 耗时 | finish | prompt / completion / total | 描述正确性 |
|---|---|---|---|---|---|
| `gemini-2.5-flash-lite` | **200** | 1.52 s | stop | 293 / 61 / 354 | ✅ 白底、红矩形左上、黑线右上、绿三角左下、蓝椭圆右下，全部正确 |
| `gemini-3.1-flash-lite` | **200** | 1.56 s | stop | 1127 / 78 / 1205 | ✅ 同上，全部正确（图片 token 计费明显更高） |

原文摘录：

- `gemini-2.5-flash-lite`：「这张图片的背景是白色的。左上角有一个红色的矩形。右上角有一条黑色的直线。左下角有一个绿色的三角形。右下角有一个蓝色的椭圆形。」
- `gemini-3.1-flash-lite`：「这张图片的背景颜色为白色。图片中共有四个图形……左上角：一个红色的长方形；右上角：一条黑色的水平直线；左下角：一个绿色的三角形；右下角：一个蓝色的椭圆形。」

> 注：测试图里的蓝色图形是 120×80 的椭圆，模型说「椭圆形」是准确的。两轮均为单次采样；耗时含网关转发，未做冷/热启动区分。本次**没有 429**，未触发重试分支。

## 3. 推荐

| 角色 | 主力 | 兜底 | 说明 |
|---|---|---|---|
| chat | `.../gemini-2.5-flash-lite` | `.../gemini-3.1-flash-lite` | 保持现状，不因本文改动 |
| embedding | `.../gemini-embedding-2`（3072 维） | **无（留空）** | 唯一可用候选；`qwen3-embedding-8b` 不可用。兜底空 = 角色禁用，应用层退回关键词/标题相关 |
| vision | `.../gemini-2.5-flash-lite` | `.../gemini-3.1-flash-lite` | 两者均通过；主力延迟略低、prompt token 少 |

Embedding 索引注意：dim 固定 **3072**，`vectors.bin` 按 f32 存每条约 12 KiB；`manifest.json` 应记录 model + dim，模型或维度变化时必须整库重建。

### 3.1 模式 A：1 地址 3 模型（本机推荐）

网关不校验 key，但 RuneNote `src/ai.rs` 在 key 为空时直接报错，所以 `api_key` 必须是非空占位：

```json
"ai": {
  "base_url": "http://127.0.0.1:3435/v1",
  "api_key": "local",
  "model": "bj-magpie/usa-magpie/generativelanguage-googleapis/gemini-2.5-flash-lite",
  "embedding": { "model": "bj-magpie/usa-magpie/generativelanguage-googleapis/gemini-embedding-2" },
  "vision": { "model": "bj-magpie/usa-magpie/generativelanguage-googleapis/gemini-2.5-flash-lite" }
}
```

`embedding/vision` 的 `base_url`、`api_key` 留空即继承顶层（PLAN §1.1）。

### 3.2 模式 B：3 地址 3 key（模板，未在本机实测）

本机只有一个网关地址，下面的地址/ key 均为**占位符**，按实际 provider 替换；不要把真实 key 写进文档或日志：

```json
"ai": {
  "base_url": "https://chat-gateway.example/v1",
  "api_key": "<CHAT_KEY>",
  "model": "bj-magpie/usa-magpie/generativelanguage-googleapis/gemini-2.5-flash-lite",
  "embedding": {
    "base_url": "https://embed-gateway.example/v1",
    "api_key": "<EMBED_KEY>",
    "model": "bj-magpie/usa-magpie/generativelanguage-googleapis/gemini-embedding-2"
  },
  "vision": {
    "base_url": "https://vision-gateway.example/v1",
    "api_key": "<VISION_KEY>",
    "model": "bj-magpie/usa-magpie/generativelanguage-googleapis/gemini-2.5-flash-lite"
  }
}
```

适用场景：chat/vision/embedding 分别走不同 key 或不同 provider，额度互不挤占。`runenote ai-config --json` 应显示三个 role 均为「独立」来源。

### 3.3 模式 C：混合（共享网关 + embedding 独立 key）

chat 与 vision 共用本机网关，embedding 走独立地址/ key（例如单独一把 Google 免费 key，避免整库索引把 chat 额度打光）：

```json
"ai": {
  "base_url": "http://127.0.0.1:3435/v1",
  "api_key": "local",
  "model": "bj-magpie/usa-magpie/generativelanguage-googleapis/gemini-2.5-flash-lite",
  "vision": { "model": "bj-magpie/usa-magpie/generativelanguage-googleapis/gemini-3.1-flash-lite" },
  "embedding": {
    "base_url": "https://embed-gateway.example/v1",
    "api_key": "<EMBED_KEY>",
    "model": "bj-magpie/usa-magpie/generativelanguage-googleapis/gemini-embedding-2"
  }
}
```

也可以反过来（embedding 继承网关、vision 独立），解析规则相同。

## 4. 不可用原因与禁用建议

| 模型 | 问题 | 建议 |
|---|---|---|
| `bj-magpie/usa-magpie/opencode-go/qwen3-embedding-8b` | 404：opencode-go 在 Magpie 中已关闭；该路由组为付费 | **禁用，不配置**。除非明确启用付费且用户同意 |
| `.../gemma-4-26b-a4b-it` | 0 价但把思考过程写进正文（前一 lane 实测） | 不用于 chat/vision；不要因为 0 价选它 |
| `.../gemini-4-helium` | 10.9–20.7 s，隐藏 reasoning 吃 token（前一 lane 实测） | 不推荐做 vision 主力 |
| `.../gemini-3.5-flash-lite` | 本次未测 vision | 可作为第二兜底候选，需另行实测 |
| TTS / transcribe 系列 | 不是 chat/embedding/vision 模型 | 不配置到三槽位 |
| embedding 兜底槽位 | 没有第二个通过实测的免费 embedding | **留空**（角色禁用）；429 时退回关键词，不要拿 chat 模型顶替 |

如果后续实测中 embedding 全部不通：先**禁用 embedding 槽位**，应用按 PLAN §1.2 退回关键词/标题相关，不影响打开笔记。

## 5. 免费额度与隐私提醒

1. **额度**：Google 免费档约 20–500 RPD/模型/天（随模型与地区），三端共用同一 key 会共享额度。embedding 响应没有 `usage`，无法从网关侧统计 token/费用，只能按请求数估算。
2. **429**：遇到就记录并停止该模型重试；切兜底或等次日。本次未出现 429。
3. **隐私（最重要）**：免费档可能把请求内容用于产品改进/训练。embedding 会把**笔记正文**发给 provider，vision 会把**图片**发出；私有笔记/截图请谨慎，敏感内容不要走免费档。
4. **图片限制**：应用侧每次最多 2 张、单张 ≤4 MiB（PLAN §1.3）；本次测试图仅 1.3 KB。
5. **pricing 不可全信**：清单里的名义单价不代表实际计费；判断是否付费以 key/账户为准。
6. **清单会变**：`gemini-embedding-2` 目前不在 `/v1/models` 里却可用，未来可能变；模型/dim 变化时重建索引。

## 6. 复现

```bash
# 1) 模型清单与 pricing
curl -s http://127.0.0.1:3435/v1/models -H 'Authorization: Bearer local' | python3 -m json.tool

# 2) embedding（成功候选）
curl -sS http://127.0.0.1:3435/v1/embeddings \
  -H 'Content-Type: application/json' -H 'Authorization: Bearer local' \
  -d '{"model":"bj-magpie/usa-magpie/generativelanguage-googleapis/gemini-embedding-2","input":["测试文本","第二句"]}'

# 3) 生成测试 PNG + vision 请求（不依赖真实截图）
python3 - <<'EOF'
import base64, json, urllib.request
from PIL import Image, ImageDraw
img = Image.new('RGB', (320, 200), (255, 255, 255))
d = ImageDraw.Draw(img)
d.rectangle([20, 20, 120, 80], fill=(220, 30, 30))          # 红矩形 左上
d.ellipse([180, 100, 300, 180], fill=(30, 60, 220))         # 蓝椭圆 右下
d.polygon([(30, 180), (90, 180), (60, 120)], fill=(30, 160, 60))  # 绿三角 左下
d.rectangle([180, 40, 300, 46], fill=(0, 0, 0))             # 黑横条 右上
img.save('/tmp/opencode/eval_vision.png')
uri = 'data:image/png;base64,' + base64.b64encode(open('/tmp/opencode/eval_vision.png','rb').read()).decode()
body = {"model":"bj-magpie/usa-magpie/generativelanguage-googleapis/gemini-2.5-flash-lite",
        "messages":[{"role":"user","content":[
            {"type":"text","text":"请描述这张图片：背景颜色，以及每个图形的颜色、形状和大致位置。"},
            {"type":"image_url","image_url":{"url":uri}}]}],
        "max_tokens":400, "temperature":0}
req = urllib.request.Request('http://127.0.0.1:3435/v1/chat/completions',
    data=json.dumps(body).encode(),
    headers={'Content-Type':'application/json','Authorization':'Bearer local'}, method='POST')
print(json.load(urllib.request.urlopen(req, timeout=90))['choices'][0]['message']['content'])
EOF
```

## 7. 本 lane 文件边界

- 只新增本文档：`docs/AI-ROLES-MODELS-2026-12-20.md`。
- 未修改配置/代码/其他文档；未 commit / push。工作区中 `src/*` 的改动属于其他 lane，与本 lane 无关。
