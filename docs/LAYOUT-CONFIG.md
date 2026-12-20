# 布局配置（layouts.json）

RuneNote 的布局是核心能力：默认三套（工作台 / 沉浸阅读 / 创作），并允许在
`layouts.json` 里做局部覆盖或新增自定义布局。本文档对应 `src/layout.rs`
（Wave 1 lane `arch-layout-config`）与机器可读 schema
[`docs/layouts.schema.json`](layouts.schema.json)。

- 配置文件：`<app_dir>/layouts.json`（机器相关，和 `config.json`、`runenote.log`
  放在一起；**不是 Vault 文件**，不参与同步）。
- 版本：`version: 1`。
- 纯配置：本模块只读写 `layouts.json`，不会移动、改名或创建任何笔记/文件夹。
- 缺文件、空文件、坏 JSON、未知字段、越界值都不会 panic，见 §7。

## 1. 三套内置布局

| 名称 | 标签 | 左栏 | 中栏 | 右栏 | ribbon / 标签栏 |
|---|---|---|---|---|---|
| `workbench` | 默认 · 阅读工作台 | 显示，240px，含虚拟视图 | 预览，阅读列 720px | 显示，320px，`links/ai/outline`，默认 `links` | 开 / 开 |
| `reading` | 沉浸阅读 | 隐藏，220px | 预览，阅读列 760px | 隐藏，360px | 关 / 关 |
| `studio` | 创作 · AI 工作台 | 显示，220px | 分栏，比例 0.5 | 显示，380px，`ai/links/outline`，默认 `ai` | 开 / 开 |

- **workbench（默认）**：左侧文件树 + 虚拟视图，中间标签/预览阅读区，右侧上下文栏
  （链接 / AI / 大纲，默认链接）。顶部 ribbon 可收起。适合日常「读为主、写为辅」。
- **reading（沉浸阅读）**：隐藏 ribbon、标签栏、左右栏，中间阅读列居中放宽。左右栏
  仍可临时呼出（显隐字段随时可改）。适合纯阅读。
- **studio（创作）**：紧凑文件树 + 编辑/预览分栏 + 加宽的 AI 面板（默认 AI 页签）。
  明确用于写作，但仍可手动把中栏切回预览。
- 打开已有笔记默认是**预览**；新建空白/每日笔记为**编辑**。这是应用层行为（Wave 2 接入），
  布局配置只提供 `center.mode` 的基线。

## 2. 完整示例

```json
{
  "version": 1,
  "active": "workbench",
  "presets": {
    "workbench": {
      "label": "默认 · 阅读工作台",
      "ribbon": true,
      "tabs": true,
      "left": { "visible": true, "width": 240, "savedViews": true },
      "center": { "mode": "preview", "readingWidth": 720 },
      "right": {
        "visible": true,
        "width": 320,
        "tabs": ["links", "ai", "outline"],
        "activeTab": "links"
      }
    },
    "reading": {
      "label": "沉浸阅读",
      "ribbon": false,
      "tabs": false,
      "left": { "visible": false, "width": 220 },
      "center": { "mode": "preview", "readingWidth": 760 },
      "right": {
        "visible": false,
        "width": 360,
        "tabs": ["links", "ai", "outline"],
        "activeTab": "links"
      }
    },
    "studio": {
      "label": "创作 · AI 工作台",
      "ribbon": true,
      "tabs": true,
      "left": { "visible": true, "width": 220 },
      "center": { "mode": "split", "splitRatio": 0.5 },
      "right": {
        "visible": true,
        "width": 380,
        "tabs": ["ai", "links", "outline"],
        "activeTab": "ai"
      }
    }
  },
  "custom": {}
}
```

文件里不需要写全：`presets` 和 `custom` 的每一项都可以只写想改的字段（§5）。
`layouts.json` 缺失时，运行时直接使用上表中的内置默认值。

## 3. 顶层字段

| 字段 | 类型 | 默认 | 说明 |
|---|---|---|---|
| `version` | integer | `1` | 格式版本。其他值会记一条说明并按 v1 尽力解析。 |
| `active` | string | `"workbench"` | 当前布局名。不存在时回退 `workbench`（§6）。 |
| `presets` | object | `{}` | 只认 `workbench` / `reading` / `studio`，局部覆盖内置布局。其他名字忽略。 |
| `custom` | object | `{}` | 任意命名布局；每项可以是局部或完整定义。 |

## 4. 布局字段

每个 preset（`presets.*` 或 `custom.*`）支持：

| 字段 | 类型 | 默认 | 说明 |
|---|---|---|---|
| `label` | string | 各预设标签 | 显示名。空字符串回退为内置标签（内置布局）或布局名（自定义）。 |
| `ribbon` | boolean | workbench/studio `true`，reading `false` | 是否显示顶部 ribbon。 |
| `tabs` | boolean | 同上 | 是否显示标签栏。 |
| `left` | object | 见下 | 左侧文件树/虚拟视图栏。 |
| `center` | object | 见下 | 中间阅读/编辑区。 |
| `right` | object | 见下 | 右侧上下文栏。 |

### `left`

| 字段 | 类型 | 默认 | 范围 / 说明 |
|---|---|---|---|
| `visible` | boolean | `true`（reading `false`） | 是否显示左栏。 |
| `width` | number | `240`（reading/studio `220`） | 160–560，越界 clamp。 |
| `savedViews` | boolean | `true` | 是否在左栏列出保存的虚拟视图。兼容别名 `saved_views`。 |

### `center`

| 字段 | 类型 | 默认 | 范围 / 说明 |
|---|---|---|---|
| `mode` | string | `"preview"`（studio `"split"`） | `preview` / `edit` / `split`；未知值保留原值。 |
| `readingWidth` | number | `720`（reading `760`） | 480–1200，越界 clamp。兼容别名 `reading_width`。 |
| `splitRatio` | number | `0.5` | 0.2–0.8，越界 clamp；非有限值回退 0.5。兼容别名 `split_ratio`。 |

### `right`

| 字段 | 类型 | 默认 | 范围 / 说明 |
|---|---|---|---|
| `visible` | boolean | `true`（reading `false`） | 是否显示右栏。 |
| `width` | number | `320`（reading `360`，studio `380`） | 160–560，越界 clamp。 |
| `tabs` | string[] | `["links","ai","outline"]`（studio 为 `["ai","links","outline"]`） | 只能是 `links` / `ai` / `outline`；大小写不敏感，未知项丢弃，重复项去掉。 |
| `activeTab` | string | `links`（studio `ai`） | 必须是 `tabs` 之一，否则取第一个页签。兼容别名 `active_tab`。 |

`width` 的数值类型允许整数或小数（四舍五入后 clamp）。

## 5. 合并规则

加载顺序固定，与文件里的书写顺序无关：

1. 先生成三套内置基线（§1）。
2. `presets.<内置名>` 的每一项作为**局部补丁**叠加到对应内置布局上；没写的字段保持基线。
3. `custom.<名字>`：
   - **局部**定义以「已应用 `presets` 覆盖后的 `workbench`」为基线合并；
   - **完整**定义（所有字段都写）自然覆盖全部字段；
   - 与内置布局同名（`workbench`/`reading`/`studio`）的 custom 项被忽略并记说明；
   - 空名字被忽略。
4. `active` 选择最终布局；不存在则回退 `workbench`。

例子：只想把阅读模式的阅读列放宽到 900：

```json
{
  "version": 1,
  "presets": { "reading": { "center": { "readingWidth": 900 } } }
}
```

例子：新增一个隐藏右栏、右栏页签只有大纲的布局：

```json
{
  "version": 1,
  "active": "focus-links",
  "custom": {
    "focus-links": {
      "label": "专注链接",
      "right": { "visible": false, "tabs": ["outline"], "activeTab": "outline" }
    }
  }
}
```

## 6. 归一化与校验

每次加载都会把结果归一化：

| 情况 | 结果 |
|---|---|
| `width` 越界 / 负数 | clamp 到 160–560 |
| `readingWidth` 越界 | clamp 到 480–1200 |
| `splitRatio` 越界 | clamp 到 0.2–0.8；非有限值用 0.5 |
| `tabs` 含未知项 | 丢弃（大小写不敏感匹配） |
| `tabs` 重复 | 保留第一次出现 |
| `tabs` 过滤后为空 | 回退为 `links/ai/outline` |
| `activeTab` 不在 `tabs` | 取第一个页签 |
| `mode` 未知 | 保留继承来的值 |
| `label` 为空 | 内置布局用内置标签，自定义布局用布局名 |
| 未知字段 | 忽略（前向兼容） |
| `version` 不是 1 | 记说明，仍按 v1 解析 |
| `active` 不存在 | 回退 `workbench` |

`presets` 里出现非内置名字会被忽略并记说明；新增布局请写在 `custom`。

## 7. 坏配置回退

`LayoutConfig::load()` 永远不会因为布局文件失败而 panic：

| 输入 | 结果 |
|---|---|
| 文件不存在 | 内置默认布局 + 「未找到 …」说明 |
| 文件不可读（权限/是目录等） | 内置默认布局 + 读取失败说明 |
| 空文件 / 全空白 | 内置默认布局 + 为空说明 |
| 非法 JSON / 结构不对（数组、`null`、字段类型错误） | 内置默认布局 + 解析失败说明 |
| 未知 `active` | 其余配置照常，`active` 回退 `workbench` |
| 单个字段越界或未知页签 | 只修正该字段，不丢弃整个文件 |

说明文字通过 `LayoutConfig::notes()` 取出（保存后不会写回文件）。坏 JSON 是**整份**
回退，不会出现「一半旧值一半新值」的布局。

## 8. 保存

- `LayoutConfig::save(app_dir)` 写到 `<app_dir>/layouts.json`；
  `save_path(path)` 可写到指定路径（测试/CLI 用）。
- 保存的是**归一化后的完整值**：`presets` 里是三个内置布局，`custom` 里是自定义布局；
  局部补丁会被展开。再次加载结果等价。
- 原子写：同目录临时文件 → `rename`，失败会清理临时文件并保留旧文件。
- Unix 权限为 `0600`（仅当前用户可读写）；父目录不存在会先创建。
- 加载不会自动保存；是否在切换布局后落盘由调用方（Wave 2 状态层）决定。

## 9. 旧配置迁移

旧 `config.json` 里的 `left_width` / `right_width`（f32）仍然有效：

- `LayoutConfig::apply_legacy_widths(Some(left), Some(right))`：写入 `workbench`
  的左/右栏宽度（clamp 后），返回是否发生变化，并记一条迁移说明。
- `LayoutConfig::from_legacy_widths(left, right)`：内置布局 + 迁移。
- `focus_mode` 不在这里处理：按计划由 Wave 2 映射到 `reading` 的简化版或保留独立开关。

## 10. 给 AI 的修改引导

AI 修改布局时请遵守：

1. 只改 `<app_dir>/layouts.json`，**不要**改 Vault 里的任何文件；不要把布局写进笔记。
2. 保持 `"version": 1`；顶层只用 `version` / `active` / `presets` / `custom`。
3. 优先在 `custom` 里写**局部**补丁（只写要改的字段），这样以后内置默认值升级时能自动继承。
4. `tabs` / `activeTab` 只能是 `links`、`ai`、`outline`；`mode` 只能是
   `preview`、`edit`、`split`。
5. 宽度范围：左右栏 160–560；阅读列 480–1200；分栏比例 0.2–0.8。运行时也会 clamp，
   但请直接写合法值，便于阅读。
6. `active` 必须指向一个存在的布局名（内置或 custom），否则会回退 `workbench`。
7. 不要与内置名 `workbench` / `reading` / `studio` 重名来「新建」布局；覆盖内置用
   `presets`，新增用 `custom`。
8. 改完后验证：

   ```bash
   cd /home/solider245/AlmaProjects/runenote
   RUSTUP_TOOLCHAIN=1.99.1 CARGO_TARGET_DIR=target cargo test --bin runenote layout::
   ```

   或在应用里查看 `notes()` 的提示（例如 `active=… 不存在`）。

常见安全改动示例。

让默认布局右侧更宽、默认打开 AI 页签：

```json
{ "presets": { "workbench": { "right": { "width": 400, "activeTab": "ai" } } } }
```

新增一个纯预览、隐藏左右栏的布局并设为当前：

```json
{
  "active": "zen",
  "custom": {
    "zen": {
      "label": "极简",
      "ribbon": false,
      "tabs": false,
      "left": { "visible": false },
      "right": { "visible": false },
      "center": { "mode": "preview", "readingWidth": 900 }
    }
  }
}
```

## 11. 代码 API（`src/layout.rs`）

- 类型：`LayoutConfig`、`LayoutPreset`、`LeftPane`、`CenterPane`、`RightPane`、
  `PresetId`、`ContextTab`、`CenterMode`。
- 加载/保存：`LayoutConfig::load(app_dir)`、`load_path(path)`、`from_json_str(text)`、
  `save(app_dir)`、`save_path(path)`、`layout_path(app_dir)`。
- 查询：`active_name()`、`active()`、`effective_preset()`、`preset(name)`、
  `preset_names()`、`notes()`。
- 修改：`set_active(name)`、`set_preset(name, preset)`、`remove_preset(name)`、
  `reset_preset(name)`。
- 迁移：`apply_legacy_widths(left, right)`、`from_legacy_widths(left, right)`。
- 常量：`LAYOUT_FILE`、`LAYOUT_VERSION`、`DEFAULT_ACTIVE`、`PANE_MIN_WIDTH`、
  `PANE_MAX_WIDTH`、`READING_MIN_WIDTH`、`READING_MAX_WIDTH`、`SPLIT_MIN_RATIO`、
  `SPLIT_MAX_RATIO`、`DEFAULT_SPLIT_RATIO`。

## 12. Schema

[`docs/layouts.schema.json`](layouts.schema.json) 是 `layouts.json` 的机器可读描述
（字段、枚举、范围）。运行时比 schema 更宽容：schema 故意禁止未知字段以便发现拼写
错误，而运行时会忽略它们并继续工作。
