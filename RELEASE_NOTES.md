# RuneNote v0.6.1「搜索与启动丝滑」

- **搜索后台 worker**：搜索索引同步与查询移出 UI 线程，由独立 worker 独占 SQLite 连接；每个 vault generation 只同步一次，打字防抖后异步查询，旧结果按 request id 丢弃，重复查询走 LRU 缓存，输入不再卡顿。
- **短词搜索优化**：1–2 字查询改 notes 驱动 + 分段提前退出；3 字以上仍走 FTS。8000 篇合成库 debug 基准 1/2/3 字查询 21.9 / 19.7 / 28.7ms，全部在后台执行。
- **搜索结果 30 条 + 显示更多**：侧栏默认只渲染前 30 条，避免每帧铺满卡片；`max_hits` 语义与同步 API 不变。
- **搜索索引后台预热**：vault 安装/重扫后在启动任务落定后后台预同步当前 generation（首次 schema v2 重建也不等输入）；保存/重命名/重扫触发防抖增量回温；worker 内预热与查询串行合并，切换 vault 丢弃旧预热结果。
- **启动缓存/预载/快照后台化**：vault 缓存读取解析、链接图预载、git 状态探测、安装后的 `config.json` 写入与重扫快照序列化全部移出或延后 UI 线程；8k 快照 encode 75.5ms / decode 36.3ms 不再压启动路径，warm load 18.4ms。
- **启动 I/O 收尾**：首帧前的 AI 对话读取与 vault 安装时的 `views.json` 读取改为后台线程 + poll 安装（headless/同步 setup 不变；切换 vault 丢弃过期结果；读盘期间的新会话不被覆盖）；冷扫后的快照写盘走串行后台队列。
- **可观测性**：新增 `search:` / `search: warm` / `startup:` 时间线日志，记录同步、查询、渲染与各启动阶段耗时。
- **验证**：1131 passed / 11 ignored；check 0 warnings；acceptance 全绿（662 秒）；guardrails OK。
- **已知限制**：SQLite 统一缓存（link-cache / vault-cache 仍为 JSON）与插件化索引仍暂缓；AI 流式增量渲染、Vault 切换异步化、SMB 本地镜像仍是后续可选项。
