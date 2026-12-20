# `runenote serve` — 同步中心（Hub）协议与用法

`runenote serve` 是同一个二进制里的**无窗口**子命令：一个单 token、单用户的同步中心（HTTP + SSE），
客户端在设置里填 `sync.hub_url` / `sync.hub_token` 后走 Hub 模式，S3 逻辑完全保留、互不影响。

```bash
runenote serve --bind 127.0.0.1:8787 --data /srv/runenote-hub --token "$RUNENOTE_HUB_TOKEN"
runenote serve --help
```

| 参数 | 默认 | 说明 |
|---|---|---|
| `--bind <addr>` | `127.0.0.1:8787` | 监听地址（对公网暴露请放反代 + TLS） |
| `--data <dir>` | `$RUNENOTE_HUB_DATA` 或 `<app_dir>/hub` | 数据目录（notes + `.runenote/state.json` + `history/`） |
| `--token <token>` | 必填，或 env `RUNENOTE_HUB_TOKEN` | `/api/*` 与 `/events` 的 Bearer token（缺失直接退出码 2） |
| `--token-file <path>` | — | 从文件读取 Bearer token（首尾空白会被修剪），让 token 不出现在 `ps`/shell 历史记录里 |
| `-h, --help` | — | 打印帮助并退出 |

**`--token` 与 `--token-file` 互斥**：同时传入会报错并退出码 2；二者均缺失时才回退到环境变量 `RUNENOTE_HUB_TOKEN`，最终仍缺失则服务端拒绝启动（退出码 2）。生产部署建议用 `--token-file` 把 token 放在只 root 可读的文件里，避免出现在进程列表与 shell 历史中。

## 存储布局

```
<data>/<rel>.md                     普通 Markdown 文件（vault 内相对路径）
<data>/assets/<rel>                 图片附件（png/jpg/jpeg/gif/webp，≤ 8 MiB，二进制原样）
<data>/.runenote/state.json         状态快照：{ seq, files: { path: {seq,mtime,deleted,sha256,size} } }
<data>/.runenote/journal.log         每个 PUT/DELETE 追加一行并 flush；重启/快照时重放折叠
<data>/.runenote/history/<seq>/<rel>  该 seq 写入的快照（DELETE 存被删前的最后内容，可回滚）
<data>/.runenote/history/<seq>/event.json  {seq, path, deleted, mtime}
```

`.md` 与 `assets/**` 附件共用同一套 seq/state/history：附件写入同样原子落盘、推进 seq、保留历史快照。

- `seq` 单调递增，只有 `PUT` / `DELETE` 会推进；`DELETE` 已经墓碑化或不存在的路径是幂等 no-op（不推进 seq）。
- `state.json` 原子写（同目录临时文件 + rename）；每次 PUT/DELETE 先追加并 flush `journal.log` 再返回，重启时重放 journal；每 256 条/正常关闭折叠为快照。已确认写入的 seq 与墓碑在进程崩溃/重启后不丢。
- 历史快照只保留最近 200 个 seq 目录（`HISTORY_KEEP`），更旧的自动清理。
- 只有通过 API 写入的文件才会被追踪；直接丢进数据目录的文件不会出现在 `/api/notes` 里。

## 鉴权

- `GET /health` 开放（用于探活 / 反代健康检查）。
- `/api/*` 与 `/events` 必须带 `Authorization: Bearer <token>`；缺失或错误 → `401 {"error":"unauthorized"}`。

### 日志脱敏

鉴权失败时，服务端只返回 `401` 固定错误体，**响应体与服务端日志均不回显所提交的 token 值**，避免 token 写入访问日志或错误输出。客户端侧 token 只用于构造 `Authorization: Bearer <header>`，也不写入日志文件（`app_dir/runenote.log` 仅脱敏后的运行信息）。排查时请按 issue 模板要求，先把日志/配置片段里的 `api_key`、`bot_token`、`secret_key`、`access_key` 与 hub token  redact 掉再贴出来。

## HTTP API

| 方法 & 路径 | 说明 |
|---|---|
| `GET /health` | 开放，`200 {ok:true, seq, notes, service:"runenote-hub", version}`；`seq` 为当前最高序列号，`notes` 为存活文件数（墓碑不计），可用于反代健康检查 |
| `GET /api/notes?since=<seq>` | `200 {seq, changes:[{seq, path, deleted, mtime, content?}]}`，只返回 `seq > since` 的路径当前状态，按 seq 升序；**默认只含 `.md`**，带 `include_assets=1` 才同时返回 `assets/**` 图片附件 |
| `GET /api/note?path=<urlencoded>` | `200` 原始正文：`.md` 为 `text/markdown; charset=utf-8`，附件为对应图片类型（`image/png`、`image/jpeg`、`image/gif`、`image/webp`）且字节原样；不存在 `404` |
| `PUT /api/note?path=<urlencoded>` | 请求体即文件内容（**≤ 8 MiB**）→ 原子写文件、`seq+1`、写历史 → `{seq, path, sha256, size}`；`.md` 必须是 UTF-8，附件允许任意二进制；超过 8 MiB 返回 `413 {"error":"body too large"}`，且不改动任何状态 |
| `DELETE /api/note?path=<urlencoded>` | 删文件 + 墓碑、`seq+1` → `{seq, path, deleted:true}`；幂等时返回当前 seq（笔记与附件相同） |
| `GET /events?since=<seq>` | `text/event-stream`，首帧带 `retry: 3000`（断线后 3s 重连），对 `since` 之后的每个变更发一条 `event: change` + `data: {JSON 同 changes 元素}`；之后每 15s 一行 `: keepalive`，单连接最长 60s / 2000 条事件后关闭，客户端按 `since=<最后收到的 seq>` 重连（默认只含 `.md`，可加 `include_assets=1`） |

**content 内联**：`/api/notes` 的每条非删除 Markdown 变更都内联 `content`（正文），所以客户端每轮只需一次
`GET /api/notes` 就能应用笔记差异；`GET /api/note?path=` 只是给工具/调试用的单独取正文入口，两者内容一致。
**附件变更不内联 `content`**（二进制无法安全放进 JSON 字符串）：`content` 为 `null`，客户端用
`GET /api/note?path=` 取原始字节。删除墓碑同样没有 `content`。

### 路径规则

只接受 vault 内的相对路径，其余一律 `400 {"error":"bad path"}`：

- 允许：任意位置的 `.md` 笔记；以及 `assets/**` 下的图片附件，后缀仅限
  `png` / `jpg` / `jpeg` / `gif` / `webp`（大小写不敏感）。
- 拒绝：空路径、空白、绝对路径（`/...`）、任何 `..` 或 `.` 分量、以 `.` 开头的分量
  （`.obsidian/`、`.trash/`、`.runenote/`、`.hidden.md`、`assets/.hidden/x.png`）、反斜杠与
  `NUL` 字节、空分量（`assets//x.png`）、`assets/` 目录本身、非白名单后缀
  （`assets/x.svg`、`assets/x.txt`）、不在 `assets/` 下的图片（根目录或其它目录的 `pic.png`），
  以及 `*.conflict-*` 冲突副本（冲突副本永不进 Hub，避免多端互踩）。
- 大小：单个文件 ≤ 8 MiB（PUT 请求体上限；超过返回 `413`，不落盘不推进 seq）。
- 编码：`path` 用 `%20` 表示空格、`%2F` 表示 `/`（**不**用 `+`）；服务端只解 `%XX`，`+` 保持字面量。

## 客户端：Hub 模式

`config.json` 的 `sync` 段新增三个字段（设置 → 同步 里有对应输入框）：

```json
{
  "sync": {
    "enabled": true,
    "hub_url": "http://127.0.0.1:8787",
    "hub_token": "…",
    "hub_delete": false
  }
}
```

- `hub_url` 非空 → **Hub 模式**，S3 的 `endpoint/bucket/access_key/secret_key` 全部忽略（S3 逻辑未改动）。
  `hub_token` 可用 env `RUNENOTE_HUB_TOKEN` 覆盖（客户端与服务端共用这个变量名）。
- 未填 `hub_url` → 仍然是原来的 S3 模式，行为一字不变。

### 一轮同步做什么（`hub::sync_hub_vault`）

1. `GET /api/notes?since=<manifest.hub_seq>&include_assets=1` 拉增量并应用（新客户端固定带
   `include_assets=1`；旧 Hub 会忽略这个多余参数，继续只返回 `.md`）：
   - 远端新增 → 原子写本地（`downloaded`）。
   - 本地 sha 与远端一致 → 跳过（`skipped`）。
   - 本地自上次同步没动过（manifest 里记录的 sha 仍等于本地） → 用远端覆盖（`downloaded`）。
   - 本地也改了 → **冲突**：本地文件保持不动，远端内容写成 `<stem>.conflict-<stamp>.<原扩展名>`（`conflicts`），不推送。
   - 远端删除：`hub_delete` 关（默认）→ 保守跳过，本地文件保留；开 → 删本地文件。
   - 附件变更的 `content` 为空：先 `GET /api/note?path=` 取原始字节，再走上面的新增/覆盖/冲突规则。
2. 推送本地新增/修改（sha 与 manifest 不一致，且不在本轮远端增量里）→ `PUT`（`uploaded`）。
3. 本地删除：仅当 `hub_delete = true` 时 `DELETE`（`uploaded` 计数，文档如此约定）；默认只在本地生效。
4. 再做一次 `GET /api/notes?since=<上一步返回的 seq>`，应用刚才推送期间落地的所有变更
   （包含自己刚推的：sha 相同 → `skipped`；若别的客户端同时改了同一路径 → 生成冲突副本），
   然后把 `manifest.hub_seq` 设为这次响应里的 `seq`。

`manifest.hub_seq` / `files` / `last_sync` 都存在 `sync-state.json`（与 S3 模式同一个文件、同一份
`SyncManifest`，只是多了一个 `hub_seq` 字段），所以重启后按上次位置续传。

### 冲突策略（保守）

- 冲突永不自动丢失数据：远端版本落 `<stem>.conflict-YYYYMMDD-HHMMSS.<原扩展名>`，本地版本保持不动。
  笔记仍是 `.md`，附件保留原后缀（如 `assets/pic.conflict-20261220-101500.png`），副本仍是可预览的图片。
- 冲突副本 `syncable_rel()` 已排除，不会上传也不会再被拉回来。
- 下一轮同步时，如果 Hub 上那一路径没有再变，本地版本会被推上去（远端旧内容已经在冲突副本里保留）。
- 删除默认不传播（`hub_delete = false`）：本地删除不会删 Hub，Hub 删除也不会删本地；附件同理。

### 附件（图片）同步

- 范围：仅 vault 根目录 `assets/**` 下的 `png/jpg/jpeg/gif/webp`，单文件 ≤ 8 MiB；其它目录的
  `png` 以及 `svg` 等非白名单后缀不同步。`sync.ignore` 对附件同样生效（本地扫描与远端变更都过滤）。
- 线上格式：笔记正文内仍是标准相对 Markdown 图片引用，Hub 只存原始文件、不改写链接。
- 兼容：`GET /api/notes` 默认只返回 `.md`，老客户端看不到附件；新客户端带 `include_assets=1`，
  附件通过 `GET /api/note` 取原始字节。`PUT`/`GET`/`DELETE /api/note` 对附件与笔记共用同一套 seq、历史与墓碑。
- 计数：`SyncReport` / `runenote sync --json` 的 `uploaded` / `downloaded` / `skipped` 等字段仍是
  文件总数，附件每个文件算一项（不按字节或笔记数单独统计）。

### `SyncReport` 计数口径

`SyncReport` 字段没变，Hub 模式按如下口径复用：`uploaded` = 推上去的文件 + 推送的删除；
`downloaded` = 落地的远端新增/修改 + 应用的远端删除；`skipped` = 无变化（含自己刚推的回落）；
`conflicts` = 生成冲突副本的路径数；`errors` = HTTP/IO/非法路径等错误。

## 测试

`src/hub.rs` 的 `#[cfg(test)] mod tests` 全部在本机 `127.0.0.1:0` 临时端口 + 临时目录跑，
不连真网、不碰真实 vault：服务端 401/200、PUT/GET/DELETE 与 seq 递增、路径穿越拒绝、
`since` 增量、history 快照、SSE 事件、重启后状态不丢，以及客户端双 vault 往返
（新增/修改/删除/冲突）、`hub_seq` 持久化、`spawn_sync`/`spawn_test_connection` 的 Hub 分支。

附件相关的新增覆盖：`safe_hub_rel` 允许/拒绝矩阵（`assets/**` 白名单、隐藏目录、`..`、
反斜杠、冲突副本、非白名单后缀）；二进制附件 PUT/GET（Content-Type 与字节一致）/DELETE 与历史快照；
`GET /api/notes` 默认只回 `.md`、`include_assets=1` 才带附件且 `content` 为空；
双 vault 附件上传/下载、冲突副本保留原扩展名且不上传、`hub_delete` 默认保守；
附件同样受 `sync.ignore` 约束。`src/sync.rs` 的测试另用进程内 S3 mock 覆盖附件上传/下载、
非 `assets/` 图片排除与 ignore。

## 部署示例

### systemd 单机部署

```ini
# /etc/systemd/system/runenote-hub.service
[Unit]
Description=RuneNote sync hub
After=network.target

[Service]
Type=simple
User=runenote
Group=runenote
WorkingDirectory=/srv/runenote-hub
ExecStart=/usr/local/bin/runenote serve \
  --bind 127.0.0.1:8787 \
  --data /srv/runenote-hub/data \
  --token-file /etc/runenote-hub/token
Restart=on-failure
RestartSec=5
# token 文件只允许服务账号读，避免泄露到进程列表
ReadWritePaths=/srv/runenote-hub/data /etc/runenote-hub/token

[Install]
WantedBy=multi-user.target
```

```bash
# token 文件（示例，实际请用安全方式生成）：
install -m 0600 -o runenote -g runenote /dev/stdin /etc/runenote-hub/token <<'EOF'
<把这里换成足够长的随机字符串，不要提交到仓库>
EOF

sudo systemctl daemon-reload
sudo systemctl enable --now runenote-hub.service
sudo systemctl status runenote-hub.service
```

对公网暴露时请把 Hub 绑在 `127.0.0.1`，前置 Nginx/Caddy 做反代 + TLS，并在反代上做限速；`/health` 可直接用于反代健康检查（无需 token），其余接口走 Bearer 鉴权。

### curl 快速验证

```bash
TOKEN="$(cat /etc/runenote-hub/token)"
BASE="http://127.0.0.1:8787"

# 探活（无需 token）
curl -s "$BASE/health" | python3 -m json.tool

# 列出自 seq 0 以来的全部变更
curl -s -H "Authorization: Bearer $TOKEN" "$BASE/api/notes?since=0" | python3 -m json.tool

# 写入笔记（PUT，正文必须是 UTF-8，≤ 8 MiB；超限返回 413）
curl -s -X PUT -H "Authorization: Bearer $TOKEN" \
  -H "Content-Type: text/markdown; charset=utf-8" \
  --data-binary @"notes/hello.md" \
  "$BASE/api/note?path=notes%2Fhello.md" | python3 -m json.tool

# 取回笔记正文
curl -s -H "Authorization: Bearer $TOKEN" \
  "$BASE/api/note?path=notes%2Fhello.md"

# 上传 / 取回图片附件（二进制原样；仅 assets/** 白名单后缀，≤ 8 MiB）
curl -s -X PUT -H "Authorization: Bearer $TOKEN" \
  -H "Content-Type: image/png" \
  --data-binary @assets/pasted-20261220-101500.png \
  "$BASE/api/note?path=assets%2Fpasted-20261220-101500.png" | python3 -m json.tool
curl -s -H "Authorization: Bearer $TOKEN" -o /tmp/pasted.png \
  "$BASE/api/note?path=assets%2Fpasted-20261220-101500.png"

# 增量默认只含 .md；include_assets=1 才带附件变更
curl -s -H "Authorization: Bearer $TOKEN" \
  "$BASE/api/notes?since=0&include_assets=1" | python3 -m json.tool

# 删除笔记
curl -s -X DELETE -H "Authorization: Bearer $TOKEN" \
  "$BASE/api/note?path=notes%2Fhello.md" | python3 -m json.tool

# SSE 订阅变更（首帧带 retry: 3000，之后每 15s 一条 keepalive）
curl -N -H "Authorization: Bearer $TOKEN" "$BASE/events?since=0"
```

`path` 用 `%20` 表示空格、`%2F` 表示 `/`（**不用 `+`**）；服务端只解 `%XX`，`+` 保持字面量。

---

## 生产部署

Hub 的生产同步部署（NAS 拓扑、备份、三端配置、落机安装/自启、验收、回滚、安全与限制）见 `docs/SYNC-DEPLOY.md`。本文只负责 `runenote serve` 协议、HTTP API 与客户端 Hub 模式；部署细节以 `docs/SYNC-DEPLOY.md` 及 `scripts/deploy/hub-nas.sh --help`（另一 lane 交付）为准。
