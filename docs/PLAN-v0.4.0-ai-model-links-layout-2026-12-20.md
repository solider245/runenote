# RuneNote v0.4.0 方案：AI 三模型 + 自动链接 + 双确认 + 三套布局（2026-12-20）

> 状态：**用户已确认（2026-12-20 20:15）**，按本计划执行。基线 `main@8fcaea9`（v0.3.10）。
> 用户已确认：加 embedding + vision；1 地址或 3 地址/3 key 均可；双确认；布局一次 3 套可切换 + 自定义接口；笔记默认预览；文件夹物理结构不动、AI 检索走逻辑层、软链接只留逃生口。

## 0. 目标与红线

**目标**
- AI 能力从「单一 chat 模型」升级为 **chat / embedding / vision 三槽位**，同时支持「一个地址 + 一个 key 配齐三模型」和「三个地址 + 三个 key 分别配置」。
- 自动「出链 / 反链 / 未链接提及 / 相关笔记」；AI 相关笔记用本地 embedding 索引排序；相关/显式链接计算是自动的，**写回文件必须确认**。
- 所有 AI 动作与写入都走**双确认**：发送前确认（可关？默认开）+ 应用前 diff 确认（永远不可跳过）。
- 3 套完整布局可切换（默认/沉浸阅读/创作），并留 `layouts.json` 可自定义接口；物理文件夹不动，新增虚拟视图（保存搜索）；默认打开现有笔记 = 预览。
- 全程纯 Markdown + 单 crate + `#![deny(unsafe_code)]`；不新增 crate 依赖；不自动搬文件、不改文件名、不写真实 API key 到文档/日志。

**非目标**
- 不做向量数据库/ANN/新服务、不做图谱、不做插件 UI API、不做跨笔记自动改稿（P1 后议）、不做软链接自动创建、不做布局拖拽式 IDE builder。
- 不重建 Hub 干净镜像、不动旧 Vault/旧副本（既有遗留继续保留）。

## 1. 关键设计决定（执行契约）

### 1.1 AI 模型配置：向后兼容 + 角色继承 + 可给 AI 修改

`config.json` 的 `ai` 保留现有 `base_url/api_key/model/max_tokens/temperature` 作为 **chat 与默认地址**，新增可选 `embedding` / `vision` 对象：

```json
{
  "ai": {
    "base_url": "http://...:3435/v1",
    "api_key": "local",
    "model": "chat-model",
    "max_tokens": 4096,
    "temperature": 0.2,
    "confirm_before_send": true,
    "embedding": { "base_url": "", "api_key": "", "model": "" },
    "vision": { "base_url": "", "api_key": "", "model": "" }
  }
}
```

解析规则（`AiConfig::role(role)`）：
- 每个 role 的 `base_url` 为空 → 继承顶层 `ai.base_url`；`api_key` 为空 → 继承顶层 `ai.api_key`；`model` 为空 → 该能力禁用（不会误发）。
- 一个地址/key：`embedding/vision` 只填 `model`；三个地址/key：各自填 `base_url/api_key/model`；也支持混合（如共享网关、embedding 独立 key）。
- 旧 config 无新字段 → 默认空对象，完全兼容；新字段解析失败走安全默认（角色禁用 + 日志）。
- 给 AI 的修改引导：
  - `docs/AI-MODEL-CONFIG.md`：三种模式的完整 JSON 示例、继承表、字段语义、校验命令、免费模型清单、安全红线（不写真实 key）。
  - 机器可读 schema：`docs/ai-config.schema.json`。
  - CLI：`runenote ai-config --json`（输出三 role 的 effective base_url/model/来源「继承/独立」、key 只显示是否已配置，绝不输出 key）；`runenote ai-config --check`（校验并退出码）。
  - Settings → AI 表单：Chat / Embedding / Vision 三段，带「继承默认」占位提示和来源徽标；key 只显示已配置状态。
- 初始模型：chat 维持 `gemini-2.5-flash-lite`；embedding / vision 候选先由实测 lane 验证（免费档），未通过前默认禁用并记录原因，不瞎填。

### 1.2 Embedding 索引（本地派生，不进 Vault）

- 客户端：复用 OpenAI 兼容 `POST {base_url}/embeddings`，兼容 1 地址/3 地址。
- 缓存位置：`app_dir/ai-index/<vault-key>/`（不放进 Vault、不随 Syncthing 同步、可重建）：
  - `manifest.json`（version、model、dim、按 rel 的 sha256/向量偏移/时间）
  - `vectors.bin`（紧凑 f32/f16 数组，具体按实测 dim 定；先支持 JSON 之外的简单二进制）
- 增量：只在明示「重建相关笔记索引」或后台显式开启时运行；跳过 sha256 未变笔记；失败记录日志、继续其他文件；不阻塞打开/编辑。
- 查询：余弦 top-k（默认 5），8126 篇级线性扫描可接受；显示「语义相关」来源与分数；未建索引时退回关键词/标题相关或只显示显式链接，不报错。
- 不做自动写链接：相关笔记只能点「插入链接/转为链接」→ 走 diff 确认。

### 1.3 Vision（显式、受控）

- `vision` 角色配置后启用；只有用户明确点「让 AI 看这张图 / 图片转文字」才发图。
- 支持 Vault 内 `assets/**.png|jpg|jpeg|gif|webp` 与 `_attachments` 图片（只读安全解析），每次最多 2 张、单张 ≤4 MiB；转成 `image_url` data URI 放进 chat content 数组。
- 上限/超时/错误走 `friendly_*` 中文提示并写日志；不在普通文本动作里偷偷附图片。

### 1.4 自动链接（出链 / 反链 / 未链接提及 / 相关）

- 新增 `src/links.rs` 纯逻辑：
  - **出链**：当前笔记的 `[[target]]`/`[[target|alias]]`（含未解析目标标记）和本地相对 `.md` 链接；按首次出现位置排序。
  - **反链**：现有 `vault::backlinks` 语义扩展，自动从显式链接计算。
  - **未链接提及**：匹配标题/文件名 basename/frontmatter `aliases`（大小写不敏感；短标题阈值：CJK ≥2 字、ASCII ≥3 字符，避免噪声），去重、排除自身，带行号/片段。
  - **相关笔记**：有 embedding 索引用语义 top-k；否则用标题/关键词 fallback；标注「语义/关键词」。
- 右侧「链接」页签（原「反向链接」扩展）：出链 / 反链 / 未提及 / 相关 四段；点条目打开笔记；「转为链接」「插入链接」均先预览 diff 再确认；**不自动创建不存在的笔记**（AI 幻觉引用只 toast）。
- 性能：复用 `body_cache`；8126 篇级在缓存热时目标 <200ms 返回显式链接，未提及/语义可后台计算并显示进度；不阻塞首帧。

### 1.5 双确认

- **发送前确认**（默认开，配置 `ai.confirm_before_send` 可关）：
  - 点「改写/总结/翻译/检查笔记/让 AI 看图」等动作不立即调用网关，先进入 pending 草稿条/弹窗：动作名、目标笔记、范围（当前笔记/选中文本）、字符数、生效模型角色与模型名（含 base host，不显示 key）、可选「本次不发送」；点 `发送` 才真正发起。`查笔记` 输入框已显式输入关键词可直接发送（不重复弹）。
  - 取消/关闭不消耗请求、不改任何状态；手动在输入框提交的问题保持直接发送。
- **应用前 diff 确认**（永远开，不可关闭）：
  - AI 回答的「追加到笔记」不再直接 append/save，而是打开 diff 预览弹窗：目标笔记、追加/替换范围、增删行、变更前后字符数；按钮 `应用并保存` / `仅复制` / `取消`。
  - 「改写 / 翻译」提供 `替换选区`（若选中）或 `追加到末尾`，预览对应 diff；取消后原文件字节不变。
  - 统一由纯逻辑 `src/ai_confirm.rs` 生成 `ApplyPreview`（结构化行差），UI 只渲染和确认；所有写回经现有原子写/保存路径。

### 1.6 三套布局 + 自定义接口 + 默认预览

**全局行为**
- 默认打开已有笔记 = **预览模式**（`preview`）；新建空白/每日笔记 = **编辑模式**（避免空预览）；`⌘E` 仍切换编辑/预览。设置里可改成「所有笔记默认编辑」，但默认仍是预览（看为主、改为辅）。
- 布局是核心能力（`src/layout.rs` + `layouts.json` + Settings UI），**不做插件**：插件协议 v1 没有 UI API，布局必须跨平台一致；插件只做 recipe/publish/command/数据连接。

**三套内置布局（可切换 + 可局部覆盖）**
1. `workbench` **默认 · 阅读工作台**：左侧文件树（240px，含文件夹 + 虚拟视图）+ 中间标签/预览阅读区（最大宽度适中）+ 右侧上下文栏（320px：链接 / AI / 大纲，链接页签默认）；顶部 ribbon 可收。
2. `reading` **沉浸阅读**：隐藏 ribbon/右侧栏/左侧栏（可临时呼出），中间预览居中（约 720–800px 阅读列），标签栏极简；AI 与链接按需以右侧抽屉覆盖；适合 quiet.md / Obsidian 式纯阅读。
3. `studio` **创作 · AI 工作台**：左侧紧凑文件树（220px）+ 中间编辑/预览分栏（默认 50/50，可拖动）+ 右侧 AI 面板加宽（380px，含上下文/链接切换）；切到此布局明确是写作用途，仍可手动强调预览。

**自定义接口**
- `app_dir/layouts.json`（机器相关；JSON，带 `version: 1`）：
```json
{
  "version": 1,
  "active": "workbench",
  "presets": {
    "workbench": { "label": "默认 · 阅读工作台", "ribbon": true, "tabs": true,
      "left": { "visible": true, "width": 240, "savedViews": true },
      "center": { "mode": "preview", "readingWidth": 720 },
      "right": { "visible": true, "width": 320, "tabs": ["links", "ai", "outline"], "activeTab": "links" } },
    "reading": { "label": "沉浸阅读", "ribbon": false, "tabs": false,
      "left": { "visible": false, "width": 220 },
      "center": { "mode": "preview", "readingWidth": 760 },
      "right": { "visible": false, "width": 360, "tabs": ["links", "ai", "outline"], "activeTab": "links" } },
    "studio": { "label": "创作 · AI 工作台", "ribbon": true, "tabs": true,
      "left": { "visible": true, "width": 220 },
      "center": { "mode": "split", "splitRatio": 0.5 },
      "right": { "visible": true, "width": 380, "tabs": ["ai", "links", "outline"], "activeTab": "ai" } }
  },
  "custom": {}
}
```
- 也支持用户在 `custom` 里新增命名布局；解析容错：未知字段忽略、越界 width/split clamp、坏 JSON 回退内置；配置热重载于焦点/命令，或重启生效。
- 入口：命令面板「布局：默认/沉浸阅读/创作」+ 设置→外观/布局（三张预设卡片 + 宽/显隐/中栏模式/分栏比例控件 +「复制为自定布局」「重置」）+ CLI `runenote layout --list/--use`?（CLI 可选，先 `--json` 校验）。discoverable 快捷键后定（不抢 ⌘1/2/3）。
- 既有 `left_width/right_width` 保留并迁移；`focus_mode` 映射到 `reading` 的简化版或保留独立开关。
- 文件夹：物理目录不动（PARA/Obsidian 习惯）；**虚拟视图 v1**（`vault/.runenote/views.json`，隐藏且不参与扫描/sync，以读取为主；保存查询：名称 + 关键词/标题/文件夹/标签，点击后过滤文件树或搜索结果；新建/编辑视图在侧栏小 UI）。软链接不作为组织主手段（原因写入文档）；不新增 symlink 自动生成。

## 2. 并行子智能体编排

**原则**
- 第一波所有 lane 只写**新文件**（不碰 `state.rs/app.rs/view/*` 等共享文件），可以真正 8 条并发。
- 第二波按文件所有权串/并：共享核心文件每条只允许一个 owner；状态层先落 API，再 UI 三条并行消费。
- 不 commit/不 push 的单 lane 由主线统一 commit；每波结束主线跑 `cargo check/test` + `guardrails.sh`。
- 工作区：`/home/solider245/AlmaProjects/runenote`（main，工作树干净）；执行前打回退 tag `rollback/pre-v0.4.0-20261220`，备份三端 config 与 Hub 保持不变；不写真实 vault。

### Wave 1 — 8 条并发（纯模块/实测/设计稿，互不重叠）

| # | Lane | 拥有文件（只写这些） | 产出 / 验收 |
|---|---|---|---|
| 1 | `arch-ai-config` | 新 `src/ai_config.rs`、`docs/AI-MODEL-CONFIG.md`、`docs/ai-config.schema.json` | 三 role 配置解析/继承/校验、1 地址与 3 地址两种示例、红acted 描述、单测（旧 config 兼容、空 model 禁用、独立/继承混用、坏值安全） |
| 2 | `arch-ai-vision` | 新 `src/ai_vision.rs`（如需扩展 `src/ai.rs` 仅此 lane） | 图片读取/类型限制/≤4MiB/最多2张/base64 data URI content parts/请求体构造/降级错误、单测 |
| 3 | `arch-embed-index` | 新 `src/embed.rs` | `/embeddings` 客户端、增量 manifest + vectors 文件读写、cosine top-k、模型/dim 校验、失败/损坏容错、单测 |
| 4 | `arch-links-graph` | 新 `src/links.rs` | 出链/反链/未链接提及（标题/basename/aliases/阈值/行号片段/去重）/相关合并接口，不写 state；单测 |
| 5 | `arch-views` | 新 `src/views.rs` | 虚拟视图 v1 JSON 模型/校验/查询过滤（关键词/标题/文件夹/标签）、坏配置回退、单测 |
| 6 | `arch-layout-config` | 新 `src/layout.rs`、`docs/LAYOUT-CONFIG.md`、`docs/layouts.schema.json` | 3 预设默认 + custom 合并/clamp/坏 JSON fallback、有效布局解析、单测 |
| 7 | `arch-confirm-core` | 新 `src/ai_confirm.rs` | PendingAction/ApplyPreview 数据模型、结构化 diff、append/replace 纯计算（不改磁盘）、diff 格式化、单测（取消零副作用契约） |
| 8 | `eval-roles-models` | 新 `docs/AI-ROLES-MODELS-2026-12-20.md` | 在本机网关实测免费 embedding/vision 候选（`qwen3-embedding-8b` / `gemini-embedding-2` / `gemini-2.5-flash-lite` 图像输入等，能通则记录 id/耗时/限制，不能通如实写），给三端配置推荐；不改配置 |
| 9 (design, 可同 wave) | `design-layouts` | 新 `docs/layouts/{workbench,reading,studio}.png` + `docs/layouts/README.md`（用 Elyx/现有素材；不改代码） | 三套布局静态稿，供后续 UI lane 对照；标注键盘/侧栏/预览/链接区 |

> 并发上限 8；如设计稿 lane 与代码 lane 同时跑共 9，按可用额度排队。所有 lane 不 commit/push，不修改其他文件。

### Wave 2 — 整合（状态层先行 → 3 条 UI 并行）

1. `integrate-state`（唯一 owner：`src/state.rs`、`src/app.rs`、`src/main.rs`、`src/acceptance_tests.rs` 的最终写入）
   - 把 Wave1 模块接进 Config/AppState/AI 调用/链接数据/虚拟视图/layout/默认 preview/pending confirm；三端 config 兼容；CLI `ai-config`/`layout` 校验；后台 embedding 任务 + 失败日志；`append/replace` 改走 confirm preview；把配置迁移/开关默认值 `confirm_before_send=true`、`default_view=preview`。
   - 跑 `cargo check` + 新增模块测试；不碰视图文件。
2. 以下 3 条在 state API 落地后并行（文件互斥）：
   - `ui-shell-layout`：`src/view/mod.rs`、`src/view/sidebar.rs`、`src/view/ribbon.rs`（若有）——应用 `LayoutSpec`（三预设、左右显隐宽度、受控预览默认）、布局切换命令/快捷键、虚拟视图列表；不碰 `right_panel.rs` / `settings.rs`。
   - `ui-context-ai`：`src/view/right_panel.rs`、新 `src/view/links_panel.rs`、新 `src/view/confirm_dialog.rs`——链接四段、打开/转换链接、待发送确认条/弹窗、apply diff 弹窗、vision 入口（只调 state API）。
   - `ui-settings`：`src/view/settings.rs`、新 `src/view/layout_settings.rs`、新 `src/view/ai_roles_settings.rs`（若拆分）——AI 三 role 字段继承/覆盖 + `confirm_before_send` 开关；三布局卡片/宽度/split/自定义保存；虚拟视图编辑入口。
3. `integrate-fix`（主线或单独 agent）：根据 UI 编译错误/合并冲突按 owner 修复，跑全量 `cargo test --bin runenote` + `guardrails.sh`。

### Wave 3 — 验收与真库测试（并行）

- `evaluator`：独立安全/负面测试（`src/acceptance_tests.rs` 或新 `src/feature_tests.rs`）：
  - 1 地址（只填 model）与 3 地址/3 key（base_url/api_key/model 分别不同）解析；key 不出现在 doc/log/CLI JSON；
  - 发送前取消不发 HTTP（mock 计数 0）、apply 取消不改文件且字节一致；replace/append diff 正确；
  - 链接：出链/反链/未链接提及（别名/大小写/短标题阈值）、相关 fallback、不自动建空笔记；
  - 布局 3 预设解析/自定义覆盖/越界 clamp/坏 JSON 回退；默认预览 vs 新笔记编辑；
  - 虚拟视图查询与坏 JSON 回退；embedding 缺失降级；
  - 真实网关文字/embedding/vision smoke 不写真实 key。
- `qa-real-vault`：在 **临时拷贝或只读** 8126 篇真实库上跑 links/搜索/embedding 抽样（不写 vault；若需要写测试笔记只用临时 vault），用 debug scene 截三套布局图到 `out/gui/v0.4.0-layouts/`；记录扫描/链接/embedding 检索耗时。
- 主线：根据结果修复、更新 CHANGELOG/README/AGENTS/docs、`gen_third_party_licenses.sh`、`guardrails.sh`、`run-acceptance.sh`；全绿后发 `v0.4.0` 并升级 Hub/三端（保留各端 vault/AI 配置、Hub 数据仍停写；改前备份二进制/config）。

## 3. 验收标准（可量化）

- **AI 角色**：单地址/三地址两种配置都能工作；`ai-config --check` exit 0；旧 config 加载不报错；无 key 泄露（日志/CLI/文档/错误提示）。
- **双确认**：发送前取消 0 网络请求；应用前取消 0 文件变化（字节级）；diff 预览与最终写入一致；设置关闭发送确认仍保留应用确认。
- **链接**：8126 篇库显式链接/反链冷/热耗时记录；未提及能命中别名与标题；不确定/引用不存在不创建笔记。
- **布局**：3 套预设切换生效并截图；`layouts.json` 自定义字段（宽度/显隐/中栏模式/split）生效；坏 JSON 回退；默认已存在笔记打开为预览、新建空白为编辑；现有 15 场景 acceptance 继续通过。
- **文件夹**：真实 Vault 路径/文件名/目录结构零变化（运行前后清单/hash 比对）；虚拟视图不落物理目录；不生成 symlink。
- **工程**：`cargo check` 0 warnings；全量测试（预计 720 + 新增）通过；`guardrails.sh` OK；acceptance 全绿；R2 资产/最新 tag 与三端版本一致。

## 4. 风险与回退

- 风险：embedding/vision 免费通道可能被限流/能力不支持 → 角色默认禁用、降级关键词；不阻塞核心。
- 风险：链接/提及在 8k 库卡顿 → 缓存 + 后台 + 上限；不首帧同步全扫。
- 风险：共享文件合并冲突 → Wave1 新文件隔离、Wave2 按 owner 顺序；任何失败可 `git diff` 丢弃未合并 lane。
- 回退：执行前 tag `rollback/pre-v0.4.0-20261220`；三端 config `.bak-20261220-ai-align`（以及更早 vault-align 备份）；v0.3.10 二进制/Release 仍在；Hub 数据 8033/seq8044 与备份 `runenote-hub-20261220-170521.tar.gz` 不动；不删旧 Vault。


## 执行结果（2026-12-20 23:0x）

- 基线 `1e6cbe6` + 回退 tag `rollback/pre-v0.4.0-20261220`；Wave1 `4cb894f`（8 实作 + 设计稿 lane）→ Wave2 state `00b0fa4`（含 CLI）→ Wave2b UI `3489f8f` → Wave3 evaluator/QA（927 passed / 4 ignored，check 0 warnings）。
- `scripts/run-acceptance.sh` 全绿（297 秒）。
- 三套布局实际截图 `out/gui/v0.4.0-layouts/{workbench,reading,studio}.png`；静态设计稿 `docs/layouts/*.png`。
- 已知遗留（不阻塞）：虚拟视图新建/编辑 UI 暂缺（v1 支持 `.runenote/views.json` 手改 + 设置/侧栏列出、打开、删除）；自定义布局命名新建仅 JSON；reading 下左右栏无独立临时呼出快捷键（用命令面板/退出沉浸）；splitRatio 无拖拽（用设置±/JSON）；settings 切分区 debug unkeyed sibling 警告（低）；真实库未跑整库 embedding（8126 次请求，仅 2 条文本 smoke）。
- 发布：见 CHANGELOG v0.4.0。

- 发布落机：v0.4.0 tag `33753e1`；Release run `50641576184` success；assets Linux `e0941948…` / mac `c29b69ba…` / Windows `3f4a5d90…`；R2 latest sha `cb85f474…`；Hub 0.4.0（旧二进制 `runenote.bak-20261220-232946`，数据 notes8033/seq8044 未动）；三端 0.4.0（previous 0.3.10），config 写入 embedding `gemini-embedding-2` + vision `gemini-2.5-flash-lite`（继承 chat 地址/key），CLI `ai-config --check` 三端 exit 0；P16 pid 32660 扫描 8127 篇 649ms。
- 已知：P16 出现 2 个今日新笔记（`01-AI/00.tmux说明.md`、`daily/2026-12-20.md`），当时 omarchy/mac 仍 8126 篇（Syncthing 待同步；非本版写入）。

- 补丁 v0.4.1：设置页补 embedding 索引构建/取消/重置入口 + 虚拟视图新增表单（929 passed / 4 ignored）；仍留「编辑已有视图/布局命名新建」为 JSON 手改。

- v0.4.1 发布落机：tag `2b485e7`，Release `50646737968` success；assets sha Linux `d9b213fd…` / mac `fb44bbd1…` / Windows `97fdf946…`；R2 latest `a450399b…`；Hub 0.4.1（旧二进制 `runenote.bak-20261221-001203`，health 8033/8044/0.4.1）；三端 0.4.1（previous 0.3.10，配置保留）P16 pid 15908 扫描 8127 篇 1044ms。

- v0.4.2 性能修复：真实库日志 `链接图重建 ms=17462` 定位；改后台构建 + 去旧同步反链 + AC/哈希优化（release 建图 4.3s，读盘 4.5s 移后台），小库同步、大库不阻塞；930 tests。

- v0.4.2 发布落机：tag `ea2c1ea`，Release `50656154644`；assets sha Linux `f479b884…` / mac `5117aee1…` / Windows `1fad7eb0…`；R2 latest `cfe59229…`；Hub 0.4.2（旧 `runenote.bak-20261221-013748`）；三端 0.4.2，P16 pid 24484 扫描 8128 篇 445ms。
