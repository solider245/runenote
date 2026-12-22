# v0.6.1 Lane 2 · startup-smooth

基线与契约：`docs/PLAN-2026-12-22-startup-search-smoothness.md` 的 Lane 2。
工作树：`runenote-wt-v061-startup`（branch `feat/v061-startup-smooth`）。

## 问题

wow 实测 v0.6.0 启动有迟滞感。首帧之后，UI 线程还在同步做这些事：

1. 读取 + 解析 + 校验 vault-cache 快照（8k 篇是一段大 JSON）。
2. `install_scanned_vault`：同步写 `config.json`、同步跑 git 子进程
   （`is_git_repo` / `last_commit_short` / `missing_git_identity`）、同步读完整
   link-cache 并组装链接图。
3. 打开上次的笔记。
4. 后台重扫完成后，在 UI 线程重新构建 8k 快照（含签名哈希）并序列化写盘，
   diff 为空时也一样。

## 改动

### 启动时间线日志

GUI shell 路径统一写 `runenote.log`：

```
startup: vault open requested (N ms)
startup: first frame (N ms)
startup: cache load N ms (注数)
startup: install N ms (注数)
startup: open last-note N ms
startup: link preload N ms (warm|miss|discarded)
startup: git state N ms (repo=…)
startup: config write N ms
startup: rescan merge N ms (…, snapshot N ms)
startup: snapshot store N ms (注数, background)
```

`N ms` 是从 shell 建立起的累计毫秒；headless 渲染与同步 setup 路径不写。

### 移出 / 延后 UI 线程

- **缓存读取**：`begin_vault_load_deferred` + `vault_cache::spawn_load`，读取/解析/
  校验在 worker；`poll_vault_cache_load` 安装，命中才起后台重扫，未命中或损坏才
  走原来的分帧扫描（vault 仍是唯一真源，回退逻辑不变）。
- **链接图预载**：`start_link_preload` 在 worker 里做 mtime 刷新 + 读缓存 + 组装，
  `poll_link_preload` 只在 generation / root / signature 都对得上时安装；切换
  vault、刷新或签名变化一律丢弃。
- **git 状态**：`start_git_refresh` / `poll_git_refresh`，子进程不再卡安装。
- **config 写盘**：安装时只 arm（`config_save_at`），`poll_config_save` 在
  `CONFIG_SAVE_DELAY_SECS`（0.25s）后写一次；关窗仍立即落盘。
- **重扫快照**：`RescanOutcome` 直接带 worker 上算好的 `snapshot`（含签名）与
  `snapshot_ms`；UI 线程只做 diff 与合并，写盘交给 `vault_cache::spawn_save`，
  `poll_vault_cache_save` 收尾并记录耗时。diff 为空时不再重序列化大 JSON。
- vault 切换时丢弃 cache load / link preload / git probe / config 延迟写；已排队的
  快照写继续（按旧 vault 的 root 写它自己的派生缓存，不会串库）。

派生缓存仍只在 `app_dir`，不写 vault、不参与同步。

## 基准（debug 构建，本机）

- `vault-cache 8k`：快照 JSON 671,481 字节；**encode 75.5 ms / decode 36.3 ms**
  （原来分别在重扫后与启动时占用 UI 线程，现在分别在后台上写 / 后台上读）。
- `spawn_save`：120 篇快照排队 **174 µs** 返回，写盘在 worker。
- 2k 热启动读缓存 18.4 ms（冷扫 25.8 ms，验收上限 200 ms）。

## 验证

- `cargo check --bin runenote --tests`：0 warnings。
- 全量测试：**1114 passed / 10 ignored**。
- 新增测试：延迟缓存读取与安装、损坏缓存延迟回退、延迟链接预载可用、切换
  vault 丢弃旧预载、安装不内联写 config、重扫快照后台写、后台 load/save 等价性、
  8k 序列化基准。
