# Vault 对齐记录：NASSyncthing 主库 + 三端 RuneNote（2026-12-20）

## 结论

- 唯一主库：NAS `fnos-02:/vol2/1000/notes/Obsidian`（Syncthing 中心库 `/vol2/1000/notes` 的 `Obsidian/` 子树，8,126 篇 md）。
- 三端 RuneNote 打开各自本地 Syncthing 镜像，不直接开 SMB：
  - omarchy：`/home/solider245/notes/Obsidian`
  - macmini：`/Users/xiebing/notes/Obsidian`
  - P16：`C:\Users\xiebing\notes\Obsidian`
- 同步通道：继续由 **Syncthing** 负责「三端 ↔ NAS」；RuneNote Hub **不在日常链路自动同步**。Hub 当前混合数据（8033 篇 / seq 8044）保留并备份，作为以后手机/外网/只读镜像候选。

## 变更与备份

- 三端 config.json 均已先备份再改：
  - omarchy：`~/.config/runenote/config.json.bak-20261220-vault-align`
  - macmini：`~/Library/Application Support/RuneNote/config.json.bak-20261220-vault-align`
  - P16：`C:\Users\xiebing\AppData\Roaming\RuneNote\config.json.bak-20261220-vault-align`
- 改动内容：`vault_path` → 上述本地 `notes/Obsidian`；`recent_vaults` 保留当前 + 旧 RuneVault（P16 还包含旧 Documents\\Obsidian Vault 条目，文件未删）；`sync.enabled=false`、`sync.hub_url=""`、`sync.hub_token=""`（凭据只在备份 config 里保留）；`last_note=null`。
- omarchy `runenote-sync.timer` 已 `disable --now`；macmini `com.runenote.sync` launchd 未加载；P16 重新启动 RuneNote 0.3.9（pid 33720）。
- 三端只读校验：`check-note --all` 全部 `ok=true, files=8126`：
  - omarchy 校验通过；mac 校验通过；P16 `3775ms` 通过。
  - P16 重启日志：`17:05:57 启动 RuneNote 0.3.9 ...` → `17:05:59 scan 8126 notes in 525 ms`。
- 旧库未删：`/home/solider245/Documents/RuneVault`、`/Users/xiebing/RuneVault`、`C:\Users\xiebing\Documents\RuneVault`、`C:\Users\xiebing\Documents\Obsidian Vault` 全部保留。
- Hub 数据备份（当前混合状态）：`/vol2/1000/runenote-hub-backups/runenote-hub-20261220-170521.tar.gz`（34M）；Hub 仍在 `notes=8033 / seq=8044 / 0.3.9`，未删除数据。
- 旧 P16 同步失败记录：`16:51:59 toast: 同步失败: PUT /api/note: HTTP 500（↑8016 ↓0 ~8016）`（解释了混合 Hub 里 111 篇 md 没传全）；后续若重建 Hub 镜像需查这项，不把当前 Hub 当主库。

## 真实 Obsidian 库兼容盘点

- 8126 篇 md；4 个 `.canvas`；非 md 文件很少（`.edtz` 68、`.py` 30、`.json` 8、`.png` 6、`.txt` 4、`.csv` 2）。
- Markdown 标准图片引用里绝大多数是外链 URL（52,329 处）；本地相对图片引用 609 处全部不存在（多为外部剪藏残留），实际存在的本地图片引用 0。
- Obsidian wiki 嵌入 `![[...]]` 出现 132 次（多为 emoji/文本），实际指向库内非 md 文件的嵌入式引用 0；wiki 链接共 4,522 处，RuneNote 已支持 `[[note]]` / `[[note|alias]]` / `#heading` 与相对路径图片预览。
- 结论：当前库是重度文本 + 外链剪藏，附件/嵌入不是日常阻塞项；以后如果开始用 `![[图片.png]]` 真实嵌入，再补 Obsidian 图片嵌入解析（当前 `wikilinks_to_markdown` 会把 `![[...]]` 当链接，需处理）。

## 后续注意

- 若以后重新让 RuneNote Hub 做镜像/手机入口：先用 NAS `notes/Obsidian` 重建干净 Hub 数据；三端先备份/移走旧 `sync-state.json`（P16 里是混合库 manifest）；再填回 hub_url/token 并重新开启同步。
- RuneNote 的个人日常用法：直接打开 `notes/Obsidian`，Obsidian/quiet.md 继续正常使用；RuneNote 只管本地 Markdown 的打开/搜索/AI/轻编辑。
