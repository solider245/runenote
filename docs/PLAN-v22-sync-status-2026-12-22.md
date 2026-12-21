# Lane B · 同步失败状态与告警（2026-12-22）

夜间并行计划（`docs/PLAN-2026-12-22-overnight.md`）目标 3 的代码 lane。分支
`feat/v22-sync-status`，worktree `runenote-wt-v22-sync`，不 commit、不推远端。

## 目标

同步失败要「看得见、记得住、能重试、可选告警」：

- `SyncState` 记录最后错误、连续失败次数、最后成功/失败时间。
- 状态栏云 chip 显示失败态（`云: 失败` / `云: 失败 ×N`）+ 详细 tooltip。
- 设置 → 同步中心显示连续失败次数、最后错误、上次成功时间，并提供「重试同步」。
- 可选 Telegram 失败告警：同一串失败只告警一次（首次），成功清零后下次失败再告警；
  通知批处理仍负责合并 60 秒内的突发消息，不刷屏。

## 文件所有权

| 文件 | 改动 |
|---|---|
| `src/state.rs` | `SyncState` 字段 + `record_failure` / `record_success` / `failing` / `alert_failure` / `failure_chip` / `stamp`；`finish_sync_ui` 记账；新增 `finish_sync_error_ui`；`sync_status_full` 失败态 tooltip；单测 |
| `src/sync.rs` | 未改（只复用 `SyncReport` / `summary_error` / `truncate_error`） |
| `src/app.rs` | 同步结果处理：硬错误走 `finish_sync_error_ui`；失败告警仅在 `alert_failure()`（每串失败一次） |
| `src/view/mod.rs` | `status_bar` 的云 chip 失败文案与颜色 |
| `src/view/settings.rs` | 同步中心错误区块：连续失败、错误、上次成功、重试、复制；headless 渲染断言 |
| `CHANGELOG.md` | 一行 |

## 状态模型

```text
last_error: Option<String>      最后失败的错误（成功清空）
consecutive_failures: u32       连续失败次数（成功归零）
last_success_at: Option<i64>     最后成功时间（unix 秒）
last_failure_at: Option<i64>     最后失败时间（unix 秒）
```

- 来自 `SyncReport.errors`（逐文件错误）或硬错误（spawn/传输）。
- 仅内存，重启后从零开始；不改 `sync-state.json` / manifest 格式，不动同步引擎。
- `last_error()` 优先读字段，没有时回退解析 `last_summary`，兼容旧状态。

## 告警规则

- 首次失败（`consecutive_failures == 1`）发一条 `SyncFailed`。
- 同一串后续失败不重复发；成功（`SyncComplete`）后计数清零，下次失败重新告警。
- 仍受 `notify.on_sync_fail` 开关与 60 秒合并窗口约束。

## 验收

```bash
cd ~/AlmaProjects/runenote-wt-v22-sync
RUSTUP_TOOLCHAIN=1.99.1 CARGO_TARGET_DIR=$PWD/target cargo check --bin runenote --tests
RUSTUP_TOOLCHAIN=1.99.1 CARGO_TARGET_DIR=$PWD/target cargo test --bin runenote
git diff --check
```

新增测试：

- `sync_failure_state_counts_records_and_clears`
- `sync_status_full_reports_failure_details`
- `sync_status_full_clears_error_after_success`
- `finish_sync_ui_tracks_failures_then_success`
- `finish_sync_error_ui_lands_failure_state`
- headless：`status_sync_chip_shows_failure_state_and_tooltip`、`sync_section_shows_failure_details_and_retry`

## 回滚

未合入直接丢弃分支/worktree；合入后主线 revert 单个 commit。无数据/配置迁移，无需备份。
