# Recipe：变更台账（ledger）+ EdgeEver 发布

## 场景

对机器/服务/笔记库做的变更需要可追溯、可回滚，并可选地发布到 EdgeEver 运维笔记库（如 `03-变更与事故`）。本 recipe 约定：`kind: ledger`，`rollback` 字段必填，发布用 `edgeever-publish` 插件。

## 涉及文件

| 文件 | 位置 | 作用 |
|---|---|---|
| 台账模板 | `templates/ledger.md`（建议自建于 `vault/templates/`） | `kind: ledger`，含日期/机器/改了什么/影响/回滚方式/复盘链接 |
| 发布插件 | `examples/plugins/edgeever-publish/` | `types: ["publish"]`，通过 EdgeEver MCP 写入笔记本，按标题幂等 |

## ledger 模板（建议放 `vault/templates/ledger.md`）

```markdown
---
kind: ledger
status: draft
date: {{date}}
tags: [change, ledger]
evidence: []
rollback: ""
---

# 变更：{{title}}

## 日期 / 机器
- 日期：{{date}}
- 机器/环境：<主机名或环境，如 fnos-02 / 192.168.1.141>

## 改了什么
- 变更内容（命令、配置、版本前后）：

## 影响
- 对业务/流量/笔记库的影响（无影响也要写“无”）：

## 回滚方式（必填）
- 精确回滚命令或操作步骤；若无法回滚，写明“不可回滚，需……":

## 复盘链接
- 关联事故/决策记录的笔记路径或 URL：

```

## 发布步骤（EdgeEver）

1. 安装 `edgeever-publish`（见 `examples/plugins/edgeever-publish/README.md` "安装"）。
2. 配置 token（环境变量 `EDGEEVER_TOKEN` 或 `~/.config/alma/secrets/edgeever.env`）。
3. 干跑确认（不联网）：
   ```bash
   printf '%s' '{"action":"publish","note":{"path":"ledger/2026-12-19-x.md","title":"变更：OpenClash 节点切换","content":"<ledger 正文>","frontmatter":{"kind":"ledger"}},"config":{"notebook":"03"},"dry_run":true}' | python3 main.py
   ```
   预期：`{"ok":true,"message":"dry-run: 将发布 变更：OpenClash 节点切换 到 notebook 03",...}`。
4. 真实发布（先 `--dry-run` 确认，再去掉 `--dry-run`；默认 notebook 为 `03`，可在 `app_dir/plugin-data/edgeever-publish/config.json` 改 `notebook`）：
   ```bash
   runenote publish edgeever-publish ledger/2026-12-19-x.md --dry-run
   runenote publish edgeever-publish ledger/2026-12-19-x.md
   ```
   或直接走 stdin JSON 协议，`config.notebook` 为 `"03"`（映射 `03-变更与事故`）。

## 回滚字段要求

`rollback` 必填；验收项：

- [ ] 包含可直接执行的回滚命令或操作步骤；
- [ ] 若变更不可回滚，显式写明“不可回滚：……"及补偿措施；
- [ ] 发布后若同标题笔记已存在，`edgeever-publish` 会跳过不重复创建（按标题幂等）；**不会**更新已有笔记内容，如需改正请在 EdgeEver 里手动编辑。

## 示例（一条完整 ledger）

```markdown
---
kind: ledger
status: done
date: 2026-12-19
tags: [change, ledger, openclash]
evidence: ["gw 订阅默认节点 rk -> ycy，2026-12-19 10:00 操作"]
rollback: "gw-mode 切回 rk：ssh fnos-02 'gw-mode rk'，再确认 /etc/openclash/config 默认节点回落 rk"
---

# 变更：OpenClash 出口从 rk 切到 ycy

## 日期 / 机器
- 日期：2026-12-19
- 机器/环境：fnos-02（家庭网关 OpenClash）

## 改了什么
- 执行 `gw-mode ycy`，将订阅默认出口从 `rk` 切到高峰期节点 `ycy`；重启 OpenClash 后验证 `/health`。

## 影响
- 出口节点变更，部分地区访问延迟改变；无流量中断。

## 回滚方式（必填）
- `ssh fnos-02 'gw-mode rk'` 切回 rk，并重启 OpenClash；检查 `/etc/openclash/config` 默认节点为 `rk`。

## 复盘链接
- 
```
