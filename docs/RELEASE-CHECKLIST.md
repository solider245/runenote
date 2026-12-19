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

### RC 预发布：仅构建，不发布 GitHub Release（publish=false）

用于 v0.3.0 RC 的真机验证：`publish=false` 时 workflow 仍构建三端、跑 `pack_release.py` 生成 `dist/`（latest.json / checksums.txt / 三端 renamed binary）并上传 `dist` 作为 workflow artifact，但不创建/更新 GitHub Release。全绿后再 tag 或 `publish=true` 触发正式发布（§3、§4）。

- [ ] §1 先 bump：把 `Cargo.toml` 的 `package.version` 改成 `0.3.0`、同步 `Cargo.lock`、`CHANGELOG.md`，提交并 `git push origin main`（不要打 tag）。`pack_release.py --verify-cargo` 会校验 `--version` 与 `Cargo.toml` 一致，不一致会失败。
- [ ] 手动触发 RC 构建（不发布 Release）：

```bash
gh workflow run release.yml -f version=0.3.0 -f publish=false
```

- [ ] 等成功：`gh run list --workflow release.yml --branch main -L1`，确认 `build` 三平台与 `publish` 都成功，linux-x64 glibc 守卫日志为 `glibc requirement (max): GLIBC_2.xx; allowed ceiling: 2.35`（`xx <= 35`）。
- [ ] 下载 artifacts（`dist/`：三端 binary、latest.json、checksums.txt）：

```bash
RUN_ID=$(gh run list --workflow release.yml --branch main -L1 --json databaseId -q '.[0].databaseId')
gh run download "$RUN_ID" -n dist -D dist
ls -l dist
cat dist/latest.json
cat dist/checksums.txt
```

`-n dist` 对应 release.yml 里 `upload-artifact` 的 `name: dist`；`-D dist` 下载到本地 `dist/` 目录。
- [ ] 真机 GUI/冒烟：在 mac / P16(Windows) / Linux 真机上分别运行 `dist` 里的对应 binary；启动、首页、设置、正常退出；核对 `dist/latest.json` 的 `version` 与三端资产的 sha256；冒烟任何一项失败就不发布，保持回退点，修好后重跑。
- [ ] 全绿后正式发布：推送 tag（`git tag -a v0.3.0 -m "RuneNote v0.3.0"`、`git push origin v0.3.0`），或手动触发 `gh workflow run release.yml -f version=0.3.0`（`publish` 缺省为 `true`，走现有发布行为）。
- [ ] 资产校验/R2：正式 Release 存在后，跑 `bash scripts/check_release_assets.sh 0.3.0`（§3）；同步 R2 用 `./scripts/sync_r2.sh dist runenote-release`（§4，需 `CLOUDFLARE_API_TOKEN` / `CLOUDFLARE_ACCOUNT_ID`，不写进仓库）。

> RC 阶段的 `dist/` 来自 workflow artifact，不是 GitHub Release 资产；匿名校验 `scripts/check_release_assets.sh` 在正式 Release 发布后才可用（Release 资产 URL 才存在）。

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
