# Lane C · Hub 干净镜像 + 手机/LAN 入口（2026-12-22）

Worktree `runenote-wt-v22-hub` / branch `feat/v22-hub-mirror`。不 commit、不推远端。

## 1. 目标与现状

**目标**：把生产 Hub 从「多年混合测试数据」换成 `/vol2/1000/notes/Obsidian` 的干净镜像（8128 篇 md），
提供 token 保护的手机/LAN 入口，全程可备份、可回滚、失败可见。

**动手前现状**（NAS `fnos-02`）：

| 项 | 值 |
|---|---|
| Hub 数据 | `/vol2/1000/runenote-hub/hub`，108M，`/health` = `notes:8033, seq:8044, version:0.5.0` |
| 服务 | 用户 systemd `runenote-hub.service`，`--bind 10.126.126.9:8787`（仅 mesh），token 文件 `hub.token`（0600） |
| 源 | `/vol2/1000/notes/Obsidian`，8128 个 `.md`，109M，最大单篇 455KB（< 8MiB 上限） |
| 备份 | `hub-backup.timer` 每日 03:20（NAS）写 `/vol2/1000/runenote-hub-backups`；异地备份 `hub-offsite.timer` 每日 03:40（omarchy）传 R2 |
| 三端 | `sync.enabled=false`（三端均未开自动同步）；旧 `sync-state.json` 仍在 |

## 2. 为什么不能直接拷文件

`src/hub.rs` 只信任 `.runenote/state.json` + `journal.log`：启动时先读快照再重放 journal，
如果两者都无法恢复而目录里还有笔记，会直接报错退出（避免把笔记变孤儿）。
所以「把 Obsidian 拷进 hub 目录」不会生成索引，必须通过 `PUT /api/note` 写入。
干净镜像 = 全新空 Hub + 逐篇 PUT（hub 对每篇原子写、记 seq、留 history）。

## 3. 交付物

| 文件 | 作用 |
|---|---|
| `scripts/deploy/hub-rebuild.py` | 备份 → 临时 Hub 灌入 → 校验 → 停服务 → 换目录 →（可选改 bind）→ 启动 → 再校验；默认 dry-run；`--rollback-from` 回滚 |
| `scripts/deploy/test_hub_rebuild.py` | 真二进制集成测试：dry-run 不改数据、apply 建干净镜像 + 备份 + 保留旧目录、rollback 复原、计数不符拒绝执行 |
| `scripts/deploy/hub-backup.sh` | 新增：每次 `--apply` 备份写 `OUT/.hub-backup-status.json`（time/ok/archive/sha256/entries/error）；失败可选 Telegram 告警；`status` 子命令；行为不变 |
| `docs/SYNC-DEPLOY.md` | 新增 §10：镜像重建、入口、备份状态与回滚 |
| `CHANGELOG.md` | v0.5.1 下加一行 |

## 4. 用法

```bash
# 只读预演（默认）：扫描源、检查路径安全性、打印计划，不改任何东西
python3 scripts/deploy/hub-rebuild.py

# 真正执行（NAS 上的默认路径）
python3 scripts/deploy/hub-rebuild.py --apply

# 改了端口/服务/期望篇数
python3 scripts/deploy/hub-rebuild.py --apply --expect 8128 --bind 0.0.0.0 --port 8787

# 回滚到某个旧目录（脚本成功时会打印 rollback-<ts>.txt 和具体目录）
python3 scripts/deploy/hub-rebuild.py --rollback-from /vol2/1000/runenote-hub/hub-old-20261222-031500 --apply
```

`--apply` 的硬性前置：
- 源目录存在；每篇路径都是 Hub 允许的相对路径（不是 `..`、不以 `.` 开头、不是 `.conflict-*`、≤1024 字节）；
- 篇数等于 `--expect`（默认 8128），否则拒绝执行（`--allow-count-mismatch` 可覆盖）；
- `bin/runenote` 可执行、`hub.token` 可读且非空（脚本从不打印 token）。

## 5. 安全设计

- **先备份**：`--apply` 第一件事是把线上数据目录快照后打成
  `runenote-hub-backups/runenote-hub-<ts>-pre-rebuild.tar.gz`（0600），校验 `tar -tzf`，
  写 `.sha256` 与 `.meta.json`（条目数/字节数）。备份失败 → 不换、不重启。
- **不碰的东西**：`hub.token`、`bin/runenote`、hub 数据目录以外的用户笔记。脚本只移动 `DATA` 目录本身。
- **旧目录保留**：换下来的是 `hub-old-<ts>`（不删；清理留给用户）。
- **操作脚本保留**：`bin/` 里放着 `install-timer` 装的 `hub-backup.sh`，脚本会在切换前把它复制进新目录（`--preserve bin`）。
- **并发锁**：`DATA_ROOT/.hub-rebuild.lock`，同时只允许一个重建。
- **失败自动回滚**：换目录之后任何一步失败 → 停服务、把新目录挪成 `hub.failed-<ts>`、旧目录挪回、恢复 unit 备份、重启；原始错误照常抛出。
- **可追溯**：`rebuild-<ts>/report.json`（健康值、备份 sha、preserved、错误）、`push.log`（逐篇 OK/FAIL 与 seq）、`rollback-<ts>.txt`（可直接复制的回滚命令）。

## 6. 入口：LAN / 手机 / 外网

- **LAN/手机入口（已实现）**：服务 bind 从 `10.126.126.9` 改成 `0.0.0.0:8787`，于是同一端口在
  mesh `10.126.126.9`、家里 LAN `192.168.1.16`、Tailscale `100.120.8.71` 都可连。
  `/api/*` 与 `/events` 仍然要求 `Authorization: Bearer <hub.token>`；`/health` 本来就开放（只有篇数/seq/版本）。
- **外网入口**：NAS 有 `cloudflared` 二进制但**没有配置任何 tunnel**（`/etc/cloudflared`、`~/.cloudflared` 都不存在，也没有进程），
  所以不做公网暴露。最安全可行的外网方式是现成的 **Tailscale**：手机装 Tailscale、加入同一 tailnet，
  就能访问 `http://100.120.8.71:8787`（私有 overlay，不暴露公网），再在客户端填 token。
  若要 Cloudflare 公网入口，额外步骤（未做，需用户确认）：建 tunnel → `cloudflared service install` →
  Cloudflare Access（Service Token/邮箱策略）保护域名 → 客户端带 Access 头 + Bearer。没有 Access 就直接暴露公网，不做。
- **手机端限制**：RuneNote 目前只有桌面端（macOS/Linux/Windows），没有手机 App。
  所以「手机入口」交付的是**网络可达 + token 鉴权**（手机浏览器可看 `/health`，能跑 HTTP 的脚本/客户端可读写）；
  真正的手机客户端是后续工作，不是这次部署能变出来的。

## 7. 备份/异地备份失败可见性

- 本地备份（NAS，03:20）：`hub-backup.sh` 现在每次都写 `/vol2/1000/runenote-hub-backups/.hub-backup-status.json`；
  `hub-backup.sh status` 一条命令看结果（失败退出码非 0）。配置 `OUT/.alert.env`（0600，`TELEGRAM_BOT_TOKEN`/`TELEGRAM_CHAT_ID`）
  后失败会发 Telegram（token 永不打印，dry-run 不发）。
- 异地备份（omarchy，03:40，`runenote-hub-offsite.timer`）：仍由 systemd 管理，
  `systemctl --user status runenote-hub-offsite.service` / `journalctl --user -u runenote-hub-offsite` 看失败；
  该 unit 不在本 lane 的文件所有权内，未改其脚本。

## 8. 回滚

成功时脚本打印 `rollback-<ts>.txt`，内容等价于：

```bash
systemctl --user stop runenote-hub.service
mv /vol2/1000/runenote-hub/hub /vol2/1000/runenote-hub/hub.failed-<ts>
mv /vol2/1000/runenote-hub/hub-old-<ts> /vol2/1000/runenote-hub/hub
# 如果改过 bind：cp -a <unit>.bak-<ts> ~/.config/systemd/user/runenote-hub.service
systemctl --user daemon-reload   # 只在恢复 unit 时需要
systemctl --user start runenote-hub.service
curl -s http://127.0.0.1:8787/health; echo
```

另外可用 `hub-backup.sh restore --archive <备份> --data /vol2/1000/runenote-hub/hub --apply` 从 tar 备份恢复。

## 9. 三端旧 sync-state

三端 `sync.enabled` 都是 false，但 `sync-state.json` 还留着旧游标（旧 Hub seq 8044）。
新 Hub 的 seq 从 0 重新累加，若以后直接开同步，旧游标会让客户端只拉增量、漏掉低 seq 的笔记。
所以重建后把三端的 `sync-state.json` 改名备份为 `sync-state.json.bak-<ts>`（不删除），
下次开启同步会从头对齐。位置：omarchy/mac `app_dir/sync-state.json`、P16 `%APPDATA%\RuneNote\sync-state.json`。

## 10. 验收与结果（2026-12-22 03:28-03:53）

生产执行（在 `fnos-02` 上 `python3 /vol2/1000/runenote-hub/tools/hub-rebuild.py --apply`）：

| 项 | 结果 |
|---|---|
| 灌入 | 8128/8128 成功，0 失败（`push.log` 逐篇 seq） |
| 备份 | `runenote-hub-backups/runenote-hub-20261222-032833-pre-rebuild.tar.gz`，33.9MB，8965 entries，sha256 `e5c6b8a632629ff3459e4df5ba6fec36e3c4c1f1063e7d51b707054cd0660115` |
| 新 Hub `/health` | `{"notes":8128,"ok":true,"seq":8128,"service":"runenote-hub","version":"0.5.0"}` |
| 集合校验 | `state.json` 的 8128 个路径与源目录**精确相等**（missing 0 / extra 0） |
| 旧目录 | `/vol2/1000/runenote-hub/hub-old-20261222-032833`（保留） |
| 绑定 | `0.0.0.0:8787`；`10.126.126.9` 与 `192.168.1.16` 都返回上面的 health |
| 鉴权 | `/api/notes` 无 token **401**，Bearer **200** |
| 回滚文件 | `/vol2/1000/runenote-hub/rollback-20261222-033122.txt` |
| 备份状态 | 新脚本已装到 `hub/bin/hub-backup.sh` 与 `hub-backup.sh`（旧版留 `.bak-20261222-035230`）；03:52 备份 `runenote-hub-20261222-035231.tar.gz`（sha256 `47a394de…`，9060 entries），`.hub-backup-status.json` ok=true，`status` 退出 0 |
| 三端游标 | `sync-state.json` → `sync-state.json.bak-20261222-035318`（omarchy/mac/P16） |

脚本测试：

- `test_hub_rebuild.py`（真 `runenote serve` 0.5.0 二进制）：4 项全过（dry-run 不改数据；apply 建 30 篇干净镜像 + 备份含旧标记 + 保留旧目录；rollback 复原；篇数不符拒绝执行且不动数据）。
- `hub-backup.sh`：成功写 ok 状态 + sha；失败写 fail 状态、退出 1、可选 Telegram 告警（用假 curl 验证调用；日志里没有 token）。
- `bash -n` / `shellcheck -S warning` / `py_compile` 均通过。

## 11. 遗留

- **Hub 二进制仍是 0.5.0**：按总计划，二进制升级等 lane C 数据重建完成后由主线做（本次只换数据 + bind）。
- **旧数据没有删**：`hub-old-20261222-032833`（108M）在确认无问题后由用户决定清理；备份目录同理保留 14 份轮转。
- **手机客户端不存在**：手机入口目前只是网络可达 + token；RuneNote 只有桌面端。
- **外网公网入口未开**：Tailscale 是现成安全路径；Cloudflare tunnel + Access 需要用户确认后再配。
- **异地备份告警**：`runenote-hub-offsite` 脚本/unit 不在本 lane 所有权内，只文档化查看方式（§10.5）。
- 本 lane 未 commit、未推远端。
