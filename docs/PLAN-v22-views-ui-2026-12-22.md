# Lane F · views-ui：侧栏视图新建 / 编辑 / 删除表单（2026-12-22）

所属：`docs/PLAN-2026-12-22-overnight.md` lane F。分支 `feat/v22-views-ui`，
worktree `runenote-wt-v22-views`。不 commit、不推远端。

## 目标

侧栏「视图」区从只读列表升级为可管理：

- 新建视图：名称（必填）、查询、文件夹、标签。
- 编辑已有视图：同一个表单预填，保存后 id 不变、查询结果重新计算。
- 删除视图：两步确认（第一次点「删除」变成「确认删除」）。
- 持久化到 `<vault>/.runenote/views.json`，沿用现有 0600 原子写。
- 校验空名 / 重名，错误内联显示在表单里，表单不关闭。
- 表单可键盘操作：字段 Tab 可达，Enter 提交，Esc 关闭；元素 key 稳定。

## 文件所有权（本 lane 只改这些）

- `src/view/sidebar.rs`：视图区按钮、列表行、表单渲染。
- `src/state.rs`：仅 views 区段（`ViewsForm` 字段/默认值、表单开关/提交/删除函数与测试）。
- `src/views.rs`：必要处（本次无需改动，存储层已支持）。
- `docs/PLAN-v22-views-ui-2026-12-22.md`（本文件）。
- `CHANGELOG.md`：仅一行。

## 设计

`ViewsForm`（UI 暂存，不持久化）：`open`、`editing: Option<String>`、四个
`TextEdit`（name/query/folder/tags）、`error: Option<String>`、`delete_armed: bool`。

状态层入口：

| 函数 | 作用 |
|---|---|
| `views_form_open_new()` | 新建模式，清空字段；无 vault 时 toast 拒绝 |
| `views_form_open_edit(id)` | 按 id 预填；不存在时 toast |
| `views_form_close()` | 丢弃表单状态 |
| `views_form_submit()` | 校验并写盘；成功关闭，失败保留并填 `error` |
| `views_form_delete()` | 两步删除；成功关闭表单 |

提交时的字段处理：名称/查询/文件夹去首尾空白；空文件夹视为 `None`；tags 按
中英文逗号切分、去空、空列表视为 `None`。名称校验复用 `ViewsStore::add/update`
（空名、重名），写盘复用 `ViewsStore::save`（目录自动创建、0600、临时文件 + rename）。

Vault 切换时 `load_views_for_vault` 一并丢弃表单，避免编辑到另一个 vault 的视图。

侧栏元素 key：

- 新建按钮 `view-new`；每个视图行 `view-row-<id>`，打开 `view-<id>`，编辑 `view-edit-<id>`。
- 表单 `views-form`，字段 `views-form-name/query/folder/tags`，按钮
  `views-form-save/cancel/delete`，错误 `views-form-error`。

## 测试

- `state.rs`：表单新增 → 落盘 → 重载；重名/空名报错且不落盘；编辑预填并保持 id；
  两步删除；vault 切换清空表单。
- `view/sidebar.rs`：headless 渲染表单字段/按钮；用键盘输入名称后 Enter 提交；
  重名错误显示 `views-form-error`；编辑并删除后 `views.json` 同步。

## 验收

- `RUSTUP_TOOLCHAIN=1.99.1 CARGO_TARGET_DIR=$PWD/target cargo check --bin runenote --tests`：0 warnings。
- 全量 `cargo test --bin runenote` 通过。
- `git diff --check` 干净。

## 回滚

独立 worktree/branch，未合入可直接丢弃；合入后由主线 revert 单个 commit。
