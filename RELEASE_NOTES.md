# RuneNote v0.6.0「性能 100x」

- **持久搜索索引**：新增 SQLite FTS5 派生索引（`app_dir/search-index/<vault-key>/`），正文搜索与虚拟视图过滤走索引；增量更新、损坏自动重建、绝不写 vault，语义与线性扫描逐条一致。选择性查询微基准 4.2x。
- **链接图持久增量缓存**：`app_dir/link-cache/<vault-key>/` 按笔记内容 hash 缓存出链/反链/提及，启动预载、只重算变化笔记；2000 篇 full 1.11s → warm 0.30s。
- **启动元数据缓存**：扫描快照写入 `app_dir/vault-cache/<vault-key>.json`，启动先秒装缓存、后台重扫合并，不再等 SMB 全扫；2000 篇冷扫 37ms → 热启动 16ms。
- **打开笔记首帧加速**：先出标签/标题/骨架，不在 UI 线程同步渲染大笔记；≥256KB 暂停自动预览；命中 body cache 只 stat；后台限 2 并发预取。
- **大笔记分块编辑**：≥128KB 自动按 ~3KB 分块，只把当前块交给 TextArea，带「上一块/下一块/跳块」；455KB 编辑首帧 debug 64.7s → 543ms，release **34.2ms**。
- **验证**：1105 passed / 10 ignored；check 0 warnings；acceptance 全绿（454 秒）；guardrails OK。
- **已知限制**：分块模式下 undo 历史按块重置、查找/替换只作用于当前块；常见词搜索在索引路径下可能比线性扫描慢（均受 max_hits 限制）；SMB 本地镜像、AI 流式增量渲染、Vault 切换异步化仍是后续可选项。
