# RuneNote v0.5.1

- **首启单页引导**：砍掉三步向导。已配置 AI → 主按钮「让 AI 接管当前笔记」（关闭引导、打开右侧 AI、附当前笔记、预填提示词并聚焦；不自动发送、不写 vault；无打开笔记时先开欢迎/最近一篇）。未配置 AI → 同页填 Base URL / API Key / Model +「保存并让 AI 接管」+「跳过」。
- **AI 优先接入**：新增根目录 `ONBOARDING.md` 与 `runenote setup` / `runenote doctor`。`setup` 一次准备 vault/app 目录并写 AI/Hub 配置（幂等、`--dry-run`、`--json`、写前备份、保留已有非空值、key/token 只从环境变量读且永不打印）；`doctor --json` 只读体检（0/1/2 退出码）。
- **侧栏文件树缓存修复**：`refresh_vault` 原地替换 notes/dirs 时丢弃 `tree_index` 缓存，外部新增/删除笔记后侧栏不再漏项/越界。
- **同步失败可见性 + 告警**：失败/连续失败/最后成功时间进入 SyncState；状态栏失败态（`云: 失败 ×N`）与 tooltip；设置同步中心显示最后错误并支持「重试同步」；Telegram 失败告警每串失败只发一次，成功清零。
- **多笔记检索遗留**：自动附相关笔记加 30 秒签名缓存（换提问/rescan/过期即失效）；正文检索关键词 AND 零命中时回退 OR 加权（命中词种数/次数/标题加分），AND 有命中保持原语义。
- **`runenote embed-index` CLI**：`--status/--dry-run/--apply/--limit N/--batch N/--json`，按 `(rel, sha256)` 断点续跑、检查点落盘、连续失败自停；默认只读不发请求，key 不打印。
- **虚拟视图表单**：侧栏「视图」支持新建/编辑/删除（名称/查询/文件夹/标签），写入 `.runenote/views.json`（0600 原子写），空名/重名内联报错，键盘可操作。
- **运维/工具**：新增 `scripts/deploy/hub-rebuild.py`（dry-run/apply/rollback、集成测试）与 `hub-backup.sh` 状态文件/可选失败告警；生产 Hub 已从 8033 混合数据重建为 8128 篇干净镜像（绑定 `0.0.0.0:8787`，token 保护，LAN 可达）。
- **验证**：1070 passed / 8 ignored；check 0 warnings；acceptance 全绿；guardrails OK；wow 冒烟 5/5 PASS（Windows 新 exe）。
- **已知限制**：整库 embedding 索引仍未实际全量建立（CLI 已支持限额/断点，避免烧免费额度）；Hub 外网入口未开放（LAN 可用；公网需另行确认隧道/Access 方案）；跨笔记改写仍整篇替换粒度。
