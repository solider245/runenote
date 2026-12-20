# QA 真库验收：v0.4.0 三套布局 + AI 三槽位 + 8126 篇库只读性能（2026-12-20）

> Lane：`qa-real-vault`（Wave 3）。依据：`docs/PLAN-v0.4.0-ai-model-links-layout-2026-12-20.md` §3/§4、
> `docs/layouts/README.md`、`scripts/bench-real-vault.py`、`scripts/run-acceptance.sh` 的 scene 机制。
> 边界：只读真实库 `~/notes/Obsidian`；只写本文件与 `out/gui/v0.4.0-layouts/*.png`（以及 /tmp 临时文件）；
> 未改代码 / 配置 / 真实 vault，未 commit / push。

## 0. 环境与构建

| 项 | 值 |
|---|---|
| 主机 | `omarchy`，Linux 7.2.15-1-omarchy x86_64，8 核，11 GiB 内存 |
| 仓库 | `/home/solider245/AlmaProjects/runenote` |
| commit | `3489f8f959d99b34d4f54a7697f8381ac50b9f2e`（`wave2b: three layout presets, links/AI confirm UI, settings for AI roles and layouts`） |
| debug 二进制 | `target/debug/runenote`，22:31:32 重建，sha256 `2c9b7f0ad4e3d4821616f2e0c5510d8e20dffa42570f69ca58e6995cbe686eed` |
| 真实库 | `~/notes/Obsidian`，**8126** 个 `.md`，158 个目录，盘上 108 MiB |
| 网关 | `http://127.0.0.1:3435/v1`（Magpie，OpenAI 兼容），`GET /v1/models` = 29 个模型 |
| 渲染限制 | 无 GPU / Vulkan，CPU 软件渲染；每次 scene 都会打印 `rune: no GPU …` 警告 |

说明：仓库里原有的 debug 二进制是 18:10 的旧构建（不含 `ai-config` / `layout` CLI 分派，执行这两个命令会误入 GUI）。
本次在 22:31 用 `cargo build --bin runenote` 从当时干净的 `HEAD` 重建；下文所有数字均来自重建后的二进制
（链接性能测试用的是 `target/debug/deps/` 里已有的测试 harness）。重建后另一条 lane 才在工作树里新增了
`src/main.rs` 的一行 `mod v0_4_eval_tests;` 与 `src/v0_4_eval_tests.rs`（22:35 / 22:38），**本 lane 未触碰**。

## 1. 真实 8126 篇库只读检查

### 1.1 方法

指纹 = 每个 `.md` 的「相对路径 + 大小 + mtime(ns)」+ 每个目录的 mtime(ns)，共 8284 条（8126 文件 + 158 目录）。
在全部操作前后各算一次并 diff。所有命令都用临时 `RUNENOTE_APP_DIR`（`/tmp/opencode/runenote-qa-v040/app-*`），
从不读写 `~/.config/runenote`。`check-note --all` 与 headless scene 都不写 vault（官方注释也声明 scene 无副作用）；
正式跑真实库前，先在 `/tmp` 的完整拷贝上跑过同一命令，拷贝指纹前后一致。

### 1.2 零变化证明

```
before: 98831e341fad33ee01a8ddee8964c93b9634f5b0ab15012605fd45e122279e0d  (8284 entries)
after : 98831e341fad33ee01a8ddee8964c93b9634f5b0ab15012605fd45e122279e0d  (8284 entries)
diff  → 无差异（REAL VAULT UNCHANGED）
```

期间执行过：`check-note --all --json` ×2（真实库）、`--scene home` / `--scene search`（真实库，旧二进制）、
`--scene home`（真实库，新二进制）。真实库内没有新建/修改任何文件，也没有新建目录。

### 1.3 命令与结果

| 命令（临时 app_dir） | 结果 | 耗时 | 峰值 RSS |
|---|---|---|---|
| `runenote check-note --vault ~/notes/Obsidian --all --json`（新二进制，冷） | exit 0，`ok=true`，8126 文件，0 条提示，无 stderr | **2.129 s** | 35.6 MiB |
| 同上（热，第二次） | exit 0，8126 文件，0 条提示 | **1.058 s** | 36.8 MiB |
| 同上（旧二进制，冷/热，参照） | exit 0，8126 文件，0 条提示 | 2.136 s / 1.199 s | 35.6 MiB |
| `--scene home --snap`（真实库，新二进制） | exit 0，PNG 763 KB，2560×1600 | 19.51 s（渲染为主） | — |
| 扫描本身（场景状态栏读数） | **`扫描 8126 条 · 104 ms`** | **104 ms** | — |

说明：scene 总耗时 17–19 s 是 CPU 软件渲染（无 GPU）的代价，不是扫描耗时；纯扫描由状态栏读出为 104 ms。
`check-note` 输出的 8126 条全部为 `kind=note`、无协议提示，说明这批真实笔记没有触发 v0.4.0 的检查告警。

## 2. 真实网关模型 smoke（免费档）

配置：临时 `app-ai3/config.json`，只写一个地址 + 一个假 key（`sk-smoke-not-a-real-key`），
embedding / vision 只填 `model` 走继承。`ai-config --check` 三个 role 均为 enabled，来源
`地址:top_level / key:top_level / 模型:role`，issues 为空。CLI 输出已 grep，假 key 出现 0 次
（只显示 `已配置（23 字符）`）。

| # | 角色 | 模型 id | HTTP | 耗时 | 结果摘要 |
|---|---|---|---|---|---|
| 1 | embedding | `gemini-embedding-2`（短 id） | **404** | 0.484 s | `magpie knows no model "gemini-embedding-2"`；网关清单里没有任何 embedding 模型 |
| 2 | embedding | `bj-magpie/usa-magpie/generativelanguage-googleapis/gemini-embedding-2`（全 id，手填） | **200** | **2.077 s** | 2 条文本 → **dim 3072** ×2，L2 norm 1.0000，`usage: null` |
| 3 | vision | `gemini-2.5-flash-lite`（短 id） | **404** | 0.046 s | 同名模型不存在，建议全 id |
| 4 | vision | `bj-magpie/usa-magpie/generativelanguage-googleapis/gemini-2.5-flash-lite`（全 id） | **200** | **1.912 s** | 正确读图：「一个紫色的正方形里面有一个红色的圆形。」；usage 271 / 11 / 282 |

测试图片是 Pillow 现场生成的 96×96 PNG（米白底、紫色方框、红色圆），不是真实笔记截图。
本轮**没有遇到 429**。结论：两个模型都能用，但都必须用网关的全 id；embedding 不在 `/v1/models` 里，
设置界面需要允许手填。

### 2.1 `ai-config` / `layout` CLI

| 命令 | 结果 | 耗时 |
|---|---|---|
| `runenote ai-config --check` | exit 0；chat/embedding/vision 均启用；无告警 | **13.2 ms** |
| `runenote ai-config --json` | `ok=true`，`confirm_before_send=true`，3 role 摘要；key 只有 `{configured,len}` | **15.7 ms** |
| `runenote layout --list --json` | 内置 `workbench / reading / studio`；无 `layouts.json` 时提示使用内置默认 | **10.8 ms** |
| `runenote layout --use reading` | 写入临时 `layouts.json`，exit 0 | — |
| `runenote layout --list` | `当前 reading`，三行列表 | — |

## 3. 三套布局截图

命令（每套使用独立临时 app_dir，先写 `layouts.json` 的 `active`，再运行）：

```bash
RUNENOTE_APP_DIR=/tmp/opencode/runenote-qa-v040/app-<name> \
  ./target/debug/runenote --vault /tmp/opencode/runenote-qa-v040/fixture-vault \
  --scene preview --snap out/gui/v0.4.0-layouts/<name>.png
```

`layouts.json` 为 `{"version":1,"active":"<name>"}`（其余字段取内置预设）。fixture vault 是
`fixtures/vault` 的临时拷贝（7 篇笔记），不涉及真实库写入。

| 布局 | 截图 | 尺寸 / 模式 | 字节 | 渲染耗时 |
|---|---|---|---|---|
| `workbench` | `out/gui/v0.4.0-layouts/workbench.png` | 2560×1600（逻辑 1280×800 @2x），RGB | 259 741 | 9.86 s |
| `reading` | `out/gui/v0.4.0-layouts/reading.png` | 2560×1600 @2x，RGB | 133 440 | 6.59 s |
| `studio` | `out/gui/v0.4.0-layouts/studio.png` | 2560×1600 @2x，RGB | 337 522 | 9.56 s |

差异校验：两两 RMS 差 24.4–28.0（0–255 色阶），非空、非纯色（730–1095 种颜色），肉眼检查：

- **workbench**：左侧 240px 文件树 + 标签栏 + 中间阅读列 + 右侧 320px 上下文栏（AI / 大纲 / 链接页签）。
- **reading**：ribbon、标签栏、左右侧栏全部隐藏；仅极简顶栏 + 居中阅读列 + 右下「退出沉浸」。
- **studio**：紧凑文件树 + 中间编辑/预览 50/50 分栏 + 右侧加宽 AI 面板（380px），与设计稿意图一致。

与 `docs/layouts/*.png` 设计稿的差异（如实记录）：

- 设计稿是 **1280×800 浅色**；实际 scene 强制 **深色**主题，快照为 **2560×1600 @2x**（逻辑尺寸一致）。
- workbench 右侧实际停在 **AI** 页签（scene 设置），设计稿标注的是 **链接** 页签。
- reading 实际仍有底部状态栏，顶栏是「编辑 / 预览 / 退出沉浸」按钮，不是设计稿的 ⌘K/抽屉提示。
- studio 的分栏、右侧 AI 面板宽度与设计稿一致；「发送前确认 / 应用前 diff 确认」卡片是交互态，静态 scene 未展示。

## 4. 8126 篇库链接与性能

| 项 | 实测 |
|---|---|
| vault 扫描（8126 篇，状态栏） | **104 ms** |
| `check-note --all`（扫描 + 逐篇检查） | 2.129 s 冷 / **1.058 s 热** |
| `links` 全模块单测 | **14 passed / 0 failed，0.60 s** |
| 其中 8000 篇合成库 `LinkGraph::build` 线性度测试 | **通过，0.71 s**（断言上限 20 s；当前取链接 <100 ms 断言也通过） |
| `ai-config --check` / `--json` / `layout --list --json` | 13.2 / 15.7 / 10.8 ms |

覆盖方式说明：`links.rs` 目前没有 CLI 入口，无法直接对真实 8126 篇库调用链接计算；上表用项目自带的
8000 篇合成库性能测试覆盖（测试 harness 直接运行，未改源码），再加真实库的扫描/check 耗时作为规模参照。

## 5. 遗留与限制

1. **未做真实点击流程**：本机无显示/GPU，只有 headless scene；布局切换、链接四段、双确认弹窗、AI 看图等交互按钮没有真人点击验收，只验证了静态渲染与 CLI/单测。
2. **未跑整库 embedding 索引**：embedding smoke 只发了 2 条文本；8126 篇全量索引的耗时/限流未测（网关没有 embedding 模型的可发现条目，且会产生 8126 次请求）。
3. **链接在真实库上的端到端耗时未测**：无 CLI 入口；仅以 8000 篇合成测试 + 真实库扫描耗时为参照。
4. 布局截图是 `preview` scene（深色），不是设计稿的浅色静态稿；差异已在 §3 列出。
5. 网关的短模型 id 一律 404，必须用 `/v1/models` 里的全 id（embedding 需手填）。

## 附：关键命令

```bash
# 只读检查（临时 app_dir）
RUNENOTE_APP_DIR=/tmp/opencode/runenote-qa-v040/app-check \
  ./target/debug/runenote check-note --vault ~/notes/Obsidian --all --json

# AI / 布局 CLI（临时 config，不写真实配置）
RUNENOTE_APP_DIR=/tmp/opencode/runenote-qa-v040/app-ai3 ./target/debug/runenote ai-config --check
RUNENOTE_APP_DIR=/tmp/opencode/runenote-qa-v040/app-layout ./target/debug/runenote layout --list --json

# 链接性能单测（现有测试 harness）
target/debug/deps/runenote-6dcdaf5c90009955 links::tests::eight_thousand_note_build_is_linear_enough --exact --nocapture
```
