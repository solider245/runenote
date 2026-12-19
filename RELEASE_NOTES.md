# RuneNote v0.3.1

日用化迭代 + Windows 无控制台黑窗版本。

## 重点

- **Windows GUI 子系统**：`runenote.exe` 改为 WINDOWS_GUI（PE Subsystem=2），桌面/快捷方式/更新器启动不再弹出黑色控制台；CLI（`--version`/`--help`/`serve`/`sync`）在重定向/管道下照常输出；CI 增加 PE 子系统守卫。
- **真实数据同步修复**：超长中文文件名原子写（vault + Hub）改用短临时名，240+ 字节文件名可保存/同步；真实 188 篇 NAS 数据同步验证通过（187 篇首推、增量、冲突副本）。
- **AI 对话持久化**：按笔记保存 `ai-chats.json`（0600，每篇 200 条），切笔记/重启恢复，清空只删当前。
- **查找替换**：`⌘F` 查找条支持替换当前与全部替换。
- **文件树/整理**：折叠全部、移动到文件夹。
- **日常小项**：新建按 H1 自动命名（默认关）、外链 hover、Telegram 元信息、Git 历史复制 SHA、设置页 `search.max_hits`。
- **快捷入口/自启脚本**：macOS `.app`/LaunchAgent、Windows 快捷方式/AtLogOn、Linux `.desktop`/systemd timer（默认 dry-run）。
- **无窗口 `runenote sync`**：Hub/S3 一次同步，供启动器/定时器调用。

## 验证

- `cargo check --bin runenote`：0 warnings
- `cargo test --bin runenote`：524 passed / 3 ignored
- `scripts/run-acceptance.sh`：15 场景截图 + 插件 CLI 冒烟 + 密钥扫描全绿
- Windows 构建 CI 校验 PE Subsystem=2；三端 GUI/更新 E2E 记录见 `docs/gui-smoke-*.md`
