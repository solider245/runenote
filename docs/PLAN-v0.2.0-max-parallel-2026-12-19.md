# RuneNote v0.2.0 最大并行开发方案（待批准）

日期：2026-12-19 · 基线：`main@533f081` / v0.1.2 / `cargo test` 106 passed + 3 ignored / `cargo check` 0 warnings
目标：一次性收完 **100 条清单剩余 86 条** + **0.1.2 发布遗留**，产出公开的 **v0.2.0**。

---

## 0. 范围与口径

- 100 条清单里已完成 13 条（#1 #2 #15 #27 #28 #37 #38 #47 #77 #92 #93 #94 #95），#96（ImgBot PR）关闭不合并；**剩余 86 条**全部纳入本批。
- 0.1.2 遗留纳入本批：
  - v0.2.0 的 CHANGELOG / README（中英）/ AGENTS 测试基线更新，公开 release + checksums + latest.json + R2 镜像同步。
  - **三端 GUI 启动冒烟 + mac/Windows 的自动更新端到端**（0.1.2 → 0.2.0 实际走「检查更新 → 下载 → 重启更新」，验证 `bin/current`）。
- 明确不做（用户侧/需另行决定）：
  - #96（已关闭，不合并）。
  - mac 的 `sysadminctl -screenLock off`（需账号密码；已有 keepawake LaunchAgent 兜底）。
  - P16 的 OpenSSH 防删白名单（用户侧安全软件设置）。
  - **`runenote serve` 同步中心**：属于新的大版本功能，涉及 VPS/协议/鉴权决策；本方案默认不包含，见 §8（如需一起做请在批准时写「含 serve」）。
- 开工前 preflight：当前工作树有一处未提交 `.gitignore`（+`.alma-snapshots`），先决定保留并提交还是还原；确保 `git status` 干净后再开 lane。

### 资源约束（影响并行方式）

- omarchy：8 vCPU / 11G RAM（约 5G 可用）/ 文件系统 **btrfs**，`/home` 约 31G 可用。
- 每条 lane 用独立 git worktree + 分支，但 `target/` 通过 btrfs COW 克隆复用基线缓存（`cp -a --reflink=auto target <worktree>/target`），避免 6 份 6.7G 实体拷贝。
- 同时最多 4 条 cargo build（共享一个构建信号量/lock），每条 `CARGO_BUILD_JOBS=2`；代码编辑线程不设限。

---

## 1. 并行结构

**6 条实现 lane 同时开工 + 1 条集成线程 + 1 条只读复核线程。**

```
main@533f081
  ├─ lane/v020-core          L1  Vault / Editor / Search / Daily / Perf   (16 条)
  ├─ lane/v020-ai            L2  AI 面板                                  (11 条)
  ├─ lane/v020-mcp-skills    L3  MCP + Skill                              (16 条)
  ├─ lane/v020-sync-tg-git   L4  Sync / Telegram / Git                    (23 条)
  ├─ lane/v020-ui-robust     L5  UI/UX + 稳健性 + 首帧/刷新                (15 条)
  └─ lane/v020-release       L6  工程 / 发布 / 文档 / CI                   (5 条 + 文档)
        │
        ▼  Integrator（按 L1→L2→L3→L4→L5→L6 合并、解冲突、跑全量门禁）
  feat/v0.2.0 → main → tag v0.2.0 → release workflow → 三端更新 E2E
```

### 文件所有权

| lane | 主文件（独占） | 共享文件（受限改动，仅追加/局部） |
|---|---|---|
| L1 | `src/vault.rs`, `src/search.rs`, `src/daily.rs`, `src/view/editor.rs` | `src/state.rs`(核心/editor), `src/app.rs` |
| L2 | `src/ai.rs`, `src/view/right_panel.rs` | `src/state.rs`(AI), `src/view/settings.rs`(AI 段), `src/skills.rs`(只 #24) |
| L3 | `src/mcp.rs`, `src/skills.rs`, `src/view/mcp_view.rs`, `src/view/skills_view.rs` | `src/state.rs`(MCP/Skills) |
| L4 | `src/sync.rs`, `src/notify.rs`, `src/git.rs` | `src/state.rs`(sync/TG/Git), `src/view/settings.rs`(sync/TG/Git 段) |
| L5 | `src/main.rs`, `src/view/mod.rs`, `src/view/sidebar.rs`, `src/view/palette.rs`, `src/theme.rs` | `src/app.rs`, `src/state.rs`(UI/日志/lock) |
| L6 | `.github/workflows/*`, `rustfmt.toml`, `.editorconfig`, `.github/ISSUE_TEMPLATE/*`, `THIRD_PARTY_LICENSES.md`, `CHANGELOG.md`, `README*.md`, `AGENTS.md`, `scripts/*` | `Cargo.toml`(仅版本号) |

共享文件纪律：只改自己功能对应的函数/区块，禁止整文件格式化或重排；每条 lane 提交小 commit；由 Integrator 串行合并并按需解冲突。

---

## 2. 各 lane 任务清单（86 条全分配）

### L1 · core-cache：Vault / Editor / Search / Daily / Perf（16 条）
`#3 #4 #5 #6 #7 #9 #10 #11 #12 #13 #14 #72 #73 #74 #75 #89`

- #3 标题搜索平手按 mtime；#4 正文多词 AND + 片段居中词。
- #5 外部链接点击处理（复制/提示）；#6 保存原子写（tmp + rename）。
- #7 `[[标题#小节]]` 跳标题；#14 记住上次活动笔记/标签。
- #9 文件名清理 Windows 非法字符；#89 过滤 Windows 保留名（CON/PRN…）。
- #10 编辑器字号/行高配置；#11 日笔记模板 `{{time}}`/`{{weekday}}`；#12 上/下一天日笔记；#13 命令面板补 3 项（复制 wikilink/删除当前笔记/在文件夹显示）。
- #72 >200KB 预览截断 + 查看全文；#73 词/字统计只在保存时算；#74 忽略 `target/vendor/dist`；#75 搜索命中上限 100 提前 break。
- 测试重点：原子写（失败不毁原文件）、search AND/排序/上限、heading 跳转、Windows 文件名、daily 模板、命令注册；screenshots：`search`、`daily`、`home`。

### L2 · ai：AI 面板（11 条）
`#16 #17 #18 #19 #20 #21 #22 #23 #24 #25 #26`

- #16 temperature 可配；#17 `reasoning_content` 单独展示；#18 空 content + `finish_reason=length` 明确提示 max_tokens 用尽；#19 连接 10s/读 90s 超时。
- #20 失败重试保留上条 prompt；#21 历史裁剪（最近 12 条或 24k 字符）；#22 `include_usage` + tokens/耗时显示；#23 `/models` 下拉；#24 skills 总长上限 20k 截断提示；#25 回复复制按钮；#26 附加笔记截断提示。
- 测试重点：SSE 解析含 reasoning、空 content 报错、历史裁剪边界、usage 解析、models 列表 mock、重新请求携带 prompt；screenshots：`ai`、`settings`。

### L3 · mcp-skills：MCP + Skill（16 条）
`#29 #30 #31 #32 #33 #34 #35 #36 #39 #40 #41 #42 #43 #44 #45 #46`

- MCP：测试中状态、全部测试、上次耗时 ms、工具名 chips、name trim/去重、`cwd`、粘贴 JSON 批量导入、打开目录。
- Skill：全部启用/停用、改 slug、批量导入目录、启用数/总字符数、system prompt 预览弹窗、enabled 排前、复制路径/打开目录、中文名 slug 用 hash/时间戳。
- 测试重点：mcp.json 保留字段回归、cwd 生效、JSON 导入合并、skill 扫描/排序/改名/批量导入、slug 冲突处理；screenshots：`mcp`、`skills`。

### L4 · sync-tg-git：Sync / Telegram / Git（23 条）
`#48 #49 #50 #51 #52 #53 #54 #55 #56 #57 #58 #59 #60 #61 #62 #63 #64 #65 #66 #67 #68 #69 #70`

- Sync：4 并发上传/下载、XML entity 解码、进度、取消、失败重试一次、prefix 规范化、相对时间、最近 5 条日志、`.MD` 大小写、删除同步可选、manifest 清理。
- Telegram：>3900 字拆条、失败重试 + 错误提示、发送当前笔记快捷键、timeout 10s、测试发送 getMe 显示 bot 名、60s 内事件合并。
- Git：一键 `git init`、commit 模板可配、缺 user 提示、状态栏短 SHA 复制、自动提交防抖可配、最近 5 commit 弹窗。
- 测试重点：mock S3（并发、重试、prefix、delete、XML 解码）、mock TG（拆条、getMe、合并、超时）、临时 git repo（init/无 user/模板/历史）；screenshots：`sync-settings`、`settings`。

### L5 · ui-robust：UI/UX + 稳健性 + 首帧/刷新（15 条）
`#8 #71 #76 #78 #79 #80 #81 #82 #83 #84 #85 #86 #87 #88 #90`

- #8 文件树按最近修改排序切换；#71 首帧先画壳、vault 扫描挪 `on_ready`；#76 回前台检测外部修改 refresh。
- #78 新建笔记自动聚焦；#79 右键复制 wikilink/路径；#80 标签右键（关闭其他/右侧）；#81 搜索空结果清空按钮；#82 `⌘\` 专注模式；#83 快捷键一览弹窗；#84 状态栏上次保存时间。
- #85 日志 `app_dir/runenote.log` 滚动 1MB；#86 toast/日志脱敏 api_key/token；#87 config 原子写；#88 单实例锁；#90 panic hook 写日志 + 下次启动提示。
- 测试重点：config 原子写、脱敏函数、单实例锁双进程、hello + 旧日志提示、快捷键表；screenshots：新增 `keys-help`、`focus-mode`、`search-empty` + 现有 11 张。

### L6 · release-eng：工程 / 发布 / 文档 / CI（5 条 + 文档）
`#91 #97 #98 #99 #100` + v0.2.0 文档/验收脚本

- #91 CI 加 clippy（先只记录 warning 数，不卡死）；#97 `rustfmt.toml` + `.editorconfig`；#98 issue/PR 模板；#99 CI 加 Windows 构建 job；#100 `cargo metadata` → `THIRD_PARTY_LICENSES.md`。
- 更新 `CHANGELOG.md`（v0.2.0 全量条目）、`README.md` / `README.en.md`（新功能/快捷键/配置项）、`AGENTS.md`（新测试数/场景数）；`scripts/run-acceptance.sh` 增加新截图场景；release workflow 如缺项补齐。
- 测试重点：workflow YAML 本地校验、`THIRD_PARTY_LICENSES.md` 生成可复现、`cargo check` 0 warnings 保持。

---

## 3. 测试策略

1. **单元测试**（各模块 `#[cfg(test)]`）：每个可纯函数化行为至少 1 条；新增测试目标总量 ≥ 44 条（总测试数从 106 提升到 **≥150 passed**）。
2. **集成/mock 测试**（`src/acceptance_tests.rs` + `tests/mock_*.py`）：AI SSE、MCP stdio、S3、Telegram、临时 Git 仓库；覆盖每条 lane 的 boundary/错误路径；**不连真网**。
3. **Headless 截图**：`scripts/run-acceptance.sh` 现有 11 场景全部通过；新增 `keys-help`、`focus-mode`、`search-empty` 等场景；每张 >10KB 且非空。
4. **静态门禁**：`RUSTUP_TOOLCHAIN=1.99.1 cargo check --bin runenote` 0 warnings；`cargo test --bin runenote` 全过；`cargo clippy` warning 数 ≤ 基线记录；保持 `#![deny(unsafe_code)]`。
5. **安全扫描**：验收脚本里的 secret/个人路径扫描保持通过；测试用临时目录，不碰真实 vault。
6. **真机 GUI**：
   - Linux（omarchy 本机）：构建 release 调试（或 debug）启动 + headless 截图。
   - macmini：解锁保持（keepawake）；`hc run` + `alma cu shot/get_app_state` 实测启动、设置、关于版本号。
   - P16：SSH + 交互式计划任务（session 1）启动 + 截图，验证窗口与版本。
7. **只读复核**：集成完成后开 1 条只读审查线程（codex 只读或 reviewer）检查 diff / 密钥 / 回归 / 文档一致性，问题清零或明确记录。

---

## 4. 全局验收标准（Definition of Done）

- [ ] 86 条全部有对应 commit/代码/测试；#96 记录为关闭无改动。
- [ ] `cargo check --bin runenote`：**0 warnings**；`cargo test --bin runenote`：**≥150 passed / 0 failed / 3 ignored**。
- [ ] `scripts/run-acceptance.sh` 全绿：mock 测试 + 11 旧场景 + 新场景截图；secret scan 通过。
- [ ] 新行为的关键验收证据（每条 lane 抽查）：
  - L1：保存写临时文件后 rename；`[[标题#小节]]` 定位到标题；`a b` 搜索命中两词；Windows 非法/保留文件名被替换。
  - L2：mock SSE `reasoning_content` 可见；空 content + length 给出明确错误；历史裁剪后请求 body 符合上限。
  - L3：保存 `mcp.json` 不丢未知字段（回归）；skill `SKILL.md` 子目录可扫描/改名/启停；粘贴 JSON 导入合并。
  - L4：mock S3 并发上传/下载、prefix 规范、`*.conflict-*` 仍排除、`.MD` 识别；mock TG 拆条/getMe/合并；git init 与无 user 提示。
  - L5：config 原子写；单实例锁；日志 1MB 滚动与脱敏；⌘\ 专注模式；快捷键弹窗截图。
  - L6：CI clippy/Windows job YAML 校验；THIRD_PARTY_LICENSES 可重生成；README/CHANGELOG 与行为一致。
- [ ] 版本：`Cargo.toml` = `0.2.0`，commit，push tag `v0.2.0`；GitHub Actions release run **success**。
- [ ] 校验资产：linux-x64 / macos-arm64 / windows-x64.exe + `checksums.txt` + `latest.json`；匿名访问 URL 200/206；sha256 一致；R2 镜像同步（私用）。
- [ ] **三端 GUI 冒烟 + 更新 E2E**：Linux + macmini + P16 从 0.1.2 实走「检查更新 → 下载 0.2.0 → 重启更新 → 关于显示 0.2.0 / `bin/current` = 0.2.0」，旧版本可回退（`previous`）。
- [ ] 只读复核无阻断问题；工作树干净，lane worktree/branch 清理；旧 infra-configs worktree 清理（可选）；记忆/EdgeEver 记录更新。

---

## 5. 时间线（估算）

- **Wave 0**（约 10 分钟）：preflight（`.gitignore`、基线 `cargo test`、建 6 个 worktree/分支 + reflink target）。
- **Wave 1**（约 60–90 分钟）：L1–L6 并行；各 lane 自测 + 提交。
- **Wave 2**（约 20–30 分钟）：Integrator 顺序合并 L1→L6，解 `state.rs`/`settings.rs` 冲突，跑全量测试/截图为绿。
- **Wave 3**（约 30–45 分钟）：发布 v0.2.0、三端冒烟 + 更新 E2E、只读复核、清理与归档。
- 预计总耗时约 **2–2.5 小时**（不含 runenote serve）。

---

## 6. 风险与回滚

- `state.rs` / `settings.rs` 多 lane 冲突：只追加、不格式化；Integrator 合并；每次合并后立即 `cargo check`+测试。
- 并行编译内存/磁盘：btrfs reflink 克隆 target；`CARGO_BUILD_JOBS=2`；同时最多 4 个 build；不足则临时停 lane 等构建锁。
- 发布失败：tag/Release 未成功前不删 0.1.2；失败可删 tag/Release 重打；R2 只在三端资产校验一致后同步。
- 更新 E2E 失败：保留 `previous`（0.1.2）可回退；记录失败原因，修复后重发补丁版本或重打 v0.2.0。
- 数据安全：测试只用临时目录/fixtures；真实 vault 与个人配置不进测试；打包前 secret scan。

---

## 7. 需要你批准时确认的三件事

1. 版本号用 **v0.2.0**（不跳大版本）。
2. 本批默认**不含** `runenote serve`（见 §8）；要一起做请写「含 serve」。
3. 开工前 `.gitignore` 的 `.alma-snapshots` 改动：**保留并提交** 还是 **还原**？（默认建议保留并提交，方便以后快照不脏树。）

---

## 8. 可选 Track S：`runenote serve` 同步中心（默认不做，需你确认）

如果批准「含 serve」，在 Wave 2 之后追加 1 条 lane（预估 800–1500 行、再加 45–60 分钟）：

- **默认假设**（如无异议）：同一 `runenote` 二进制加 `runenote serve` 子命令（无窗口 HTTP 服务）；单 token Bearer 鉴权；VPS 只做 vault 文件 + 权威 `seq` 变更日志 + `.runenote/history/` 快照；SSE `/events?since=seq` 实时通知；删除墓碑默认保守开关；不做网页端/多用户/账号体系。
- **客户端**：设置里增加「Hub 同步」模式（或 `sync.mode=hub`），按 `since=seq` 拉取差异、推送本地修改、冲突生成 `*.conflict-*` 副本并排除同步；复用现有 S3 同步的 `SyncReport`/取消/重试/日志能力。
- **测试**：新单测（seq 推进、增量/删除墓碑、token 401、SSE 重连、冲突文件）+ 本地 `runenote serve` 启停集成测试（127.0.0.1 临时端口）+ 客户端/服务端双端同步往返测试；不复用真实 VPS 做自动化。
- **验收**：本机起 serve → 两个临时 vault 客户端同步（新增/修改/删除/冲突）→ 关掉重启后 seq 不丢；VPS 部署留到批准后另做（需定机器与域名/反代）。
- **不并入本批的情况**：按 §7 默认，v0.2.0 先发 86 条与发布遗留，serve 留到下一轮单独设计。
