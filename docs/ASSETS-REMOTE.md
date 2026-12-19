# 图片与附件：本地真源 + 远程模式预留（R2/S3 镜像）

> 当前阶段（v0.3.4）：**核心仍不实现独立 R2 上传命令**；提供宿主机脚本 `scripts/deploy/assets-mirror.py`（Python 3 标准库）做 §2.A 的同路径镜像。Markdown 文档与 `vault/assets/` 普通文件是唯一真源；远端只做镜像或 publish/导出副本，**不原地改写源 vault**。关键契约见 `docs/PLAN-v0.3.2-stabilize-2026-12-20.md`。

## 1. 当前约定（已落地）

- 图片/附件目录：`<vault>/assets/`，普通文件，任意编辑器可直接读写。
- 文件名：`pasted-YYYYMMDD-HHMMSS.png`；冲突追加 `-2`、`-3`…；PNG 签名校验；单文件 **≤ 8 MiB**；原子写（先写短临时名，再 rename）。
- 笔记内引用：标准 Markdown `![alt](相对路径)`，相对当前笔记所在目录（vault 根目录 `assets/<file>`；子目录 `../assets/<file>`）；**不使用 `file://`、base64、私有协议**。
- 预览：只解析 vault 内本地相对图片（png/jpg/jpeg/gif/webp）；拒绝绝对路径、越界 `../`、http/file/data URL；找不到显示缺失符号；**不联网**。
- 附件同步（Hub/S3）：白名单仅 `assets/**` 下 png/jpg/jpeg/gif/webp、≤ 8 MiB；拒绝隐藏目录、`..`、`.conflict-*`、反斜杠、绝对路径；冲突副本不进远端；`hub_delete` 默认 `false`。
- Hub 旧客户端兼容：默认 `GET /api/notes` 只返回 `.md`；带 `include_assets=1` 才把附件列入变更。旧客户端不传该参数，行为不变（`docs/serve-hub.md`、`docs/SYNC-DEPLOY.md`）。

## 2. 两种未来模式

### A. 推荐：R2/S3 同路径镜像（不改 Markdown）

**原理**。vault `assets/` 是本地真源，镜像到对象存储的**同一相对路径**；Markdown 里的相对引用一字不改，客户端继续优先读本地；远端只在 publish/导出或跨端取件时下载。

**目标位置占位符**：`r2://<bucket>/<prefix>/assets/<相对路径>`（`<bucket>`、`<prefix>` 按实际替换；文档与脚本里**不写真实 bucket 名与访问 key**；R2 走兼容 S3 endpoint，示例用 `<R2_S3_ENDPOINT>` 占位）。

**可用工具**：仓库自带的 `scripts/deploy/assets-mirror.py`（见 §3，推荐；dry-run/push/pull/manifest 都有确定性语义），或 `rclone`、wrangler、任意标准 S3 客户端。凭证文件权限 `0600`，**不写入 vault、不进仓库**。

**推荐操作流程（确定性命令，AI 仅按此运行，不自主决策）**：

1. `dry-run`：先列出/预计划上传的对象，不写远端；
2. 上传：`assets/` 变更文件上传到 `r2://<bucket>/<prefix>/assets/...`，保持相对路径；
3. 校验：按 `sha256` + `size` 对比本地与远端对象；
4. 恢复：如校验失败或需回滚，按 manifest 反向拷回本地（远端不覆盖本地真源）；
5. manifest：只放在 `app_dir/plugin-data/`（`plugin-data/assets-mirror/manifest.json`），可随时重建，不随 vault 同步，**不作为数据真源**。

**核心不实现**：独立的 `runenote r2-upload` / `sync-assets` 命令；上传由用户在宿主机/脚本层完成（本仓库脚本或 rclone/wrangler/S3 客户端），RuneNote 内核只读镜像元数据/可选预留。

### B. 远程外链/托管：仅 publish/导出副本

- 图片可托管到远端并生成外链，**仅用于 publish/导出副本**（如 `edgeever-publish` 插件发布笔记时随带的附件）。
- **不原地改源 vault**：如果业务确实需要把 `vault/assets/` 的引用改写为远端外链，必须走**显式命令 + 备份 + 映射文件**（记录 `本地相对路径 → 远端 URL` 的双向映射，存 `app_dir/`，可撤销），且需用户显式确认。
- 默认行为：不改写源笔记的 Markdown 链接。

## 3. 镜像脚本 `scripts/deploy/assets-mirror.py`

Python 3.8+，**只用标准库**（`http.client` + 自写 SigV4，不依赖 boto3/rclone）。只做 §2.A 的“笨办法”镜像：不改 Markdown、不删除远端对象、不把任何元数据写进 vault。

### 3.1 用法

```bash
# 1) 先规划：只读远端（ListObjectsV2/HEAD/GET），绝不 PUT
python3 scripts/deploy/assets-mirror.py push --vault ~/notes --dry-run

# 2) 上传本地 assets 到 <prefix>/assets/...
python3 scripts/deploy/assets-mirror.py push --vault ~/notes

# 3) 校验：再跑一次 dry-run，期望 push=0（全部 skip）
python3 scripts/deploy/assets-mirror.py push --vault ~/notes --dry-run

# 4) 在另一台机器恢复（只补缺失；本地已有不同内容默认保留）
python3 scripts/deploy/assets-mirror.py pull --vault ~/notes --dry-run
python3 scripts/deploy/assets-mirror.py pull --vault ~/notes

# 显式覆盖本地不同内容（谨慎：本地是真源）
python3 scripts/deploy/assets-mirror.py pull --vault ~/notes --force
```

参数：

| 参数 | 含义 |
|---|---|
| `push` / `pull` | 上传本地 assets / 下载远端 assets（必选其一） |
| `--vault DIR` | vault 根目录；默认 `RUNENOTE_VAULT`，其次 config `vault_path` |
| `--config PATH` | 配置文件；默认 `<app_dir>/config.json`（Linux `~/.config/runenote/config.json`） |
| `--endpoint URL` | S3/R2 endpoint，如 `https://<account>.r2.cloudflarestorage.com` |
| `--bucket NAME` | bucket |
| `--prefix PREFIX` | key 前缀；默认为 `sync.prefix`，规范化为恰好一个结尾 `/` |
| `--region REGION` | SigV4 region；默认 `sync.region` 或 `auto`（R2 用 `auto`） |
| `--access-key K` / `--secret-key S` | 凭证；建议放 config 或环境变量而不是 argv |
| `--dry-run` | 只规划：不 PUT、不写本地文件（允许只读的 list/HEAD/GET） |
| `--manifest PATH` | manifest 路径；默认 `<app_dir>/plugin-data/assets-mirror/manifest.json` |
| `--force` | 仅 `pull`：覆盖本地内容不同的同名文件 |
| `--timeout SECONDS` | HTTP 超时，默认 30 |

### 3.2 配置与凭证

读取 `config.json` 的 `sync.endpoint` / `sync.bucket` / `sync.prefix` / `sync.region` / `sync.access_key` / `sync.secret_key`（与 RuneNote 同步共用）。优先级：

```
命令行参数 > RUNENOTE_S3_* 环境变量 > config.json sync.* > 默认值
```

环境变量：`RUNENOTE_S3_ENDPOINT`、`RUNENOTE_S3_BUCKET`、`RUNENOTE_S3_PREFIX`、`RUNENOTE_S3_REGION`、`RUNENOTE_S3_ACCESS_KEY`、`RUNENOTE_S3_SECRET_KEY`；`RUNENOTE_VAULT` / `RUNENOTE_APP_DIR` 也按 RuneNote 的约定生效。

- endpoint 必须是 `http(s)://host[:port][/base]`，脚本用 **path-style**：`<endpoint>/<bucket>/<key>`。
- `--prefix` 传空字符串表示 bucket 根：对象就是 `assets/<rel>`，不会再重复一次 `assets`。`/runenote//` 这类写法会规范化为 `runenote/`。
- 脚本**从不打印** secret key（错误信息也只含 host/key/HTTP 状态）。
- 需要的权限：`s3:ListBucket`、`s3:GetObject`、`s3:PutObject`；**不需要** `s3:DeleteObject`。

### 3.3 行为

- **只处理** `<vault>/assets/**`：png/jpg/jpeg/gif/webp（大小写不敏感）、单文件 ≤ 8 MiB。拒绝隐藏目录/文件（`.` 开头分量）、`..`、`.`、空分量、反斜杠、NUL、`.conflict-*` 冲突副本；不跟随符号链接（目录或文件），不镜像非常规文件。
- **push**：本地 `assets/<rel>` → `<prefix>assets/<rel>`。远端对象缺失、大小不同、或内容 sha256 不能确认相同（manifest 命中或只读 GET 比对）时 PUT；否则 skip。**不删除**远端多余对象。
- **pull**：列出 `<prefix>assets/` 下对象，过滤同一白名单与 8 MiB 上限。本地缺失 → 下载；本地已存在：大小+sha256 相同 → skip，内容不同 → 报 `conflict` 并保留本地（默认不覆盖），`--force` 才覆盖。原子写（同目录临时文件 + rename），并拒绝写入越出 `vault/assets` 的路径（含符号链接逃逸）。**不删除**本地多余文件。
- **manifest** 只是可重建缓存（key → size/sha256/direction/mtime），用于免去重复 GET；损坏时警告并重建。`--manifest` 若指向 vault 内部会被拒绝，保证“不写 vault”。
- **summary**：每个对象一行 `push|pull|skip|conflict|fail`，最后一行
  `summary: scanned=N push=N skip=N pull=N conflict=N failed=N`（dry-run 会追加 `(dry-run)`）。
- **退出码**：`0` 表示没有失败（skip/conflict 不算失败）；`1` 表示配置/HTTP/IO 错误或任一对象操作失败。

### 3.4 dry-run 的确定性语义

| 情况 | 行为 |
|---|---|
| 有可用远端配置 | 与真实运行相同的**只读**判断（ListObjectsV2/HEAD/GET），输出 push/pull/skip/conflict 计划；不 PUT、不写本地 |
| 无 endpoint/bucket/凭证 | 只列本地 assets，逐项标 `skip` 并注明 `remote skipped`；退出 0 |
| endpoint 不可达（拒绝连接/DNS/超时） | 同上，stderr 提示 `listing local assets only`；退出 0 |
| 远端可达但返回 HTTP 错误（403/5xx 等） | 报错并退出 1（配置/权限问题不应被静默当作“跳过”） |

### 3.5 限制（刻意不做）

- 不传播删除（远端和本地都不会被删）；不做 multipart（单文件本来 ≤ 8 MiB）；不自动重试；只支持 path-style；不改写 Markdown 链接；不管理凭证/轮换。
- 不是 RuneNote 核心功能：没有 `runenote` 子命令，Hub/同步协议不变；这是宿主机运维脚本。
- 冲突策略是“本地优先”：pull 默认永不覆盖不同内容，需要 `--force` 显式决定。

### 3.6 测试

```bash
python3 scripts/deploy/test_assets_mirror.py
# 或从仓库根目录：
python3 -m unittest scripts.deploy.test_assets_mirror
```

34 个 unittest 用例：SigV4（含 AWS 官方 GET Object 测试向量）、URI/query 编码、prefix 规范化、白名单/隐藏/`..`/符号链接、超大文件、dry-run 零写、对本地 mock S3（`tests/mock_s3.py`）的 push/pull roundtrip、sha/size 跳过、同大小内容变化重传、pull 冲突与 `--force`、分页、HTTP 503 非 0 退出、secret 不外泄、manifest 位置约束。**不连接真实 R2/S3，不需要真实凭据。**

## 4. 三面红旗 / 回滚 / 限制

| 项 | 约定 |
|---|---|
| 单文件上限 | `assets/` 内单文件 **≤ 8 MiB**，超过则拒绝写入/上传（Hub PUT 同 8 MiB，超限返回 413，不改动任何状态；镜像脚本同样跳过） |
| 白名单后缀 | 仅 `png/jpg/jpeg/gif/webp`；其余后缀不进入同步白名单 |
| 路径安全 | 拒绝隐藏目录（`.` 开头分量）、`..`、绝对路径、反斜杠、NUL 字节、`.conflict-*` 冲突副本；镜像脚本另外不跟随符号链接 |
| 镜像方向 | push 只增/改，不删除远端；pull 只补缺失，默认不覆盖不同内容（`--force` 才覆盖），不删除本地 |
| 旧客户端兼容 | Hub `GET /api/notes` 默认只返 `.md`；附件需 `include_assets=1` 才列入，旧客户端不传即不受影响 |
| 回滚 | manifest 仅放 `app_dir/plugin-data/assets-mirror/` 且可重建；本地 `vault/assets/` 为真源，远端损坏可重新 push，误覆盖可用 `--force` 前的人工备份恢复；R2/S3 只做镜像、不改 Markdown 链接，镜像丢失不影响本地笔记 |
| 本批范围 | 核心不实现独立 R2 上传命令；脚本在 `scripts/deploy/`（§3）；不写真实凭据；凭证 0600 且不进 vault |

## 5. 相关文档

- `docs/PRODUCT-COMPARISON.md` — RuneNote 与 Obsidian/Logseq/Joplin/SiYuan/AFFiNE/Notion AI/Mem 的产品对比（基线 2026-12-18）。
- `docs/SYNC-DEPLOY.md`、`docs/serve-hub.md` — Hub 同步中心、`runenote serve` 协议、客户端 Hub 模式与 `include_assets=1`。
- `docs/PLAN-v0.3.2-stabilize-2026-12-20.md` — 本批三面红旗与图片/附件关键契约。
- `docs/PLAN-v0.3.4-next-2026-12-20.md` — L4 `r2-assets-mirror` 任务范围。
