# v0.5.1 lane A · `Vault.tree_index` 缓存失效修复（2026-12-22）

## 背景

`Vault.tree_index`（`src/vault.rs`）是侧栏文件树的派生缓存，用 `OnceLock<TreeIndex>` 懒构建。
`TreeIndex` 里存的是 **`notes` 的下标**（`notes_by_name` / `notes_by_recent`）。
`refresh_vault`（`src/state.rs`）原地替换 `v.notes` / `v.dirs` 时没有清掉这个缓存，
于是外部改动后：

- 新增笔记不可见（索引还是旧的）；
- 删除笔记后旧下标可能越界（`notes[i]` panic）或指到别的笔记。

切换 vault / 首次扫描都是新建 `Vault`，缓存本来就是空的；只有 `refresh_vault` 这一条路会原地改内容。

## 改动

- `src/vault.rs`
  - 新增 `Vault::set_contents(notes, dirs)`：替换 `notes`/`dirs` 并重置 `tree_index = OnceLock::new()`。
  - `tree_index` 注释改为「纯缓存，所有原地替换必须走 `set_contents`」。
- `src/state.rs`（仅 `refresh_vault` 区域）
  - `v.notes = notes; v.dirs = dirs;` → `v.set_contents(notes, dirs);`。
- 回归测试（`ui_robust_tests`，`refresh_vault_*` 测试旁）
  - `refresh_vault_invalidates_the_tree_index`：先访问 `tree_index()` 预热 → `refresh_vault` 新增笔记 → 索引包含新笔记 → 再删除笔记 → 索引只剩剩余笔记，且每个下标都 `< notes.len()`（不越界）。

## 验收

- `cargo check --bin runenote --tests`：0 warnings。
- 全量 `cargo test --bin runenote`：全绿（含新回归测试）。
- `git diff --check`：无空白错误。

## 回滚

- 独立 worktree / 分支 `feat/v22-vault-index`，未合入可直接丢弃；合入后 revert 单条 commit。
