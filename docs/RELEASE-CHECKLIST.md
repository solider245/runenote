# 发布检查清单（RELEASE-CHECKLIST）

适用于正式发布 `vX.Y.Z`。原则：**本地全绿再打 tag；发布后先自检资产，再同步 R2，最后做三端更新 E2E。**
每一步都给出可复制命令，`X.Y.Z` 换成实际版本号（不带 `v`）。

## 0. 开始前

- [ ] 工作区干净、在 `main` 上、已同步远端：`git status` / `git pull --ff-only`
- [ ] 本地全绿（任一项失败就不要发）：
  - [ ] `cargo check --bin runenote`（0 warnings）
  - [ ] `cargo test --bin runenote`（当前基线 330 passed / 3 ignored）
  - [ ] `./scripts/run-acceptance.sh`（15 场景截图 + 密钥扫描）
  - [ ] `./scripts/gen_third_party_licenses.sh --check`
  - [ ] GUI 测试：`docs/GUI-TESTING.md`（L8 lane 产出，主线合并后确认该文档存在）的 T3/T4 检查项；mac/P16 不可用时标 blocked/skipped，不得以 headless 截图冒充 GUI 结论；证据存档 `out/gui/` 或 `docs/gui-smoke-*.md`。
- [ ] 想清楚本次版本号与用户可见变更摘要

## 1. 版本 bump（一个 commit 做完）

- [ ] `Cargo.toml` 的 `package.version` 改成 `X.Y.Z`
- [ ] `Cargo.lock` 里 `runenote` 自身条目同步（改完 Cargo.toml 后跑一次 cargo，再提交 lock 变更）
- [ ] `CHANGELOG.md` 顶部写 `## vX.Y.Z — YYYY-MM-DD`（CI #94 会校验版本号必须出现在 CHANGELOG 里）
- [ ] 依赖有增减时重生成 `THIRD_PARTY_LICENSES.md`
- [ ] 提交：`chore: release vX.Y.Z`

```bash
# 改 Cargo.toml 的 version 之后：
cargo metadata >/dev/null          # 让 Cargo.lock 里的 runenote 条目跟上
cargo metadata --locked >/dev/null # 必须通过，证明 lock 已同步
./scripts/gen_third_party_licenses.sh
./scripts/gen_third_party_licenses.sh --check
git diff --check
git add Cargo.toml Cargo.lock CHANGELOG.md THIRD_PARTY_LICENSES.md
git commit -m "chore: release vX.Y.Z"
```

## 2. Tag 与 CI

- [ ] 推送 `main`，再推 tag：

```bash
git push origin main
git tag -a vX.Y.Z -m "RuneNote vX.Y.Z"
git push origin vX.Y.Z
```

- [ ] `release` workflow 三平台构建成功（linux-x64 / macos-arm64 / windows-x64）
- [ ] linux-x64 的 glibc 守卫通过：日志里是 `glibc requirement (max): GLIBC_2.xx; allowed ceiling: 2.35`，且 `xx <= 35`（出现 `2.36+` 或 `GLIBC_ABI_*` 会直接失败）
- [ ] `ci` workflow 的 `test` / `clippy` / `windows` job 全绿（clippy 只记录数，不阻断）
- [ ] 失败要重来时：先删远端 tag（`git push --delete origin vX.Y.Z`、`git tag -d vX.Y.Z`），修好再重打，不要覆盖资产凑合

> 也可以手动触发 `release` workflow（`workflow_dispatch`，输入 `version`），但 tag 发布更可追溯。

## 3. 发布资产自检

- [ ] GitHub Release 页面包含：
  - `runenote-X.Y.Z-linux-x64`
  - `runenote-X.Y.Z-macos-arm64`
  - `runenote-X.Y.Z-windows-x64.exe`
  - `checksums.txt`
  - `latest.json`
- [ ] 匿名自检通过（不需要 token，只读）：

```bash
bash scripts/check_release_assets.sh X.Y.Z
# 自定义镜像/前缀时：
bash scripts/check_release_assets.sh X.Y.Z https://example.com/runenote
```

脚本会校验 `latest.json` 版本、三平台 `url`+`sha256`、资产可达（HEAD 或 Range GET，200/206）以及 `checksums.txt` 与 `latest.json` 的 sha256 一致。

- [ ] 体积抽查：`strip = "symbols"` 后三端资产应明显小于旧版（下载更新更快）
- [ ] `latest.json` 的 `notes` 是本次变更摘要，不是空串

## 4. R2 同步（自建更新源 / 镜像）

- [ ] 取得本次 `dist/`（`pack_release.py` 的产物；可从 Release 资产重新打包）
- [ ] 同步到 R2 桶（需要 `CLOUDFLARE_API_TOKEN` / `CLOUDFLARE_ACCOUNT_ID`，不要写进仓库或脚本）：

```bash
# 拿 GitHub Release 上已发布的三个资产重新打包（base-url 指向 R2 公共地址）
mkdir -p dist-src && gh release download vX.Y.Z -D dist-src
python3 scripts/pack_release.py --version X.Y.Z \
  --base-url https://<r2-public-base>/runenote \
  --out dist \
  --asset linux-x64=dist-src/runenote-X.Y.Z-linux-x64 \
  --asset macos-arm64=dist-src/runenote-X.Y.Z-macos-arm64 \
  --asset windows-x64=dist-src/runenote-X.Y.Z-windows-x64.exe
CLOUDFLARE_API_TOKEN=... CLOUDFLARE_ACCOUNT_ID=... ./scripts/sync_r2.sh dist runenote-release
```

- [ ] 若镜像允许匿名读取，再跑一遍：`bash scripts/check_release_assets.sh X.Y.Z https://<r2-public-base>/runenote`
- [ ] 需要切换默认更新源时，更新 `config.json` 的 `update.url`（或 README §8 文档），并确认旧地址仍可用一段时间

## 5. 三端更新 E2E（手工）

每个平台都用**上一版**启动，走一遍真实更新（不要只测新装）：

| 平台 | 旧版启动 | 检查更新看到 X.Y.Z | 下载 + sha256 | 重启后 `--version` | 回滚到 previous |
|---|---|---|---|---|---|
| linux-x64 | [ ] | [ ] | [ ] | [ ] | [ ] |
| macos-arm64 | [ ] | [ ] | [ ] | [ ] | [ ] |
| windows-x64 | [ ] | [ ] | [ ] | [ ] | [ ] |

- [ ] 设置 → 关于 →「检查更新」能看到新版本，notes 正确
- [ ] 下载完成且 sha256 校验通过（坏包应拒绝，不应重启到坏版本）
- [ ] 状态栏「重启更新」→ 重启后 `runenote --version` 为新版本，能正常打开 vault
- [ ] About 里「切换并重启」回 `bin/previous` 仍能跑（回滚链路可用）
- [ ] Windows 上确认没有文件锁问题（更新不覆盖运行中的 exe）

## 6. 回滚 / 旧版本

- [ ] 坏版本：把 GitHub Release 标成 pre-release 或撤下资产，`latest.json` 指回旧版本，尽快发修正版
- [ ] 用户侧回滚路径可用：About → 切到 `bin/previous`；`bin/ignored` 可跳过某版本
- [ ] 旧 release 至少保留最近 2–3 个，不要急着删（更新清单与回滚都依赖它们）
- [ ] 若已同步 R2：把 R2 上的 `latest.json` 也回滚到上一版，避免自动更新继续拉到坏包

## 7. 台账归档

- [ ] 在发布记录里登记：版本、日期、tag/commit、CI run 链接、三端 sha256、R2 同步时间、已知问题
- [ ] `CHANGELOG.md` 已合并，下一条「未发布」小节留空给后续工作
- [ ] 通知使用方（Telegram / 团队频道 / README Release 链接）
- [ ] 把本次踩到的坑补回本清单（清单本身也要维护）
