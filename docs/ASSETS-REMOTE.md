# 图片与附件：本地真源 + 远程模式预留（R2/S3 镜像）

> 当前阶段（v0.3.2 稳定收口批）：**仅预留接口与文档，不实现独立 R2 上传命令**。Markdown 文档与 `vault/assets/` 普通文件是唯一真源；远端只做镜像或 publish/导出副本，**不原地改写源 vault**。关键契约见 `docs/PLAN-v0.3.2-stabilize-2026-12-20.md`。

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

**可用工具**：`rclone`、wrangler、或任意标准 S3 客户端。凭证文件权限 `0600`，**不写入 vault、不进仓库**。

**推荐操作流程（确定性命令，AI 仅按此运行，不自主决策）**：

1. `dry-run`：先列出/预计划上传的对象，不写远端；
2. 上传：`assets/` 变更文件上传到 `r2://<bucket>/<prefix>/assets/...`，保持相对路径；
3. 校验：按 `sha256` + `size` 对比本地与远端对象；
4. 恢复：如校验失败或需回滚，按 manifest 反向拷回本地（远端不覆盖本地真源）；
5. manifest：只放在 `app_dir/plugin-data/`（如 `plugin-data/assets-sync/manifest.json`），可随时重建，不随 vault 同步，**不作为数据真源**。

**本批不实现**：独立的 `runenote r2-upload` / `sync-assets` 命令；上传由用户在宿主机/脚本层用 rclone/wrangler/S3 客户端完成，RuneNote 侧只读镜像元数据/可选预留。

### B. 远程外链/托管：仅 publish/导出副本

- 图片可托管到远端并生成外链，**仅用于 publish/导出副本**（如 `edgeever-publish` 插件发布笔记时随带的附件）。
- **不原地改源 vault**：如果业务确实需要把 `vault/assets/` 的引用改写为远端外链，必须走**显式命令 + 备份 + 映射文件**（记录 `本地相对路径 → 远端 URL` 的双向映射，存 `app_dir/`，可撤销），且需用户显式确认。
- 默认行为：不改写源笔记的 Markdown 链接。

## 3. 三面红旗 / 回滚 / 限制

| 项 | 约定 |
|---|---|
| 单文件上限 | `assets/` 内单文件 **≤ 8 MiB**，超过则拒绝写入/上传（Hub PUT 同 8 MiB，超限返回 413，不改动任何状态） |
| 白名单后缀 | 仅 `png/jpg/jpeg/gif/webp`；其余后缀不进入同步白名单 |
| 路径安全 | 拒绝隐藏目录（`.` 开头分量）、`..`、绝对路径、反斜杠、NUL 字节、`.conflict-*` 冲突副本 |
| 旧客户端兼容 | Hub `GET /api/notes` 默认只返 `.md`；附件需 `include_assets=1` 才列入，旧客户端不传即不受影响 |
| 回滚 | manifest 仅放 `app_dir/plugin-data/` 且可重建；本地 `vault/assets/` 为真源，远端损坏可按 manifest 反向拷回；R2/S3 只做镜像、不改 Markdown 链接，镜像丢失不影响本地笔记 |
| 本批范围 | 不实现独立 R2 上传命令；不写真实凭据；凭证 0600 且不进 vault |

## 4. 相关文档

- `docs/PRODUCT-COMPARISON.md` — RuneNote 与 Obsidian/Logseq/Joplin/SiYuan/AFFiNE/Notion AI/Mem 的产品对比（基线 2026-12-18）。
- `docs/SYNC-DEPLOY.md`、`docs/serve-hub.md` — Hub 同步中心、`runenote serve` 协议、客户端 Hub 模式与 `include_assets=1`。
- `docs/PLAN-v0.3.2-stabilize-2026-12-20.md` — 本批三面红旗与图片/附件关键契约。
