# RuneNote v0.3.3

图片粘贴修复版（v0.3.2 的补丁）：修复同一张剪贴板图片被重复投递时生成双文件、Markdown 链接嵌套的问题。

## 重点

- **图片粘贴去重**：编辑器聚焦时由 TextArea 选区/输入体系独占图片粘贴，root 不再重复处理；同一图片 6 秒内只保存/插入一次。
- **真实剪贴板验证**：mac 隔离实例用系统剪贴板 PNG 实测，只生成一个 `assets/pasted-20261220-035813.png`，笔记里是完整单条 `![pasted image](assets/...)`。
- **更新 E2E 脚本修复**：mac 脚本下载阈值 >20MiB（原 >50MiB 对 43MiB mac 资产必然超时）；P16 helper 的 `$error` 改名避开 PowerShell 只读自动变量。
- 其余同 v0.3.2：AI 写回/选区动作、图片粘贴/预览、Hub+S3 附件同步、check-note、recipe 插件（竞品分析/模型追踪）、ROADMAP/产品对比/ASSETS-REMOTE、生产 Hub 备份恢复演练与 R2 副本。

## 验证

- `cargo test --bin runenote`：**592 passed / 3 ignored**
- `cargo check --bin runenote`：0 warnings
- `scripts/run-acceptance.sh`：15 场景截图 + 插件 CLI 冒烟 + 密钥扫描全绿
