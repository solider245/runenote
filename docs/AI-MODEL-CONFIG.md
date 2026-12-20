# AI 模型配置（chat / embedding / vision）

RuneNote 的 AI 配置位于 `config.json` 的 `ai` 段（`RUNENOTE_APP_DIR` 下的 `config.json`；没有该变量时用平台默认 app 目录）。

自 v0.4.0 起 AI 分三个角色：

| 角色 | 字段 | 用途 |
|---|---|---|
| `chat` | `ai.model` | 对话、改写、总结、翻译、检查笔记、看图问答的主模型 |
| `embedding` | `ai.embedding.model` | 本地语义索引、「相关笔记」排序 |
| `vision` | `ai.vision.model` | 只有用户明确点「让 AI 看这张图」时才使用 |

**旧配置不需要改**：没有 `embedding` / `vision` 时它们默认禁用，chat 的行为和 v0.3.x 完全一致；缺 `confirm_before_send` 时默认开启。

## 三种常用写法

把下面的对象放进 `config.json` 的 `ai` 键（其他配置段保持不动）。

### 1. 一个地址配齐

网关兼容 OpenAI 协议，一个地址、一个 key，三个模型都从同一个地址取。`embedding` / `vision` 只填 `model`，地址和 key 留空即继承顶层。

```json
{
  "ai": {
    "base_url": "http://127.0.0.1:3435/v1",
    "api_key": "local",
    "model": "gemini-2.5-flash-lite",
    "max_tokens": 4096,
    "temperature": 0.7,
    "confirm_before_send": true,
    "embedding": { "base_url": "", "api_key": "", "model": "qwen3-embedding-8b" },
    "vision": { "base_url": "", "api_key": "", "model": "gemini-2.5-flash-lite" }
  }
}
```

### 2. 三个地址三个 key

chat、embedding、vision 分别走不同网关或不同 key（例如 chat 和 vision 在不同机器上）。

```json
{
  "ai": {
    "base_url": "http://127.0.0.1:3435/v1",
    "api_key": "local-chat",
    "model": "gemini-2.5-flash-lite",
    "embedding": {
      "base_url": "http://127.0.0.1:3436/v1",
      "api_key": "local-embedding",
      "model": "qwen3-embedding-8b"
    },
    "vision": {
      "base_url": "http://127.0.0.1:3437/v1",
      "api_key": "local-vision",
      "model": "gemini-2.5-flash-lite"
    }
  }
}
```

### 3. 混合

共享网关地址，但 embedding 用独立 key；vision 用另一个地址、复用顶层 key。每个字段独立决定「用自己」还是「继承顶层」。

```json
{
  "ai": {
    "base_url": "https://gateway.example.com/v1",
    "api_key": "YOUR_GATEWAY_KEY",
    "model": "chat-model",
    "embedding": {
      "base_url": "",
      "api_key": "YOUR_EMBEDDING_KEY",
      "model": "embedding-model"
    },
    "vision": {
      "base_url": "https://vision.example.com/v1",
      "api_key": "",
      "model": "vision-model"
    }
  }
}
```

> 示例里的 `local`、`YOUR_*_KEY` 都是占位符，不是真实 key。请换成自己的 key，并且只写进 `config.json`。

## 字段语义

| 字段 | 类型 | 默认 | 说明 |
|---|---|---|---|
| `base_url` | string | `https://api.openai.com/v1` | chat 地址，也是其他角色的默认地址；OpenAI 兼容，请求会拼 `/chat/completions`、`/embeddings`、`/models` |
| `api_key` | string | 空 | chat key，也是其他角色的默认 key；本地免鉴权网关可以留空 |
| `model` | string | `gpt-4o-mini` | chat 模型；为空则 chat 禁用 |
| `max_tokens` | integer | `4096` | 单次回复上限，允许 `1..=1000000`；运行时 0 回退默认值、过大值 clamp |
| `temperature` | number | `0.7` | 采样温度，允许 `0..=2`；非有限值回退默认值 |
| `confirm_before_send` | boolean | `true` | 发送前确认；关掉它也不会关掉应用前的 diff 确认 |
| `embedding.base_url` | string | 空 | 空则继承 `ai.base_url` |
| `embedding.api_key` | string | 空 | 空则继承 `ai.api_key` |
| `embedding.model` | string | 空 | 空则禁用 embedding；**不会**回退到 chat 模型 |
| `vision.base_url` | string | 空 | 空则继承 `ai.base_url` |
| `vision.api_key` | string | 空 | 空则继承 `ai.api_key` |
| `vision.model` | string | 空 | 空则禁用 vision；**不会**回退到 chat 模型 |

`embedding` / `vision` 对象本身可以整个省略，等价于三个字段都为空。

## 继承优先级

对 `embedding` / `vision` 的每个字段单独解析：

| 字段 | 1. 角色自己的值 | 2. 顶层 `ai` | 3. 都没有时 |
|---|---|---|---|
| `base_url` | 非空则用自己 | 非空则继承 | 角色不可用（有 model 时算错误） |
| `api_key` | 非空则用自己 | 非空则继承 | 仍可尝试请求（本地网关常免鉴权） |
| `model` | 非空则启用 | **不继承** | 角色禁用，不会误发 |

chat 没有独立的 role 对象：它的 `base_url` / `api_key` / `model` 永远来自顶层。

解析时 `base_url` 会去掉首尾空白和末尾 `/`；`api_key` **不会**被 trim（前后有空白会给出提示）。`model` 会去掉首尾空白。

### 来源标记

`runenote ai-config --json`（由整合层提供）会给每个字段标来源：

- `role`：来自 `ai.embedding` / `ai.vision` 的独立配置；
- `top_level`：来自 `ai` 顶层；对 embedding / vision 就是「继承默认」；
- `unset`：未配置。

key 只输出 `{"configured": true/false, "len": 12}` 这样的状态，**绝不输出 key 内容**。

## 校验

整合层提供两个命令：

- `runenote ai-config --check`：校验并给出退出码（有 `error` 时非 0，`warning` / `info` 不阻止通过）；
- `runenote ai-config --json`：输出三个角色的 effective `base_url` / `model` / 来源 / key 状态（redacted），适合脚本或让 AI 读取。

校验规则：

- `model` 为空：`warning`，该角色禁用，不会误发；如果同时填了 `base_url` / `api_key`，会提示它们不会生效；
- 有 `model` 但解析不到 `base_url`：`error`；
- `base_url` 不是 `http(s)://host...`：`error`；末尾有 `/`：`warning`（解析时会自动去掉）；
- `api_key` 未配置：`warning`（本地/免鉴权网关可忽略）；
- `max_tokens` 为 0：`error`；超过上限：`warning`（使用时 clamp）；
- `temperature` 非有限值：`error`；越界：`warning`（使用时 clamp）；
- `confirm_before_send: false`：`info`（应用前 diff 确认仍然强制）。

机器可读结构见同目录的 `ai-config.schema.json`。运行时为了前向兼容会忽略未知字段；schema 故意设 `additionalProperties: false`，用来发现拼写错误（例如把 `embedding` 写成 `embeddingg`）。

## 给 AI 的修改引导

如果你是被要求修改 RuneNote AI 配置的 AI：

1. 先读 `docs/ai-config.schema.json`，只修改 `config.json` 的 `ai` 段，保留其他段和其他未知字段。
2. 不确定地址时不要猜：留空表示继承顶层；不确定模型 id 时不要填，空 `model` 是安全的「禁用」。
3. `embedding` / `vision` 的 `model` 不会继承 chat，必须显式填写才会启用。
4. 永远不要把真实 key 写进文档、聊天回复、日志、提交或测试；需要示例时用 `local` / `YOUR_KEY` 占位。
5. 改完运行 `runenote ai-config --check`；再跑 `--json` 确认来源是 `role` 还是 `top_level`。
6. 不要为了「让配置看起来完整」而填 `base_url` / `api_key`；空值有明确语义。

## 安全说明

- 真实 API key 只放在 `config.json`（RuneNote 会尽量保持 0600 权限），不要写进本文件、对话、日志、截图或测试。
- 用户可见的输出一律走 redacted 摘要：只显示「是否配置」和字符数。
- 本模块的 `Debug` / `Display` 已对 key 做 redacted；但配置持久化（serde `Serialize`）必须保留原 key，所以不要把整个配置结构体序列化进日志。
- 分享配置排错时请先删掉 `api_key` 字段。

## 模型清单

chat 免费档实测见 `AI-FREE-MODELS-2026-12-20.md`（主力 `gemini-2.5-flash-lite`，兜底 `gemini-3.1-flash-lite`）。embedding / vision 的候选与实测由 v0.4.0 的评测 lane 记录；未通过实测前保持 `model` 为空（禁用），不要瞎填。

## 当前范围

本文档和 `ai-config.schema.json` 描述的是纯配置模型（解析、继承、redacted 摘要、校验）。Settings → AI 表单、`runenote ai-config` CLI、状态层集成和实际请求路由由 v0.4.0 的整合 wave 提供；本模块不实现它们，也不改变现有 `ai` 行为。
