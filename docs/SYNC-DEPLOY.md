# 生产同步部署 Runbook（RuneNote Hub）

> 生产同步：NAS `fnos-02` 上的 `runenote-hub` 作为单 Hub，omarchy / mac / P16 三端通过
> 内网 mesh 地址 `10.126.126.9:8787` 与其同步。所有配置与数据留在内网，不经过云端。
>
> 本文是部署与运维文档；**第 8 节记录了 2026-12-20 的实际落机实施与验证结果**，其余章节为操作手册/示例，实际命令以配套脚本 `--help` 为准。
> 不提交任何真实 token；不 commit/push。

---

## 1. 拓扑与已知事实

### 1.1 生产 Hub（NAS fnos-02）

| 项 | 值 |
|---|---|
| 主机 | `fnos-02` (`10.126.126.9`) |
| 监听 | `10.126.126.9:8787`（仅内网 mesh 绑定，不暴露公网） |
| 二进制 | `/vol2/1000/runenote-hub/bin/runenote`（待发布 lane 交付版本） |
| Hub 数据目录 | `/vol2/1000/runenote-hub/hub`（`<data>/hub`） |
| Token 文件 | `/vol2/1000/runenote-hub/hub.token`，权限 `0600`，服务端启动时通过 `--token-file` 读入 |
| 服务 | 用户 systemd `runenote-hub.service`（`systemctl --user`，`Linger=yes`） |
| 健康检查 | `curl http://10.126.126.9:8787/health`（开放，无需 token） |

**与测试 Hub 区分**：测试 Hub 仍在 `/vol2/1000/runenote-sync-test`（监听 `10.126.126.9:8790`），用于回归与冲突回归测试，**生产部署、备份、客户端配置均不得指向测试 Hub**。

### 1.2 备份

| 项 | 值 |
|---|---|
| 备份目录 | `/vol2/1000/runenote-hub-backups` |
| 触发 | 每日 03:20（系统定时器/cron，由 NAS 侧自行调度） |
| 保留 | 最近 14 份，超期自动清理 |
| 脚本 | `scripts/deploy/hub-backup.sh`（`install-timer` 子命令安装每日定时器） |
| 异地备份 | `scripts/deploy/hub-offsite.sh`：最新备份上传 R2 `notes-backup/runenote-hub/` 并 sha256 回读比对（第 9.1 节） |
| 恢复演练 | `scripts/deploy/hub-restore-drill.sh`：最新备份恢复到临时目录、全文件 sha256 对比、临时端口 /health 验证（第 9.2 节） |

### 1.3 三端客户端位置

| 平台 | 应用目录 (`app_dir`) | `config.json` 路径 | Vault 约定 / 实测位置 |
|---|---|---|---|
| omarchy (Linux) | `~/.config/runenote` | `~/.config/runenote/config.json` | `~/Documents/RuneVault` |
| macOS | `~/Library/Application Support/RuneNote` | `~/Library/Application Support/RuneNote/config.json` | 默认 `~/Documents/RuneVault`；实测已迁到 `~/RuneVault`（避开 launchd TCC 对 Documents 的阻塞） |
| P16 (Windows) | `%APPDATA%\RuneNote` | `%APPDATA%\RuneNote\config.json` | `Documents\RuneVault`（已有） |

---

## 2. 部署 / 升级 Hub（NAS）

### 2.1 实际接口（`scripts/deploy/hub-nas.sh`）

子命令与参数以 `scripts/deploy/hub-nas.sh --help` 为准；支持 `install`（别名 `upgrade`）/`status`，默认 dry-run，只有 `--apply` 才写文件、生成 token、写 systemd user unit 并重启服务。

```bash
# 安装 / 升级生产 Hub 二进制（示例，参数名以 --help 为准）
scripts/deploy/hub-nas.sh install --binary /path/to/runenote-<version> --apply
```

实际行为：
- 将给定 `--binary` 部署到 `/vol2/1000/runenote-hub/bin/runenote`，已有二进制备份为 `runenote.bak-YYYYMMDD-HHMMSS`；
- token 文件 `hub.token` 不存在时用 `openssl rand -hex 32` 生成并 `chmod 600`，存在则复用，全程不打印 token；
- 写 `~/.config/systemd/user/runenote-hub.service`（`ExecStart=<data>/bin/runenote serve --bind <bind>:<port> --data <data>/hub --token-file <data>/hub.token`），`daemon-reload` + `enable` + `restart`，轮询 `/health`；
- 仅在 `--apply` 时真正写入，缺省 dry-run；不杀无关进程、不改 OpenSSH、不碰用户数据。

### 2.2 手工可替代步骤（若 deploy 脚本尚不可用）

1. 将新版本二进制上传到 NAS `/vol2/1000/runenote-hub/bin/runenote-<version>`，并 `chmod +x`；
2. 将旧 `/vol2/1000/runenote-hub/bin/runenote` 备份为 `runenote.bak-YYYYMMDD-HHMMSS`，新二进制复制为 `bin/runenote`（`ExecStart` 直接指向它）；
3. 重启 Hub 服务：`systemctl --user daemon-reload && systemctl --user restart runenote-hub.service`；
4. 验证：`curl -s http://10.126.126.9:8787/health` 应返回 `200 {"ok":true,...}`，且 `seq` 与之前一致、服务版本字段已更新。

### 2.3 健康检查

```bash
curl -fsS http://10.126.126.9:8787/health | python3 -m json.tool
```

预期返回示例（值仅作示意）：
```json
{"ok":true,"seq":189,"notes":187,"service":"runenote-hub","version":"0.3.0"}
```

`seq` 为当前最高序列号，`notes` 为存活笔记数（墓碑不计）。用于反代/定时器健康探活。

---

## 3. 三端客户端配置

### 3.1 配置文件位置与修改前备份

修改 `config.json` **前**，先把现有配置备份到同平台 `scratch/` 目录，带时间戳：

```bash
# omarchy / Linux
cp ~/.config/runenote/config.json ~/.config/runenote/scratch/config.json.$(date +%Y%m%d-%H%M%S).bak

# macOS
cp ~/Library/Application\ Support/RuneNote/config.json ~/Library/Application\ Support/RuneNote/scratch/config.json.$(date +%Y%m%d-%H%M%S).bak

# P16 / Windows (PowerShell)
Copy-Item "$env:APPDATA\RuneNote\config.json" "$env:APPDATA\RuneNote\scratch\config.json.$(Get-Date -Format 'yyyyMMdd-HHmmss').bak"
```

若 `scratch/` 不存在则先 `mkdir -p` / `New-Item -ItemType Directory`。备份文件不上传、不入仓库。

### 3.2 JSON 字段

每端 `config.json` 的 `sync` 段应写为：

```json
{
  "vault_path": "<该端 Vault 绝对路径>",
  "sync": {
    "enabled": true,
    "hub_url": "http://10.126.126.9:8787",
    "hub_token": "<从 NAS 读取，见下>",
    "interval_minutes": 5,
    "hub_delete": false
  }
}
```

以上是 `sync` 对象内的真实键名（`interval_minutes`，不要把 `sync.` 前缀写进 JSON）。

- `vault_path`：omarchy 为 `~/Documents/RuneVault`，P16 为 `C:\Users\xiebing\Documents\RuneVault`，mac 实测已迁到 `~/RuneVault`（原因见第 8 节 TCC）；
- `sync.enabled`：`true`，开启 Hub 模式；
- `sync.hub_url`：`http://10.126.126.9:8787`，生产 Hub 地址；
- `sync.hub_token`：**从 NAS `/vol2/1000/runenote-hub/hub.token` 读取**，不写入 Git 仓库、不贴进任何日志或对话；
- `interval_minutes`（位于 `sync` 对象内）：`5`，自动同步间隔（分钟）；
- `sync.hub_delete`：`false`，保守默认，删除不跨端传播。

### 3.3 Token 获取（不写真实 token，不入仓库）

```bash
# 在有权限访问 NAS 的机器上，只读取用于本地配置，不打印到日志/对话
TOKEN="$(cat /vol2/1000/runenote-hub/hub.token)"
# 将 $TOKEN 填入该端 config.json 的 sync.hub_token，再设 0600 保护配置文件本身
chmod 0600 <该端 config.json 路径>
```

---

## 4. 落机安装 / 自启（三端）

### 4.1 Linux（omarchy）

```bash
scripts/install/linux.sh --apply --autostart
```

写入：
- 桌面条目 `~/.local/share/applications/runenote.desktop`（Exec 指向 `<app_dir>/bin/current`）；
- systemd 用户单元 `~/.config/systemd/user/runenote-sync.service` 与 `.timer`（`runenote sync` 定时执行）。

随后由用户执行：

```bash
systemctl --user daemon-reload
systemctl --user enable --now runenote-sync.timer
```

### 4.2 macOS

```bash
scripts/install/macos.sh --apply --autostart --sync-timer
```

> `scripts/install/macos.sh` 已包含 `--sync-timer`（写 `com.runenote.sync` LaunchAgent）；脚本只写 plist，不自动 `launchctl load`。注意 mac 若 vault 在 `~/Documents`，launchd 上下文可能被 TCC 阻塞，见第 8 节。

写入 `~/Applications/RuneNote.app` 与 LaunchAgent；随后由用户执行：

```bash
launchctl bootstrap gui/$(id -u) ~/Library/LaunchAgents/com.runenote.autostart.plist
# 或：launchctl load ~/Library/LaunchAgents/com.runenote.autostart.plist
```

### 4.3 P16（Windows）

```powershell
scripts/install/windows.ps1 -Apply -Autostart
```

写入桌面/开始菜单快捷方式、启动器 cmd，并注册登录时启动的计划任务 `RuneNoteAutostart`（VBS 启动器，无黑窗）。

---

## 5. 验收

在三端分别执行（`runenote sync` CLI 需 0.3.1+，见 `docs/PLAN-v0.3.1-daily-2026-12-19.md`）：

```bash
runenote sync --json
```

预期：
- 各端输出 JSON 含 `uploaded/downloaded/skipped/conflicts/errors` 等计数；
- Hub `/health` 的 `seq` 随变更单调递增（可前后两次 `curl` 对比）；
- 一端新建或编辑 `.md` 后，其他端下一轮同步能拉到相同内容；
- 冲突：两端同时改同一文件时，Hub 保留先推的版本（赢家），本地保留自己的版本并生成 `<stem>.conflict-YYYYMMDD-HHMMSS.md`，**Hub 不存 conflict 副本**；
- 运行 secret scan（或 grep 配置目录），确认 `config.json`、`hub.token` 及任何日志中未出现明文 token，且仓库中无 hub token。

### 5.1 逐条验收清单

- [ ] `curl http://10.126.126.9:8787/health` 返回 `200` 且 `ok:true`
- [ ] 三端 `config.json` 的 `sync.hub_url` 均为 `http://10.126.126.9:8787`
- [ ] 三端 `sync.hub_delete` 为 `false`
- [ ] 三端 `runenote sync --json` 可执行，`errors` 为 0
- [ ] 单端新增 `.md`，其余端 `sync` 后文件数与内容一致
- [ ] 同一文件同时编辑，产生 `.conflict-*.md` 于本地，Hub 无 conflict 文件
- [ ] 秘密扫描：配置与日志中无外泄 token；仓库 `git status` 无 token 文件

---

## 6. 回滚

1. 配置回滚：把 `scratch/` 里带时间戳的 `config.json.*.bak` 覆盖回该端 `config.json`；
2. Hub 二进制回滚：把 `/vol2/1000/runenote-hub/bin/current` 指回旧版本，或把旧二进制恢复为服务 `ExecStart` 目标，再 `systemctl --user restart runenote-hub.service`；
3. Hub 服务停止（如需）：`systemctl --user disable --now runenote-hub.service`；
4. **保留测试 Hub** `/vol2/1000/runenote-sync-test`（8790），不因此动；
5. **不删除用户数据**：不删 `<app_dir>` 下 vault、不删 Hub `<data>/hub`、`history/`、`state.json`，不删备份目录。

---

## 7. 安全与限制

- Hub 仅绑定内网 mesh 地址 `10.126.126.9`，不对公网暴露；对公网暴露时需前置反代 + TLS；
- Token 文件权限 `0600`，服务端启动用 `--token-file`，避免出现在 `ps` / shell 历史；
- **仓库不存 token**：`hub.token` 与各端 `config.json` 中的 `hub_token` 不得提交到 Git；
- 无云端测试配置：不使用 hk Hub、R2、GitHub 发布产物以外的云服务；
- AI 对话仍只在本地，Hub 只管笔记同步；
- `hub_delete` 保守默认 `false`，删除不跨端传播；
- 本文不写真实 token，不声称已执行/已验证未做的步骤；
- 仅改动 `docs/SYNC-DEPLOY.md` 与 `docs/serve-hub.md` 末尾指向本文，不 commit/push。

### 7.1 软链接（symlink）扫描规则

本地扫描（`src/sync.rs::walk_syncable`，S3 与 Hub 共用）与 vault 扫描（`src/vault.rs`，#85）使用同一套规则：

- **根目录先 canonicalize**：所有判断都基于解析后的真实路径 `root_canon`。
- **外部链接跳过**：软链接解析后不在 vault 根内（目录或文件）一律不跟随、不读取，避免软链接/bench 目录把 vault 外内容同步出去。
- **坏链跳过**：`canonicalize` 失败（目标不存在、权限不足等）直接跳过。
- **内部链接跟随**：解析后仍在根内的目录按目录递归；`.md` 文件或 `assets/**` 白名单文件按现有同步规则处理（8 MiB 上限、隐藏/构建目录忽略不变）。相对路径取**链接路径**（如 `alias.md`、`alias/a.md`），因此 `sync.ignore` 仍按将要上传的 rel path 匹配。
- **去重防环**：已进入的 canonical 目录只扫一次（visited 集合）。同一真实目录经普通路径与内部链接各出现一次时只扫一次；指向自身、父级或成环的链接不会无限递归。

---



## 9. 自动化运维脚本（2026-12-20 新增）

本节描述 L5 `backup-ops-automation` 新增的两条运维脚本。本 lane **只写脚本并做本地 dry-run/参数/伪 wrangler 测试；不真实写 R2、不在 NAS/omarchy 上装定时器、不改线上数据**。真实落机（在 fnos-02 装定时器、首次上传 R2）由主线另行安排并记入 EdgeEver 台账。

### 9.1 hub-offsite.sh：Hub 备份异地到 R2

位置：`scripts/deploy/hub-offsite.sh`（在 omarchy 上运行）。

从 fnos-02 取最新 `/vol2/1000/runenote-hub-backups/runenote-hub-*.tar.gz`，scp 到本地临时目录，`tar -tzf` 校验；用 wrangler 上传到 R2 已有 bucket `notes-backup` 前缀 `runenote-hub/`；上传后 `wrangler r2 object get` 回读并用 sha256 与本地比对，一致才算成功。

用法：

```
hub-offsite.sh [--ssh-host HOST] [--backup-dir DIR] [--latest-file FILE]
               [--bucket BUCKET] [--prefix PREFIX] [--keep-local N]
               [--wrangler CMD] [--cf-env FILE] [--temp-dir DIR] [--apply]
hub-offsite.sh install-timer [--time HH:MM] [--workdir DIR] [--apply]
```

默认 dry-run：只打印计划并找出最新文件，不 scp、不上传、不写定时器；`--apply` 才真正传输。

CF 凭据仅从 `~/.config/alma/secrets/cf-ops.env` 读取（`set -a` 进环境），**不写入仓库、不打印日志**；wrangler 需已登录（`wrangler whoami` 可用）。

前提：
- omarchy 能 `ssh fnos-02`（BatchMode，只读列目录与 scp 拷回，不改动 NAS）；
- `~/.config/alma/secrets/cf-ops.env` 存在并含 `CLOUDFLARE_API_TOKEN`；
- `wrangler` 已安装并 authenticated。

`install-timer`（`--apply` 才写）：在 `~/.config/systemd/user/` 写
`runenote-hub-offsite.service` 与 `.timer`，
`OnCalendar=*-*-* 03:40:00`，`Persistent=true`，
`ExecStart` 指向脚本 `--apply`（带上同等的 --bucket/--prefix 等参数），
`WorkingDirectory` 为脚本所在目录（可 `--workdir` 改写）；随后
`systemctl --user daemon-reload && systemctl --user enable --now runenote-hub-offsite.timer`。

回退：上传失败则非零退出并保留临时目录用于诊断；已上传对象可用
`wrangler r2 object delete notes-backup/runenote-hub/<name>` 回退；定时器可用
`systemctl --user disable --now runenote-hub-offsite.timer` 停用。

`--latest-file` 为测试/离线用：指定已下载到本地的归档，跳过 ssh/scp。

### 9.2 hub-restore-drill.sh：Hub 恢复演练

位置：`scripts/deploy/hub-restore-drill.sh`（在 fnos-02 上运行，或从 omarchy 经 ssh 执行，`--host fnos-02` 为默认）。

取最新备份（`--archive PATH` 指定，或备份目录下最新），用 `hub-backup.sh restore` 到
`/vol2/1000/runenote-restore-drill-<timestamp>/hub`，与线上
`/vol2/1000/runenote-hub/hub` 逐文件 sha256 对比；完全一致后用 prod binary
`runenote serve --bind 127.0.0.1:<临时端口> --data <restored> --token-file <临时token>`
起临时 Hub（只绑 127.0.0.1，**不碰线上 8787/数据**），`curl /health` 检查
notes/seq/version 并与线上 `/health` 输出对比；最后杀掉临时进程并删除临时目录。

用法：

```
hub-restore-drill.sh [--host HOST|--local] [--archive PATH] [--backup-dir DIR]
                     [--data LIVE_DIR] [--binary PATH] [--port N] [--token-file PATH]
                     [--live-url URL] [--hub-backup-script PATH] [--drill-dir DIR]
                     [--keep] [--apply]
```

默认 dry-run：只打印计划，不创建目录，不改动线上数据；`--apply` 才执行演练。

失败时非零退出并**保留临时目录用于诊断**；`--keep` 在成功后也保留目录。

前提：fnos-02 上 `hub-backup.sh` 可用（同目录、PATH 或
`/vol2/1000/runenote-hub/bin/hub-backup.sh`）；经 ssh 执行时 omarchy 需能 `ssh fnos-02`；
临时端口默认 18787，避开线上 8787。

验证边界（本 lane）：只写脚本，并在本地做干跑/参数/伪 wrangler/伪 prod-binary 测试；
不真实连 R2，不修改 NAS timer / R2 bucket，不改动 omarchy 定时器。

---

## 10. Hub 干净镜像重建 + LAN/手机入口（2026-12-22）

脚本：`scripts/deploy/hub-rebuild.py`（默认 dry-run）、集成测试 `scripts/deploy/test_hub_rebuild.py`。
计划与完整记录：`docs/PLAN-v22-hub-mirror-2026-12-22.md`。

### 10.1 为什么需要重建

Hub 只信任 `<data>/.runenote/state.json` + `journal.log`；把笔记直接拷进数据目录不会生成索引
（两者都恢复不了且目录里有笔记时，`serve` 会报错退出）。所以干净镜像必须用全新空 Hub + 逐篇
`PUT /api/note` 灌入。

### 10.2 用法

```bash
# dry-run：扫描源、校验路径、打印计划（默认）
python3 scripts/deploy/hub-rebuild.py

# 生产执行（在 NAS 上，默认路径 /vol2/1000/runenote-hub）
python3 scripts/deploy/hub-rebuild.py --apply

# 回滚（脚本成功后会打印 rollback-<ts>.txt 与具体目录）
python3 scripts/deploy/hub-rebuild.py --rollback-from /vol2/1000/runenote-hub/hub-old-<ts> --apply
```

执行顺序：前置校验（源路径安全、篇数 == `--expect`，默认 8128）→ 备份线上数据到
`/vol2/1000/runenote-hub-backups/runenote-hub-<ts>-pre-rebuild.tar.gz`（0600，`tar -tzf` 校验 +
`.sha256` + `.meta.json`）→ 127.0.0.1:`<port+1>` 起临时 Hub 灌入并校验 `/health` → 停生产服务 →
旧目录改名 `hub-old-<ts>` → 新目录就位 → 需要时改 unit 的 `--bind`（unit 先备份）→ 启动 → 再校验。
失败会自动把旧目录换回并重启。`bin/`（`install-timer` 装的备份脚本）会被复制进新目录，不会被换掉。

### 10.3 2026-12-22 实际执行结果

- 源：`/vol2/1000/notes/Obsidian` **8128** 个 `.md`（86.1MiB，最大单篇 455KB），路径全部 Hub-safe。
- 旧 Hub：`notes:8033, seq:8044`（混合测试数据）。
- 备份：`runenote-hub-backups/runenote-hub-20261222-032833-pre-rebuild.tar.gz`（33.9MB，8965 entries，
  sha256 `e5c6b8a632629ff3459e4df5ba6fec36e3c4c1f1063e7d51b707054cd0660115`）。
- 新 Hub：`{"notes":8128,"ok":true,"seq":8128,"service":"runenote-hub","version":"0.5.0"}`；
  `state.json` 文件集合与源目录**精确相等**（0 missing / 0 extra）。
- 旧数据目录保留：`/vol2/1000/runenote-hub/hub-old-20261222-032833`。
- 入口：`runenote-hub.service` 改为 `--bind 0.0.0.0:8787`（unit 备份
  `~/.config/systemd/user/runenote-hub.service.bak-20261222-033121`）。实测 `10.126.126.9:8787` 与
  `192.168.1.16:8787` 均返回上面的 `/health`；`/api/notes` 无 token **401**、带 Bearer **200**。
- 回滚命令：`/vol2/1000/runenote-hub/rollback-20261222-033122.txt`（也见 §10.2）。
- 三端旧 `sync-state.json` 已改名备份为 `sync-state.json.bak-20261222-035318`（三端 `sync.enabled` 本来就是 false；
  改名是为了以后开同步时不会用旧游标漏笔记）。

### 10.4 手机 / 外网入口

- **LAN/手机可达**：`0.0.0.0:8787` 同时覆盖 mesh、家里 LAN、Tailscale；`/api/*` 要 Bearer token，`/health` 开放（只含篇数/seq/版本）。
- **Tailscale（推荐给 RuneNote 客户端同步）**：NAS `tailscaled` 已 active，地址 `100.120.8.71`（MagicDNS `fnos.tail07e83.ts.net`）；实测 `http://100.120.8.71:8787/health` 返回 0.5.1/8128。手机/电脑装 Tailscale 登录同一 tailnet 即可直接连，客户端填 Hub token；RuneNote 同步不需要额外改代码。
- **Cloudflare Tunnel + Access（浏览器 / 手机外网入口，2026-12-22 已配置）**：
  - DNS：`hub.565600.xyz` CNAME → `ed82f1d9-121a-437e-a8de-52ca23b8b0f9.cfargotunnel.com`（proxied；record id `6cce63057a13ae0038ed3bd4886b8bb7`）。
  - 隧道：复用 NAS 现有 tunnel `ed82f1d9-121a-437e-a8de-52ca23b8b0f9`；`~/.cloudflared/config.yml` 增加 `hub.565600.xyz → http://127.0.0.1:8787`（保留原 termix 路由；备份 `config.yml.bak-20261222`）；`cloudflared.service` 已 enable+active（4 条 quic 连接注册）。
  - Access：app「RuneNote Hub」`80889725-5b90-4c8d-ad94-8c9bbb1a276b`（domain `hub.565600.xyz`，session 24h，policy：Allow `solider245@gmail.com`）；未登录请求 302 到 `solider245.cloudflareaccess.com` 邮箱 OTP，登录后才会到 Hub。
  - 注意：RuneNote 同步客户端不会发 Cloudflare Access service token 头，所以**客户端同步继续走 Tailscale**；Cloudflare 入口给浏览器/手机/外部 HTTP 客户端用（Hub 是 API，没有网页 UI；`/health` 在 Access 登录后可见）。如需 RuneNote 客户端也走公网域名，需给同步 client 加 Access service token 头支持（后续可选）。
  - 回滚：`cloudflared.service disable --now` + 恢复 `~/.cloudflared/config.yml.bak-20261222`；删除 DNS `hub.565600.xyz` 与 Access app（ID 上列）。
- **限制**：RuneNote 没有手机 App，所以手机端目前只能是浏览器/HTTP 客户端；真正的手机客户端是后续工作。

### 10.5 备份 / 异地备份失败可见性

- 本地备份（NAS，每日 03:20）：`hub-backup.sh` 每次 `--apply` 都写
  `/vol2/1000/runenote-hub-backups/.hub-backup-status.json`（time/host/ok/archive/sha256/entries/error）；
  `hub-backup.sh status --out <dir>` 打印并以非零退出表示上次失败。
- 可选 Telegram 告警：`/vol2/1000/runenote-hub-backups/.alert.env`（0600）写
  `TELEGRAM_BOT_TOKEN=...`、`TELEGRAM_CHAT_ID=...`（或 `RUNENOTE_ALERT_TELEGRAM_TOKEN/CHAT` 环境变量）；
  token 不会出现在日志/输出里。未配置时失败只在状态文件和 journal 里。
- 异地备份（omarchy，每日 03:40，`runenote-hub-offsite.timer`）：用
  `systemctl --user status runenote-hub-offsite.service` / `journalctl --user -u runenote-hub-offsite` 看失败；
  该 unit 不在本 lane 改动范围内。

---

## 11. 测试构建通道（不走正式 Release）2026-12-22

用途：多端真机测试想要三平台二进制时，走 git/CI 出一个**测试包**，不 bump 版本、不打 tag、不发正式 Release、不写 R2、不动 `latest.json`。

工作流：`.github/workflows/test-build.yml`。构建矩阵和守卫与 `release.yml` 的 `build` job 一致（Linux x64 / macOS arm64 / Windows x64，含 Windows GUI subsystem 与 linux glibc ≤ 2.35 守卫），但**没有 `publish` job**：只上传 GitHub Actions artifact。

### 11.1 触发

- **推 `test-build` 分支**：任何推送到 GitHub 上 `test-build` 分支的 commit 都会触发（`push.branches: [test-build]`）。日常用法：在本地分支改完直接 `git push github HEAD:test-build`，不需要合并到 main。
- **手动**：GitHub → Actions → `test-build` → Run workflow（`workflow_dispatch`），可选择分支。
- 同一 ref 的旧 run 会被新 run 取消（`concurrency.cancel-in-progress`）。

### 11.2 等待

```bash
gh run list -w test-build.yml -L 5            # 找 run id / 状态
gh run watch <run-id>                        # 跟到结束
```

三端并行构建，正常几分钟；失败时 `gh run view <run-id> --log-failed` 看日志。

### 11.3 下载

artifact 名格式：`test-build-<platform>-<short-sha>`，例如 `test-build-linux-x64-88f70cb`。

仓库自带脚本（不存任何 token，复用 `gh` 登录）：

```bash
scripts/fetch-test-build.sh                  # 最新成功 run，三端全下
scripts/fetch-test-build.sh --platform linux-x64
scripts/fetch-test-build.sh --sha 88f70cb     # 按 commit 取
scripts/fetch-test-build.sh --run <run-id> --out /tmp/rn
scripts/fetch-test-build.sh --list           # 先看最近 run
```

手工等价命令：

```bash
gh run download <run-id> -n test-build-linux-x64-88f70cb -D out/linux
```

### 11.4 解压 / 运行

`gh run download` 会**自动解压** artifact zip 到目标目录；从网页 UI 下载的 zip 需要自己 `unzip`。每个 artifact 内含二进制 + `BUILD-INFO.txt`（platform / commit / ref / run_id / cargo_version / built_at）。

GitHub Actions 不保留可执行位（上传后变 644），Unix 端要补一下：

```bash
chmod +x out/linux/runenote
./out/linux/runenote --version
```

Windows 直接用 `runenote.exe`；macOS arm64 二进制在 Intel runner 上交叉编译，真机跑之前如遇 Gatekeeper 提示需手动放行（未签名）。

### 11.5 与正式 Release 的区别

| | 测试构建（test-build） | 正式 Release（release.yml） |
|---|---|---|
| 触发 | push `test-build` 分支 / 手动 | push `v*` tag / 手动 |
| 版本号 / tag | 不改、不打 | 改 `Cargo.toml` 并打 tag |
| GitHub Release | 不创建 | 创建/更新 |
| R2 / `latest.json` | 不写 | `sync_r2.sh` 同步 |
| 产物 | Actions artifact（原始二进制） | dist（含 `checksums.txt`、`latest.json`） |
| 更新器可见 | 否（客户端不会自动更新到它） | 是 |

### 11.6 保留期 / 清理

- artifact `retention-days: 14`，过期由 GitHub 自动清理；仓库默认 artifact 配额也适用。
- 手动提前清理：`gh api -X DELETE repos/<owner>/<repo>/actions/artifacts/<artifact-id>`（`gh api repos/<owner>/<repo>/actions/artifacts --jq '.artifacts[] | [.id,.name] | @tsv'` 查 id）。
- 不需要了可删远端分支：`git push github --delete test-build`（会停止后续 push 触发；已生成的 run/artifact 仍按保留期清理）。
- 测试包是临时物，不做长期归档；要留版本请走正式 Release。

---

## 相关文档

- `docs/serve-hub.md` — `runenote serve` 协议、API、客户端 Hub 模式、冲突策略（本文的技术基础）
- `docs/sync-nas-test-2026-12-19.md` — NAS 内网同步测试记录（8790 测试 Hub）
- `docs/INSTALL.md` — 三端安装脚本总览与 `scripts/install/` 行为
- `docs/PLAN-v0.3.1-daily-2026-12-19.md` — `runenote sync` CLI 与定时同步计划
- `scripts/deploy/hub-backup.sh` — Hub 备份/恢复/定时脚本
- `scripts/deploy/hub-nas.sh` — Hub 安装/升级/状态脚本
- `scripts/deploy/hub-offsite.sh` — Hub 备份异地到 R2（第 9.1 节）
- `scripts/deploy/hub-restore-drill.sh` — Hub 恢复演练（第 9.2 节）


---

## 8. 2026-12-20 实际落机实施记录（已执行 / 已验证）

> 日期为本地 UTC+8。所有 token 只在 SSH stdin/文件间传递，未写入仓库/文档/日志。

### 8.1 生产 Hub（fnos-02）

- 路径：`/vol2/1000/runenote-hub`（0700）；二进制 `/vol2/1000/runenote-hub/bin/runenote` 为 **官方 v0.3.1 linux-x64**（sha256 `9a9d44b05e7aa742989db948ea071af6d5d95f4dd77fe1b7a12738abbc8c3934`）；数据 `/vol2/1000/runenote-hub/hub`；token `/vol2/1000/runenote-hub/hub.token`（0600，`openssl rand -hex 32` 生成）；`Linger=yes`。
- 服务：systemd user `runenote-hub.service` active/enabled，绑定 `10.126.126.9:8787`（仅 mesh）。
- 健康：`{"notes":10,"ok":true,"seq":12,"service":"runenote-hub","version":"0.3.1"}`；无 token 访问 `/api/notes` 返回 `401`。
- 测试 Hub 保持独立：`/vol2/1000/runenote-sync-test`（`10.126.126.9:8790`），版本 0.3.0、`notes:187/seq:189`，未改动。
- 备份：`runenote-hub-backup.timer` 已 enable，下次 `03:20`；首次手工备份 `runenote-hub-20261220-013003.tar.gz`（空 Hub 4.2K），同步后复测 `runenote-hub-20261220-014039.tar.gz`（7.3K / 57 条目，tar -tzf 校验通过，含笔记与 `.runenote/state.json`、`.runenote/history/`）均位于 `/vol2/1000/runenote-hub-backups/`，保留 14 份策略生效。
- 部署脚本：`scripts/deploy/hub-nas.sh install --binary ... --version 0.3.1 --apply` 与 `scripts/deploy/hub-backup.sh install-timer --apply` 均实际执行成功。

### 8.2 三端客户端配置（已启用生产 Hub 同步）

| 平台 | app_dir | Vault（实测） | 配置备份（回滚） | 同步结果 |
|---|---|---|---|---|
| omarchy | `~/.config/runenote` | `~/Documents/RuneVault` | 配置原先不存在（无备份；新写 config） | 首轮 ↑2；拉取 4；跨端 Inbox 一致；timer service exit 0 |
| macOS | `~/Library/Application Support/RuneNote` | `~/RuneVault`（已从 `~/Documents/RuneVault` 迁出） | `.../config.json.bak-20261220-0132` | 同步 10 skipped / 0 conflicts，35ms，exit 0 |
| P16 (Windows) | `%APPDATA%\RuneNote` | `C:\Users\xiebing\Documents\RuneVault` | `%APPDATA%\RuneNote\config.json.bak-20261220-0132` | 收敛后连续两次 uploaded=0 downloaded=0 skipped=10 conflicts=0 seq=12 |

共同字段：`sync.enabled=true`、`hub_url=http://10.126.126.9:8787`、`hub_token=<NAS hub.token>`、`hub_delete=false`、`interval_minutes=5`；`config.json` 权限 0600（Windows 沿用用户 Profile ACL）。

跨端验证：omarchy 新建 `Inbox/2026-12-20.md` → 上传 Hub seq 9→10 → mac / P16 拉取；三端 sha256 均为 `b5f4625621c8dbd2e4cfae553eb57a8289433e4c43a8ec7140531235076ef998`。

冲突说明：P16 首轮合并时本地 `欢迎.md` / `使用说明.md` 与 Hub 版本不同，本地保留 4 个冲突副本（两轮首次合并各生成一组：`*.conflict-20261220-013114.md` 与 `*.conflict-20261220-013127.md`）；Hub 上无任何 `.conflict-*` 文件，后续同步稳定 0 冲突。

### 8.3 安装 / 自启落机

- **omarchy**：`scripts/install/linux.sh --apply --autostart` 生成 `~/.local/share/applications/runenote.desktop`（Exec 指向 `~/.config/runenote/bin/runenote-0.3.1`）与图标；`runenote-sync.timer` 已 `enable --now`（hourly，Persistent=true），手工 `start runenote-sync.service` 结果 `Result=success / ExecMainStatus=0`。桌面入口/定时器回滚：`systemctl --user disable --now runenote-sync.timer && rm -f ~/.config/systemd/user/runenote-sync.{service,timer} ~/.local/share/applications/runenote.desktop ~/.local/share/icons/hicolor/256x256/apps/runenote.png`。
- **macOS**：`scripts/install/macos.sh --apply --autostart --sync-timer` 生成 `~/Applications/RuneNote.app`（launcher `--version` = RuneNote 0.3.1）与 `~/Library/LaunchAgents/com.runenote.{autostart,sync}.plist`；两份 plist `plutil -lint OK` 且已 `launchctl bootstrap gui/501`。`com.runenote.autostart` 拉起 app（实测 pid 36454）；`com.runenote.sync` 手动 kickstart exit 0，日志 `同步结果（hub）: ↑0 ↓0 ~10 ⚠0 / vault: /Users/xiebing/RuneVault / 35ms`。
- **TCC 坑（macOS 实测）**：LaunchAgent 上下文访问 `~/Documents/RuneVault` 时 `runenote sync` 卡在 `opendir`（进程 S 状态、无网络）；同一命令 ssh 下 64ms，`--vault /tmp/...` 在 LaunchAgent 下也立即 exit 0 → 真因是 launchd 访问 Documents 被 TCC 阻塞。已将 mac vault 迁到 **`~/RuneVault`** 并更新 `vault_path`；迁移后 sync LaunchAgent 正常。未改动系统隐私权限。
- **P16（Windows）**：`scripts/install/windows.ps1 -Apply -Autostart` 生成 `bin\runenote-launcher.vbs`（UTF-16LE，读 `bin\current` 启动当前版本、无控制台），桌面与开始菜单 `RuneNote.lnk` 指向 `wscript.exe //B "<vbs>"`（图标持久化为 `%APPDATA%\RuneNote\icon.png`），计划任务 `RuneNoteAutostart`（AtLogOn，interactive）同样走 `wscript.exe //B`。`Start-ScheduledTask RuneNoteAutostart` 实测拉起 `runenote-0.3.1`（session 1，pid 30560），随后通过交互任务 `CloseMainWindow()` 正常退出，测试结束无 runenote 残留进程。
- **Windows PowerShell 5.1 坑**：`scripts/install/windows.ps1` 含中文，必须保存为 **UTF-8 with BOM**（仓库现已补 BOM；否则 PowerShell 5.1 按 ANSI 解析直接语法错误）；生成的 VBS 用 UTF-16LE（BOM `FFFE`）避免 WSH 中文转义破坏引号。`scripts/gui-smoke/p16-update-e2e.ps1` 同样已补 BOM。

### 8.4 注意事项 / 回滚

- 回滚单端同步：恢复各自 `config.json.bak-20261220-0132`（omarchy 原先无 config，可删除新建 config 并 disable timer），并重启 app/timer。
- 回滚生产 Hub：`systemctl --user disable --now runenote-hub.service`；旧二进制备份 `bin/runenote.bak-*` 目前尚无（首次安装），可重新装入旧发布版到 `bin/runenote`；不删 `/vol2/1000/runenote-hub/hub` 数据。
- 保留测试 Hub 与 `/vol2/1000/runenote-sync-test`；不混用 8790/8787 token。
- 临时安装/测试目录与脚本已清理（mac `/tmp/rn-install-mac` 等、P16 `Downloads\rn-install-win` / `rn-upd031*`、本地 `/tmp` 下载与 helper）；mac 发起的测试 fixture 清理使用了远程命令的后置步骤，若 `/tmp` 尚有 `rn-*` 残留可按需删除。


### 8.5 2026-12-20 04:1x 最终状态（v0.3.3 收口）

- **生产 Hub**：`runenote-hub.service` 现运行官方 **v0.3.3**（`/health` → `{"notes":15,"ok":true,"seq":24,"service":"runenote-hub","version":"0.3.3"}`）；升级备份：`bin/runenote.bak-20261220-032747`（0.3.1）、`bin/runenote.bak-20261220-041040`（0.3.2）；token 复用 0600 未变；测试 Hub 8790 仍未动。
- **三端**：omarchy/mac/P16 均升级到 **0.3.3**（`bin/current=0.3.3`，`previous` 分别为 0.3.2）；mac/P16 用新 E2E 脚本验证 `0.3.2→0.3.3` 更新 PASS；安装器已更新为动态读 `bin/current`（mac/Linux 启动器 + Linux sync service，均由 `scripts/install/*` 重新 apply）。
- **同步收敛**：三端 `runenote sync --json` 均 `ok=true / 0 upload / 0 download / 0 conflicts / seq=24`；附件 `assets/sync-check-20261220.png` 三端 sha256 `64c296a2b54ec5e3b5a8349f56247e9b63029625dbe5d487d6c3d8906ed72d16`，Hub 变更列表含该路径。
- **恢复演练**：从最新备份（当时 `runenote-hub-20261220-031021.tar.gz`，54 个文件）恢复到临时目录，逐文件 sha256 与线上一致，临时端口 8799 `/health` = `notes:14,seq:19`（当时值），未动线上 8787。
- **异地备份**：最新含图片附件备份 `runenote-hub-20261220-041319.tar.gz` 已上传 `notes-backup/runenote-hub/`，回读 sha256 `e9195dfa7a7cafb8accdd2085901e4857f1f41a81d14531d6e25f33e9e16fcc6` 一致；此前 `031021`（sha `d31d1df2…`）、`014039` 也在该前缀下。
- **真实剪贴板验证**：mac 隔离实例（官方 0.3.3）系统剪贴板 PNG 粘贴后只生成 1 个 `assets/pasted-20261220-041147.png`，笔记为完整 `![pasted image](assets/pasted-20261220-041147.png)`；预览截图 `out/gui/v0.3.3-paste-mac/01-preview.png`。早期 0.3.2 曾发现重复投递双文件 bug，已在 v0.3.3 修复（root 跳过编辑态 + 同图 6s 幂等）。
- **遗留**：P16 本地仍保留 4 个历史 `.conflict-*` 副本（Hub 无 conflict 文件）；未删除（遵循不擅自删用户数据）。


### 9.1 2026-12-20 自动化脚本实际验证

- `hub-offsite.sh --apply` 从 fnos-02 拉取 `runenote-hub-20261220-041319.tar.gz`，上传 `notes-backup/runenote-hub/` 并 `wrangler r2 object get --remote --file` 回读，sha256 `e9195dfa7a7cafb8accdd2085901e4857f1f41a81d14531d6e25f33e9e16fcc6` 一致。
- `hub-offsite.sh install-timer --apply` 已安装 `~/.config/systemd/user/runenote-hub-offsite.{service,timer}`（每日 03:40，Persistent=true），`systemctl --user list-timers` 可见下一次 2026-12-21 03:40。
- `hub-restore-drill.sh --host fnos-02 --apply` 恢复最新备份到临时目录，65 个文件 sha256 与线上逐一一致；临时端口 18787 `/health` = `notes:15, seq:24, version:0.3.3` 与线上一致；成功后临时目录/临时 Hub 已清理。
- 本批未真实写 R2 图片镜像（`assets-mirror.py` 仅 mock/dry-run 测试，34 单测通过）。


### 8.6 2026-12-20 05:0x 最终状态（v0.3.4 收口）

- 生产 Hub 现运行官方 **v0.3.4**（`/health` → `{"notes":15,"ok":true,"seq":24,"service":"runenote-hub","version":"0.3.4"}`）；二进制备份：`bin/runenote.bak-20261220-032747`（0.3.1）、`041040`（0.3.2）、`050408`（0.3.3）；token 复用 0600；测试 Hub 8790 未动。
- 三端均 **0.3.4**（`bin/current=0.3.4`，`previous=0.3.3`）；mac/P16 更新 E2E `0.3.3→0.3.4` PASS（`out/gui/v0.3.4-update-mac/`、`out/gui/v0.3.4-update-p16/`）；omarchy 动态 launcher/sync timer 成功；三端 sync 收敛 `seq=24 / 0 uploaded / 0 downloaded / 0 conflicts`。
- 自动异地备份：`hub-offsite.sh --apply` 实际拉取 `runenote-hub-20261220-050614.tar.gz`，上传 `notes-backup/runenote-hub/` 并回读 sha `e9195dfa7a7cafb8accdd2085901e4857f1f41a81d14531d6e25f33e9e16fcc6` 一致；`runenote-hub-offsite.timer` 每日本地 03:40 已 enable。
- 恢复演练：`hub-restore-drill.sh --host fnos-02 --apply` 实测恢复 `041319` 备份，65 个文件 sha256 与当时线上一致；临时端口 18787 `/health` notes15/seq24/version0.3.3 与线上一致；临时目录/进程已清。
- 其余：assets-mirror.py 只做 mock/dry-run 测试（34 通过），未真实写 R2；P16 真实剪贴板自动注入 blocked（见 GUI-TESTING §3.7）；P16 4 个历史 `.conflict-*` 本地副本保留未删。


### 8.7 2026-12-20 11:5x 最终状态（v0.3.5 收口）

- 生产 Hub 现运行官方 **v0.3.5**（`/health` → `{"notes":15,"ok":true,"seq":24,"service":"runenote-hub","version":"0.3.5"}`）；上一版二进制备份 `bin/runenote.bak-20261220-115635`（0.3.4）；数据目录新增 `.runenote/journal.log`（append-only journal，重启/快照重放；当前备份 66 个文件）。
- 三端均 **0.3.5**（`current=0.3.5` / `previous=0.3.4`）；mac/P16 `0.3.4→0.3.5` 更新 E2E PASS（`out/gui/v0.3.5-update-mac/`、`out/gui/v0.3.5-update-p16/`）；P16 正式 bin 官方 sha `9c377b11…`；omarchy dynamic launcher/sync service Result=success。
- 三端 sync 最终收敛：omarchy 0/0/11 skip、mac ↑0 ↓0 ~15、P16 0/0/15 skip、`seq=24 / conflicts=0`。
- 最新备份 `runenote-hub-20261220-115756.tar.gz` 经 `hub-offsite.sh --apply` 上传 `notes-backup/runenote-hub/`，回读 sha `b935e924a854b52abc4bb686bd8d6fdf2b3128cd3de8a663b74544096c5039c9` 一致；`runenote-hub-offsite.timer` 每日 03:40 保持 enabled。
- 恢复演练：`hub-restore-drill.sh --host fnos-02 --apply` 恢复该备份，**66 个文件** sha256 与线上逐一一致；临时端口 18787 `/health` = notes15 / seq24 / version0.3.5 与线上一致；临时目录/进程已清。
- 遗留：Linux GUI 点击更新 E2E 仍未重跑（手工 current + 动态 launcher 验证）；P16 真实剪贴板自动注入仍 blocked（§GUI-TESTING 3.7），建议人工按 Ctrl+V 确认；P16 4 个历史 `.conflict-*` 未删（新增 `runenote conflicts` 只读查看）。


### 8.8 2026-12-20 14:1x 最终状态（v0.3.7 收口）

- 生产 Hub 运行官方 **v0.3.7**（`/health` → `{"notes":17,"ok":true,"seq":28,"service":"runenote-hub","version":"0.3.7"}`），上一版备份 `bin/runenote.bak-20261220-140748`（0.3.4）。
- 三端均 **0.3.7**：omarchy current=0.3.7 / previous=0.3.5（sync service success）；mac current=0.3.7 / previous=0.3.5（sync ↑0 ↓0 ~17 seq28）；P16 current=0.3.7 / previous=0.3.6（sync 0/0/17 seq28 0 conflicts；官方 sha `2b4f2c9c…`）。
- 遗留：omarchy 本地缺 `templates/daily.md` 和 `空.md`（Hub 远端存在且 manifest files=17 记录过；sync 报 skipped15，未自动补回，待查/确认是否曾本地删除）；本次未擅自修改。
- 新备份 `runenote-hub-20261220-140922.tar.gz` 经 `hub-offsite.sh --apply` 上传 R2 回读 sha `3a0d31400af28a6ce47222633a2d6aff4021bb2fbb65210b37cde320fe4501c4` 一致；`runenote-hub-offsite.timer` 每日 03:40 保持。
- 本批未重跑更新点击 E2E；三端为直接换官方二进制 + 指 current/previous + sync/`--version` 验证（按用户「不想投太多精力」要求）。


### 8.9 2026-12-20 14:3x 补充：omarchy 缺文件说明 + P16 实际语料测试

- **omarchy 缺文件说明**：Hub 同步按 `since=hub_seq` 增量拉取；`templates/daily.md`、`空.md` 的 manifest 记录（17 个）与远端都在，但 cursor 已到 28，本地文件缺失不在 delta 中。既有设计 `hub_sync_keeps_deletions_local_by_default` 明确 **`hub_delete=false` 时本地删除保留在本地、不自动补回**，所以 sync `skipped15` 是预期行为，不是 sync bug（曾尝试改自动补回，被该既有测试拦下并已撤回）。
- **已手工从 Hub 原样补回 omarchy**（sha 与 manifest 一致：`templates/daily.md` 70B、`空.md` 0B）；随后 omarchy sync `skipped17 seq28`，三端文件数一致 17。
- **bench 配置 schema 修复**：`scripts/bench-real-vault.py` 旧 bench app config 缺 top-level 字段导致 RuneNote 反序列化失败回退默认（AI 显示 gpt-4o-mini/未配置 Key）；已改成完整 Config schema 并更新 omarchy/P16 的 bench app config（AI 指向本地网关免费模型）。
- **P16 实际数据只读测试（0.3.7 官方 exe）**：独立 bench app `C:\Users\xiebing\runenote-bench\app` 指向真实 `C:\Users\xiebing\notes`（8,315 md / quiet.md 库；未修改该目录、不动正式配置）。`check-note --all --json` 11.0s exit 0 ok=true；GUI 窗口 527ms 出现，等待后截图显示侧栏「扫描 8314 条 · 445ms」并列出真实目录（EdgeEver / Obsidian / Clippings 等），已关闭；证据 `out/gui/v0.3.7-real-p16/01-real-notes.png`。
- **说明**：P16 日常笔记在 `C:\Users\xiebing\notes`（quiet.md/Syncthing），RuneNote 默认 vault 是 `C:\Users\xiebing\Documents\RuneVault`（18 篇 + 冲突副本）；两者独立，没有搬移/覆盖用户笔记。


### 8.10 2026-12-20 15:1x 最终状态（v0.3.8 收口）

- 生产 Hub 运行 **v0.3.8**（`/health` → `{"notes":17,"ok":true,"seq":28,"service":"runenote-hub","version":"0.3.8"}`），上一版备份 `bin/runenote.bak-20261220-151438`（0.3.7）。
- 三端均 **0.3.8**：omarchy current=0.3.8 / previous=0.3.7（sync service success seq28 skipped17）；mac current=0.3.8 / previous=0.3.7（↑0 ↓0 ~17）；P16 current=0.3.8 / previous=0.3.7（官方 sha `874808da…`，sync 0/0/17 seq28）。
- P16 启动实测：launcher VBS → `runenote-0.3.8.exe`，无 `git.exe` / `tasklist.exe` spawn（非 git vault 早退；stale lock 清理后无 tasklist）；无新可见 console 窗口。
- v0.3.8 新功能：多 Vault 切换（`recent_vaults` 列表、侧栏标题/设置按钮/命令面板/⌘⇧O、系统文件夹选择器、弹窗切 Vault，失败保留旧状态）。
- 遗留：v0.3.7 更新点击 E2E 仍按「直接换官方二进制 + 指针 + sync/--version 验证」处理，未跑点击 E2E；P16 bench 配置保留 `C:\Users\xiebing\runenote-bench\app` 指向真实 `notes`。


### 8.11 2026-12-20 16:0x 最终状态（v0.3.9 收口）

- 生产 Hub 运行 **v0.3.9**（`/health` → `{"notes":17,"ok":true,"seq":28,"service":"runenote-hub","version":"0.3.9"}`），上一版备份 `bin/runenote.bak-20261220-160237`（0.3.8）。
- 三端均 **0.3.9**：omarchy current=0.3.9 / previous=0.3.8（sync service success seq28 skipped17）；mac current=0.3.9 / previous=0.3.8；P16 current=0.3.9 / previous=0.3.8（官方 sha `497a410b…`，sync 0/0/17 seq28）。
- v0.3.9 修复：Rune 启用 `native-file-dialog`，P16 实测「打开其他 Vault…」原生文件夹选择器弹出（bench app 日志 `vault picker: 请求系统文件夹选择器`，无失败）；日志 `app_dir/runenote.log` 记录错误类 toast、vault picker 请求/选中/取消/失败、Vault 切换（redact 后写入），设置→关于显示日志路径+打开按钮；应用数据目录 `C:\Users\xiebing\AppData\Roaming\RuneNote`。
- 遗留：更新点击 E2E 仍按官方二进制直换 + 指针 + sync/--version 验证（没跑点击 E2E）；P16 正式 app 若仍开着旧实例，关掉重开才是 0.3.9。


### 8.12 2026-12-20 18:3x 状态（v0.3.10 AI 主线）

- Hub 运行 **0.3.10**（`/health` notes8033 seq8044 version0.3.10；数据未动，上一版二进制 `bin/runenote.bak-20261220-182955`）。
- 三端均 **0.3.10**（current 0.3.10 / previous 0.3.9）：vault 均为各自 `notes/Obsidian` 镜像；RuneNote Hub 自动同步停写（sync.enabled=false、hub 字段空）；AI 统一本地网关免费 `gemini-2.5-flash-lite`（P16 局域网 base 192.168.1.214:3435 + 局部 caller key；三端真实库冒烟 1.1–2.6s 非空，见 `docs/AI-REAL-SMOKE-2026-12-20.md`）。
- P16 v0.3.10 重启 pid 10516，扫描 8126 篇 655ms；正式 app 保持打开。
- 本批代码：AI 对话 vault 级 `.runenote/ai-chats.json`（跨端同步，旧 app_dir 启动迁移）；AI「查笔记」P0 只读检索（top-k 6/600 字/4000 预算、引用可点、来源列表、命中0不调AI、只读不写笔记）。


### 8.13 2026-12-20 23:3x 状态（v0.4.0 AI 三槽位 + 布局）

- Hub **0.4.0**（`/health` notes8033 seq8044 version0.4.0；数据未动，上一版二进制 `bin/runenote.bak-20261220-232946`）。
- 三端 **0.4.0**（current 0.4.0 / previous 0.3.10）：vault 仍各自 `notes/Obsidian`；Hub 自动同步停写；AI 配置新增 embedding `gemini-embedding-2` + vision `gemini-2.5-flash-lite`（base_url/key 继承顶层 chat；P16 用 LAN caller key），备份 `config.json.bak-20261220-v040-ai-roles`；三端 `ai-config --check` exit 0。
- 新功能：AI 三槽位（1 地址或 3 地址/key）、双确认（发送前卡 + 应用前 diff）、自动链接（出链/反链/未提及/相关）、embedding 本地派生索引、vision 显式看图、三套布局（workbench/reading/studio + layouts.json 自定义）、默认预览、虚拟视图 v1（`.runenote/views.json`）。
- P16 重启 0.4.0 pid 32660，扫描 8127 篇 649ms（P16 侧有 2 个今日新笔记，omarchy/mac 尚 8126，Syncthing 待同步；非本版写入）。


### 8.14 2026-12-21 00:1x 状态（v0.4.1 补丁）

- Hub **0.4.1**（旧二进制 `bin/runenote.bak-20261221-001203`；health notes8033 seq8044 version0.4.1；数据未动）。
- 三端 **0.4.1**（previous 0.3.10）：新增设置页「建立/重建相关笔记索引」入口与虚拟视图新增表单；配置仍为 v0.4.0 落好的三槽位（chat/embedding/vision，base/key 继承；备份 `.bak-20261220-v040-ai-roles`）；三端 `ai-config --check` exit 0。
- P16 0.4.1 pid 15908，扫描 8127 篇 1044ms；omarchy/mac 仍 8126 篇（P16 有 2 个今日新笔记，Syncthing 待同步）。


### 8.15 2026-12-21 01:3x 状态（v0.4.2 性能修复）

- 修复 8k 篇库「链接」页签首次/刷新卡顿：链接图后台线程构建（`request_links_build`/`poll_link_build`），旧 `vault::backlinks` 同步全库重算停用；Aho-Corasick + 轻量哈希（release 8126 篇/90MB：建图 8.9s→4.3s，读盘 4.5s 移后台；UI 不阻塞）。
- Hub **0.4.2**（旧二进制 `runenote.bak-20261221-013748`；health notes8033/seq8044/version0.4.2，数据未动）。
- 三端 **0.4.2**（previous 0.3.10；AI 三槽位配置保留）；P16 pid 24484，扫描 8128 篇 445ms。


### 8.16 2026-12-21 17:1x 状态（v0.4.3 Agent 工具/MCP + 性能收口）

- 发布：tag `v0.4.3`（`ef42854`）；Release run `50763828695` success；assets sha Linux `c4253cadcbc356d4c37b5b978b0be3983f89b2bfda05c4c286b5f3e3881fe81e` / mac `cf8d5cb8b0019ab7f498836b4d6cdc9d67e5bd68cd6ac962794c7dd300a5e82a` / Windows `12488be183d9f8deda18850bd2a45dcb6e53f930be87966e468cf8e5b336631d`；`check_release_assets.sh 0.4.3` 全过；R2 `runenote-release` 5 对象同步，`latest.json` 回读 sha `f67b1d5750ef0d5d4db938d6cfa01f2bb9367c5a69063f1ee7e756b41a111e13` 一致。
- Hub **0.4.3**（旧二进制 `bin/runenote.bak-20261221-171205`；health notes8033/seq8044/version0.4.3，数据未动）。
- 三端 **0.4.3**（current=0.4.3 / previous=0.4.2；官方 sha 与 `--version` 通过；AI 三槽位配置保留；未强杀运行中的 GUI，下次启动即新版本）。
- 新 exe 在 `wow` 冒烟全 PASS（`SUMMARY|fail=0`）：`--version`、`check-note`、`layout`、`mcp-observe`（8 tools / write denied）、`mcp-allow-all`（write ok）。
- 代码内容：Agent 工具 + `mcp-serve` v1（8 工具、默认 observe、base_sha 乐观锁、原子写 0600、脱敏审计、256KiB/8MiB 限额）；性能第二轮与遗留收口（侧栏树/语义缓存/AI 长回复/find/preview key 等，995 passed / 8 ignored，acceptance 247 秒）。

### 8.17 2026-12-21 23:5x 状态（v0.5.0 日常顺手）

- 发布：tag `v0.5.0`（`a525699`，commit `1f5d20e`）；Release run `50833785907` success；assets sha Linux `7bf0e84949065358438fb783b9eb58110b44322b60b921b8105302c1883d34d1` / mac `d972cd94ecb30bfaae614eb63064121f61b82d29c37e90e4c7c26b64aba9228c` / Windows `b200bdadd021f241fe3cc4f39cea1e35c7a2af0e6853b413a5fbf23acdde2309`；`check_release_assets.sh 0.5.0` 全过；R2 `runenote-release` 5 对象同步，`latest.json` 回读 sha `74b0b0480e8150562cdfa94436eb4ab798c852b15829c8f5b5ecb2d2489e99ca` 一致。
- Hub **0.5.0**（旧二进制 `/vol2/1000/runenote-hub/bin/runenote.bak-20261221-234842`；health notes8033/seq8044/version0.5.0，数据未动）。
- omarchy / macmini / P16 / wow 均 **0.5.0**（current=0.5.0 / previous=0.4.3；官方 sha 与 `--version` 通过；配置/图标保留；未强杀运行中的 GUI，下次启动即新版本；wow 应用也同步更新）。
- 新 exe 在 `wow` 冒烟 5/5 PASS（`SUMMARY|fail=0`）：`version` 0.5.0（376ms）、`check-note`（165ms，files=3）、`layout`（49ms）、`mcp-observe`（160ms，8 tools / write denied）、`mcp-allow-all`（52ms，write ok）。
- 验证：1035 passed / 8 ignored；check 0 warnings；acceptance 绿（364 秒，含冷编译；热态 323 秒）；guardrails OK。
- 代码内容：v0.5.0 六项（侧栏降噪、长标题/标签溢出、设置中心/直达、首次引导/AI 接管、打开新笔记首帧性能、图标修复）+ 多笔记 P1。


### 8.18 2026-12-22 05:1x 状态（v0.5.1 单页引导/AI 接入 + Hub 干净镜像 + 夜间六 lane）

- Hub 数据（03:28 重建）：8033 混合数据 → **8128 篇精确镜像**（来源 `/vol2/1000/notes/Obsidian`；备份 `runenote-hub-20261222-032833-pre-rebuild.tar.gz`；旧目录 `hub-old-20261222-032833`；回滚文件 `/vol2/1000/runenote-hub/rollback-20261222-033122.txt`）；服务绑 `0.0.0.0:8787`；三端旧 sync-state 改名为 `sync-state.json.bak-20261222-035318`；`hub-backup.sh status` 最近一次 ok（03:53，9060 条目，sha `47a394de…`）。
- 发布：tag `v0.5.1`（`94283aa`，commit `7ceb100`）；Release run `50896220920` success；assets sha Linux `ad623e847de22b1d14ef74daa5f4fa6b9268f571026d55709bd302527cbae95e` / mac `63693a7fbada1ca45f85e447a6ce63c16e56ac9cf85bfe5bcd74ff108a6e6788` / Windows `e833b69309b9d1603d7277db29e04ea8001d30b3d4be8232fea40f5eae9458e1`；`check_release_assets.sh 0.5.1` 全过；R2 `runenote-release` 5 对象同步，`latest.json` 回读 sha `07ce5c6d5f53975a3f266e5d1a79ede79b5ff3805e69e5873ea8d5242c360e0e` 一致。
- Hub **0.5.1**（旧二进制 `/vol2/1000/runenote-hub/bin/runenote.bak-20261222-051612`；health notes8128/seq8128/version0.5.1，bind 0.0.0.0:8787）。
- omarchy / macmini / P16 / wow 均 **0.5.1**（current=0.5.1 / previous=0.5.0；官方 sha 与 `--version` 通过；配置/图标保留；未强杀 GUI）。
- wow 新 exe 冒烟 5/5 PASS（`SUMMARY|fail=0`）：version / check-note / layout / mcp-observe / mcp-allow-all。
- 夜间六 lane：vault-index 修复、sync-status 失败可见性/告警、hub-mirror 干净镜像、ai-leftovers 节流/OR 回退、embed-cli、views-ui；全量 **1070 passed / 8 ignored**；acceptance 全绿（495 秒）。

### 8.19 2026-12-22 16:3x 状态（v0.6.0 性能 100x）

- 发布：tag `v0.6.0`（commit `96ac538`）；Release run `51008675703` success；assets sha Linux `557ea60402e720b6fe1425ae522a99076856754537ee3a6d35cac2f71b514349` / mac `08776d07eab89eb0c7d6016fdca128dbc3e31f1cf4640c376e4b7e3742b02e24` / Windows `095ab982cad7909cc81e43de8205495eac05d45553b15831482429f80ecff42a`；`check_release_assets.sh 0.6.0` 全过；R2 `runenote-release` 5 对象同步，`latest.json` 回读 sha `6cb21b62219931d54be6fbfb3eda91221a45422c9bb1292e0609dcbec03fd09d` 一致。
- 验证：1105 passed / 10 ignored；check 0 warnings；acceptance 全绿（357 秒）；guardrails OK。
- 未做：Hub 与 omarchy/macmini/P16/wow 落机、三端更新 E2E（等用户真机实测后再做）。

### 8.20 2026-12-22 19:5x 状态（v0.6.1 搜索与启动丝滑）

- 发布：tag `v0.6.1`（commit `e408d45`）；Release run `51047797496` success；assets sha Linux `13bb859ef6907cc5db2935fc72a3decd8caddf9f06cd9b27adb35dbba4482160` / mac `31837d43785d807d1307a57f6c0dc50afc43494aaee0831ca5005c158e4bdd1b` / Windows `ba6256a3199ac59819b29e380adb40a56abaec3fe28fe2e9b2d8867d964cf833`；`check_release_assets.sh 0.6.1` 全过；R2 `runenote-release` 5 对象同步，`latest.json` 回读 sha `0fcc240eeec31db5c60e298c7e2d98f13a21e783fe327e5e0b6c036abed8a733` 一致。
- 验证：1131 passed / 11 ignored；check 0 warnings；acceptance 全绿（465 秒，热态）；guardrails OK。
- 代码内容：搜索后台 worker + 短词优化 + 侧栏 30 条、搜索索引后台预热、启动缓存/预载/快照写盘后台化、AI 对话/views 后台读取安装。
- 未做：Hub 与 omarchy/macmini/P16/wow 落机、三端更新 E2E（留给主线后续安排）。
