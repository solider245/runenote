# v0.3.1 日用化下一批（2026-12-19）

> 基线：`main@a0994dd`（v0.3.0 发布后文档提交）。NAS 真实数据同步测试已通过（`docs/sync-nas-test-2026-12-19.md`）。
> 本批目标：把真实数据测出的 bug 和上一轮从日常使用角度列出的缺口补上；不发布版本、不打 tag，等主线合并且用户确认后再决定 v0.3.1 发布。

## 7 条并行 lane（5 SubQ + 2 OpenRouter nemotron）

| Lane | 模型 | 任务 | 文件所有权 |
|---|---|---|---|
| L1 `longname-atomic-write` | SubQ | 修复超长中文文件名下的原子写临时名（vault + Hub） | `src/vault.rs`, `src/hub.rs`, `src/sync.rs` |
| L2 `ai-chat-persist` | SubQ | 按笔记持久化 AI 对话、重启恢复/切笔记恢复/清空删除 | `src/state.rs`, `src/ai.rs`, `src/app.rs` |
| L3 `find-replace` | SubQ | 查找条加替换当前/全部替换 | `src/state.rs`, `src/app.rs`, `src/view/editor.rs`, `src/view/mod.rs` |
| L4 `tree-fold-move` | SubQ | #46 文件树折叠全部 + #47 笔记移动到文件夹 | `src/state.rs`, `src/app.rs`, `src/vault.rs`, `src/view/sidebar.rs`, `src/view/mod.rs` |
| L5 `daily-mini-ux` | OpenRouter | #49 新建自动命名、#50 外链 hover、#58 TG 元信息、#59 Git 历史复制 SHA、`search.max_hits` 设置输入 | `src/state.rs`, `src/notify.rs`, `src/sync.rs`, `src/view/settings.rs`, `src/view/mod.rs` |
| L6 `installer-autostart` | OpenRouter | 三端启动器/自启脚本与模板（mac .app/LaunchAgent、Win 快捷方式/任务、Linux .desktop/autostart） | `scripts/install/*`, `docs/INSTALL.md` |
| L7 `sync-cli-headless` | SubQ | 新增无窗口 `runenote sync`（once，Hub/S3 复用现有同步/游标，JSON 摘要） | `src/main.rs`, `src/state.rs`, `src/sync.rs`, `src/hub.rs` |

## 验收

- L1：vault 原子写与 Hub 原子写 temp 名改为与目标 basename 长度无关的唯一短名（同目录），旧 `.tmp-*` 清理兼容；240+ 字节中文文件名保存/同步/删除/清理测试通过（用真实长名形态构造）。
- L2：AI 对话按当前笔记 rel 存 `app_dir/ai-chats.json`（0600 原子写），启动/切笔记恢复，清空删除该笔记条目，损坏/缺失文件安全忽略；测试覆盖。
- L3：查找条支持替换输入、替换当前、全部替换（空替换=删除），行为与匹配索引一致；测试覆盖边界/Unicode。
- L4：文件树有折叠全部；笔记菜单可移动到文件夹（处理同名/目标非法/当前文件夹），迁移后 tab 路径更新或明确安全策略；测试覆盖。
- L5：每项有单测/可验证；新建自动命名有配置开关（默认不改变旧行为）；外链 hover 不破坏点击；TG 元信息不泄露凭据；Git 历史行有复制 SHA；max_hits 设置页写入并持久化。
- L6：脚本有语法检查/干跑说明，mac `.app`/LaunchAgent、Win 快捷方式/AtLogOn 任务、Linux `.desktop`/systemd user timer 模板；不执行真实安装（除非用户确认），不写 token。
- L7：`runenote sync` 不开窗，读 config/vault + manifest，Hub/S3 各走现有代码，stdout JSON `{ok,uploaded,downloaded,skipped,conflicts,errors,summary}`，错误非 0；测试用本地 Hub mock；可被 timer 调用。

## 约束

- 不碰真实三端 app 配置/vault；不碰 NAS 测试 Hub 数据（测试脚本可用临时端口）；不推云端测试配置；不加依赖/unsafe/fmt。
- 各 lane 独立 worktree、不 commit/push；主线合并后清理冲突，跑 check/test/acceptance；NAS 真实同步测试只在必要时回归（可先用单元测试）。
