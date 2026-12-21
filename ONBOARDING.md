# ONBOARDING · 让 AI 接管 RuneNote

最短路径：**看到仓库 → 下载/安装 → 读这篇 → 跑两条命令配好 → 打开 GUI**。
普通人下载后打开应用，点「让 AI 接管」即可；老手照下面手动执行。

## 1. 环境要求

- 已发布二进制：无需编译（见第 2 节）。
- 从源码构建：**Rust 1.99.1**（`rust-toolchain.toml` 已钉住），或直接用 release 二进制。

## 2. 下载 / 安装

从 [Releases](https://github.com/solider245/runenote/releases) 下载对应平台的文件（`linux-x64` / `macos-arm64` / `windows-x64`），
解压后 `chmod +x runenote`（Linux/macOS）。

从源码构建：

```sh
cargo build --release --bin runenote
# 产物：target/release/runenote
```

可选：三端桌面入口与自启用 `scripts/install/` 生成（默认 dry-run，见 `docs/INSTALL.md`）。

## 3. 一次性配置（AI 静默完成）

`setup` 会准备 vault 与应用目录，并把 AI / Hub 配置写进 `config.json`，同时标记首次引导已完成。
**幂等**：重复运行不会覆盖已有非空值（除非加 `--force`），写前会备份 `config.json`。

先看清楚它要做什么（不写文件）：

```sh
runenote setup --dry-run --json
```

本地网关（通常不需要 API key）：

```sh
runenote setup --ai-base-url http://127.0.0.1:3435/v1 --ai-model gemini-2.5-flash-lite
```

远程 API：key **只从环境变量读**，不要写在命令行里：

```sh
export RUNENOTE_AI_KEY=...               # 你自己的变量名
runenote setup --ai-base-url https://api.example.com/v1 \
               --ai-model some-model \
               --ai-key-env RUNENOTE_AI_KEY
```

可选 Hub 同步（只写配置，不联网）：

```sh
export RUNENOTE_HUB_TOKEN=...
runenote setup --hub-url http://127.0.0.1:8787 --hub-token-env RUNENOTE_HUB_TOKEN
```

其他参数：`--vault <path>`（也认 `RUNENOTE_VAULT`）、`--json`、`--force`、`--help`。

## 4. 验收

```sh
runenote doctor --json
```

- 退出码 `0`：没有 error，可以打开 GUI。
- 退出码 `1`：有 error（例如 vault 不存在），看 `issues` 里的 `code` / `message`。
- 退出码 `2`：参数错误。

`doctor` 只读：不写文件、不联网、不打印 key/token。

## 5. 打开 GUI

```sh
runenote --vault ~/Documents/RuneVault
```

首次启动是 v0.5.1 单页引导：

- **已配置 AI** → 主按钮「让 AI 接管当前笔记」：打开 AI 面板、附加当前笔记、预填提示词（不自动发送、不写 vault）。
- **未配置 AI** → 同一页填 Base URL / API Key / Model，或点「跳过」。

## 6. 回滚

- 配置：`setup` 写前的备份在应用目录，形如 `config.json.bak-<时间戳>`；把它复制回 `config.json` 即可。
  应用目录：Linux `~/.config/runenote/`、macOS `~/Library/Application Support/RuneNote/`、Windows `%APPDATA%\RuneNote\`。
- 程序：更新器保留上一版二进制在 `<app_dir>/bin/previous`（设置 → 关于里也能切换）。

## 红线

- 不要把 key/token 写进命令行、笔记、日志或 git；只用 `--ai-key-env` / `--hub-token-env` 从环境变量读。
- 不要覆盖已有 vault 笔记：`setup` 只会在缺失时创建欢迎笔记。
- 动真配置前先 `--dry-run` 看一眼。
