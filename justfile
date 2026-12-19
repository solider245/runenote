# RuneNote 开发命令（justfile）。
#
# 本机若未安装 `just`，把每条 recipe 的命令逐行替换为对应的 shell 命令即可。
# 工具链由 rust-toolchain.toml 钉死（1.99.1），无需手动传 RUSTUP_TOOLCHAIN。

# `cargo check`：必须 0 个 warning
check:
  cargo check --bin runenote

# `cargo test`：330 passed（+3 个 #[ignore] 真网烟测）
test:
  cargo test --bin runenote

# 验收：mock 服务器 + 测试 + 15 个 headless 场景截图 + 密钥扫描（scripts/run-acceptance.sh）
acceptance:
  ./scripts/run-acceptance.sh

# 渲染单个 headless 场景到 out/<name>.png（scenes: home preview light palette settings ai mcp
# skills sync-settings search daily keys-help focus-mode search-empty plugins）
scene scene_name:
  cargo build --bin runenote
  RUNENOTE_APP_DIR=fixtures ./target/debug/runenote --vault fixtures/vault --scene {{scene_name}} --snap out/{{scene_name}}.png

# 在本地/临时 data 目录起无窗口同步中心（token 仅作示例，绝非真实凭据）
# 启动后 `GET http://127.0.0.1:8787/health` 可探活；Ctrl+C 停止
hub-local:
  cargo build --bin runenote
  @data_dir=$$(mktemp -d); echo "hub data dir: $$data_dir"; RUNENOTE_APP_DIR=$$data_dir ./target/debug/runenote serve --bind 127.0.0.1:8787 --data $$data_dir --token dev-token
