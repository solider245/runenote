# NAS 内网真实数据同步测试（2026-12-19）

> 目标：测试配置和数据全部在 NAS（不经过云）；三端用真实笔记副本验证 `runenote serve` Hub 全链路。

## 测试环境（NAS fnos-02，`10.126.126.9:8790`）

- 目录：`/vol2/1000/runenote-sync-test/`
  - `bin/runenote` = 官方 v0.3.0 linux-x64（sha256 `c8499b15a75dc6ff883e22221a481ed4dd6e039ecd26ea6e632dab8026628544`）
  - `hub/` = Hub 数据目录（187 篇存活笔记，seq 189）
  - `hub.token`（0600）、`configs/{omarchy,macmini,p16}.config.json`（0600，测试配置留在 NAS）
  - `vault-real/` = `~/notes` 真实笔记副本（`EdgeEver/` + `README.md`，188 篇 `.md`，2.7MB）
- 服务：用户 systemd `runenote-sync-test-hub.service`（`--bind 10.126.126.9:8790 --data .../hub --token-file .../hub.token`），`Linger=yes`，仅 mesh 监听。
- 三端：各自独立 `RUNENOTE_APP_DIR` + **空测试 vault**（放在 `/tmp`/用户临时目录，已清），不碰现有正式 app 配置/vault；配置从 NAS `configs/` 复制。
- Hub `/health`：`{"ok":true,"seq":189,"notes":187,"service":"runenote-hub","version":"0.3.0"}`

## 结果

| 步骤 | 结果 |
|---|---|
| omarchy 首推真实数据（188 篇） | **187/188 成功**；Hub seq 187、notes 187；sync-state files=187 |
| mac 空 vault 拉取 | **187 篇全部落地**；日志 `scan 0 notes` → `scan 187 notes in 1 ms` |
| P16 空 vault 拉取 | **187 篇全部落地**（交互计划任务、隔离 app 目录） |
| mac 修改真实 `README.md` 后同步 | Hub seq 188；P16 与 omarchy 都拉到 mac 的追加标记 |
| 同篇冲突：mac 与 P16 同时改 `EdgeEver/README.md` | mac 先推（seq 189）；P16 本地保留自己的 676B 版本，并生成 `EdgeEver/README.conflict-20261219-220519.md`（677B，含 mac 版本）；**Hub 仍为 mac 版本、没有 conflict 副本** |
| omarchy 拉取冲突后的 Hub 状态 | 拉到 mac 版本；本地无 conflict 副本；`hub_seq=189` |
| 未改动真实笔记完整性 | omarchy 剩下 185 篇非修改/非超长笔记 manifest 185 条且哈希唯一（sha256 计算通过）；三端文件数均 187 |

## 发现

1. **真实数据暴露 Hub 超长文件名 bug**：188 篇中 1 篇真实笔记文件名 83 个中文字符 / 241 字节（相对路径 263 字节），
   其余 187 篇成功同步；该篇未进入 Hub（sync-state 也不含）。怀疑 Hub 原子写临时名在完整 basename 后追加 `.tmp-*`，
   超过 Linux ext4 单文件名 255 字节上限（ENAMETOOLONG）。小文件名全部正常；`safe_hub_rel` 1024 限制与 syncable 清单均通过，
   需要下一批修复 Hub 原子写 temp 名称策略并加超长中文文件名回归测试（真实文件）。
2. **本地测试配置/真实数据副本不离开 NAS**：本次未使用 hk Hub、R2、GitHub 或 Cloudflare；GitHub 仅作为先前发布产物来源。
3. 三端临时测试目录已清理；NAS 测试 Hub/配置/真实数据副本保留；正式三端 app 配置未改。
