# RuneNote v0.4.0

- AI 三模型槽位：chat / embedding / vision 可共用一个网关+key，也可各自独立地址/key；新增 `ai-config --json|--check` 与设置页三槽位配置/校验（key 不泄漏）。
- AI 双确认：一键动作先确认再发送；AI 写回前一律 diff 预览，取消零写入；`confirm_before_send` 可关，但应用确认不可跳过。
- 相关笔记：本地 embedding 派生索引（可重建/增量/坏索引回退）；未配置时退回关键词/标题相关。
- Vision：明确点「让 AI 看图片」才发图，≤2 张、单张 ≤4 MiB、只允许 vault 内图片并拒绝穿越。
- 自动链接：出链 / 反链 / 未链接提及 / 相关笔记四段；转链/插链走 diff 确认，不自动创建缺失笔记。
- 三套布局：默认·阅读工作台 / 沉浸阅读 / 创作·AI 工作台，`layouts.json` 可自定义（宽度/显隐/中栏模式/分栏比例/custom），设置页可切/调/重置；已有笔记默认预览，新建编辑。
- 虚拟视图 v1：`.runenote/views.json` 保存搜索，侧栏过滤显示；物理文件夹不动、不生成软链接。
- 验证：927 passed / 4 ignored；check 0 warnings；acceptance 297 秒全绿；真实 8126 篇库只读 QA（前后指纹一致、check-note 2.13s/1.06s）；布局三套截图 `out/gui/v0.4.0-layouts/`。
