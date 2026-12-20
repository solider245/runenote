# RuneNote v0.4.0 三套布局 · 静态视觉稿

> Wave 1 `design-layouts` lane 产出（2026-12-20）。用途：给 v0.4.0 的
> `workbench` / `reading` / `studio` 三套内置布局与 `layouts.json` 自定义接口
> 提供视觉对照，供后续 UI lane（shell / 右侧上下文 / 设置）照着实现。
> 这是**静态设计稿**，不是可点击原型；交互仍以代码实现为准。

画布统一为 **1280 × 800（16:10）**，Elyx scale 1，浅色主题、中文 UI。
配色对齐 `src/theme.rs` 的浅色主题（`#ffffff` 底、`#f6f6f6` 侧栏、`#e0e0e0` 描边、
`#6f42c1` 强调紫）。

## 文件

| 文件 | 说明 |
|---|---|
| `tokens.elyx` | 共享色板（对齐 `src/theme.rs`），三套布局与组件库统一引用 |
| `kit.elyx` | 共享文字样式与小组件：文件树行、页签、链接条目、chip、kbd、代码行等；纯组件库，不渲染 |
| `workbench.elyx` / `workbench.png` | 布局 1：默认 · 阅读工作台 |
| `reading.elyx` / `reading.png` | 布局 2：沉浸阅读 |
| `studio.elyx` / `studio.png` | 布局 3：创作 · AI 工作台 |

> `_test.elyx` 是此前已有的字体探针文件，未改动。

## 三套布局

### 1. `workbench` · 默认 · 阅读工作台

**用途**：默认布局，看为主、改为辅。左侧文件树常驻，右侧上下文栏常驻，
中间是标签页 + 预览正文（阅读态，无光标）。

**关键尺寸**（1280 × 800）
- 顶部 ribbon 40px，可收起；标签栏 36px；面包屑 30px。
- 左栏 **240px**：视图分组（最近打开 / 本周日记 / 设计 · 布局）+ 文件夹层级
  （含展开/折叠、文件、标签）+ 底部库状态。
- 中栏 **720px**：阅读列，左右各 48px 内边距（正文约 624px）。
- 右栏 **320px**：页签 链接 / AI / 大纲，**链接**激活；四段紧凑列表：
  出链、反链、未链接提及、相关笔记（语义/关键词来源有标注）。

**对应 `layouts.json`**
```json
{ "active": "workbench",
  "ribbon": true, "tabs": true,
  "left":  { "visible": true,  "width": 240, "savedViews": true },
  "center":{ "mode": "preview", "readingWidth": 720 },
  "right": { "visible": true,  "width": 320,
             "tabs": ["links", "ai", "outline"], "activeTab": "links" } }
```
`center.readingWidth` 是正文列**最大**宽度；1280 宽下受中栏 720px 限制，
窗口更宽时按 720 封顶。

### 2. `reading` · 沉浸阅读

**用途**：纯阅读 / 专注场景。隐藏 ribbon 主体、标签栏与左右侧栏，只留极简顶栏，
760px 阅读列居中；AI 与链接通过两侧低调的抽屉提示按需呼出。

**关键尺寸**
- 顶栏 36px（返回/前进、面包屑、⌘K、退出沉浸）。
- 阅读列 **760px** 居中，底部 2px 阅读进度条。
- 两侧抽屉提示：左「文件树 ⌘B」，右「链接 ⌘J · AI ⌘I」。

**对应 `layouts.json`**
```json
{ "active": "reading",
  "ribbon": false, "tabs": false,
  "left":  { "visible": false, "width": 220 },
  "center":{ "mode": "preview", "readingWidth": 760 },
  "right": { "visible": false, "width": 360,
             "tabs": ["links", "ai", "outline"], "activeTab": "links" } }
```

### 3. `studio` · 创作 · AI 工作台

**用途**：写作 + AI 同屏。紧凑文件树，中间编辑/预览 50/50，右侧加宽的 AI 面板。

**关键尺寸**
- 左栏 **220px**：紧凑文件树 + 筛选框。
- 中栏 **680px**：标签栏 36px + 分栏区 724px；编辑 339px / 2px 拖拽槽 / 预览 339px。
- 右栏 **380px**：AI 页签激活（对话 / 链接 / 大纲）。
- 编辑窗格：Markdown 源码、行号、选中 3 行、光标；预览窗格：同步滚动。
- AI 面板同时体现**双确认**：
  - **应用前确认**（diff 卡，永远不可跳过）：目标笔记、红/绿行、行数与字符变化、
    按钮 `应用并保存` / `仅复制` / `取消`；
  - **发送前确认**（草稿卡，默认开、可配置）：动作、目标、字符数、生效模型角色与
    模型名，按钮 `取消` / `发送`。

**对应 `layouts.json`**
```json
{ "active": "studio",
  "ribbon": true, "tabs": true,
  "left":  { "visible": true, "width": 220 },
  "center":{ "mode": "split", "splitRatio": 0.5 },
  "right": { "visible": true, "width": 380,
             "tabs": ["ai", "links", "outline"], "activeTab": "ai" } }
```

## 源码与渲染命令

Elyx 1.0.1（`@elyx-design/cli`）。渲染整文件会带画布名称标注，最终 PNG 用
`--ref screen --no-annotations` 只渲染屏幕本体：

```bash
cd /home/solider245/AlmaProjects/runenote

elyx render docs/layouts/workbench.elyx --ref screen --no-annotations -o docs/layouts/workbench.png
elyx render docs/layouts/reading.elyx   --ref screen --no-annotations -o docs/layouts/reading.png
elyx render docs/layouts/studio.elyx    --ref screen --no-annotations -o docs/layouts/studio.png

# 自检（0 errors；kit.elyx 的 overlap 警告见下）
elyx diagnostics docs/layouts
```

三张 PNG 均为 **1280 × 800**、非零字节、8-bit RGBA。

## 后续 UI 集成对照点

- `src/layout.rs` + `layouts.json`：`LayoutSpec` 三预设、`custom` 合并、宽度
  clamp、坏 JSON 回退；本目录三张稿对应 `active` 的三个值。
- `src/view/mod.rs`（shell）：ribbon / 标签栏 / 左中右显隐与宽度、中栏
  `preview | split`、默认打开已有笔记为预览。
- `src/view/sidebar.rs`：文件树层级、视图分组、保存视图（240 / 220 两种宽度）。
- `src/view/right_panel.rs` + `links_panel.rs`：链接 / AI / 大纲页签；出链、反链、
  未链接提及、相关笔记四段；语义/关键词来源标注；320 / 380 两种宽度。
- `src/view/confirm_dialog.rs`：发送前草稿卡 + 应用前 diff 卡；按钮
  `应用并保存` / `仅复制` / `取消`、`取消` / `发送`。
- `src/view/layout_settings.rs`：三张预设卡片、左右宽度/显隐、中栏模式、
  分栏比例、「复制为自定义布局」「重置」。
- 快捷键提示：`⌘E` 预览/编辑、`⌘B` 文件树、`⌘J` 链接、`⌘I` AI、`⌘K` 命令；
  最终 discoverable 快捷键待定，不抢 `⌘1/2/3`。

## Elyx 使用记录 / 坑

1. **文本必须显式 `fill`**：不写 fill 的 `text` 完全不渲染（不是默认黑色）。
2. **阴影 offset**：`shadow.drop-shadow.offset` 用 `[0px, 4px]`；单值 `2px`
   报 `invalid value for 'offset'`。
3. **固定高度 column stack 会拉伸 frame**：未声明高度的 frame 子层会吃掉剩余
   空间（预览里的引用块被拉成 393px 高）→ 需要贴合内容时显式写 `height: .auto`。
4. **组件库 overlap 警告**：`kit.elyx` 的所有导出组件都停在画板原点，
   `elyx diagnostics` 报 72 条 “Board-level layers overlap”。这是预期：
   该文件只作库、不渲染；三个布局文件本身 diagnostics 干净。
5. **渲染标注**：整文件/顶层 layer 默认带画布名称与 doc 标注，出图加
   `--no-annotations`（配 `--ref screen`）。
6. **图标**：本 lane 只允许 `.elyx` / PNG / README，未引入 SVG 资产；稿中用
   简单几何形状 + 文字表示图标（文件/文件夹/圆点/chevron），不是最终图标方案。

## 边界

- 只写 `docs/layouts/**`：`.elyx` 源文件、三张 PNG、本 README。
- 未改代码 / 配置 / 其他文档；未 commit / push。
