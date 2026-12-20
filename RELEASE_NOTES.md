# RuneNote v0.3.5

性能 / 规模收口 + 插件生命周期：搜索内存、Hub 大 vault 写入、sync 增量哈希、插件 remove、capture 剪贴板与冲突清单。

## 重点

- **搜索内存**：8,000 篇 search 峰值 RSS **361MB → 281MB（−22%）**；语义不变，耗时在噪声内未宣称加速。
- **Hub 扩展**：500 篇首推 **31.6s → 6.5–7.0s**，2,000 篇 **200.8s → 24.7–30.9s**；append-only journal + 周期快照，崩溃/重启可重放，协议兼容旧客户端。
- **sync 增量哈希**：500 篇无变更轮 **1.8–2.4s → 58–95ms（−96–97%）**；保守校验 size+mtime_ns，损坏/旧 manifest 安全回退。
- **插件 remove**：`runenote plugins remove <id> [--dry-run] [--purge-data] [--json]`；默认保留 plugin-data，symlink 不越界。
- **快捷记录/冲突清单**：`capture --clipboard` 跨平台默认 + 注入/超时安全；`runenote conflicts [--vault] [--json]` 只读列出冲突副本。

## 验证

- `cargo test --bin runenote`：**670 passed / 4 ignored**（+61 新测试）
- `cargo check --bin runenote`：0 warnings
- `scripts/run-acceptance.sh`：全绿
- 性能实测报告：`docs/PERF-v0.3.5-{search,hub,sync}.md`
