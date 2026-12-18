# RuneNote

> A local-first Markdown notes demo built with [Rune](https://github.com/anomalyco/rune), a native Rust UI framework:
> Obsidian-compatible vault + AI panel + MCP + Skills + S3 sync + portable self-update.

`Rust 1.99.1` · `Rune @ 6751b5f` · `MIT` · Linux / macOS / Windows

| Home | AI panel | MCP manager |
|---|---|---|
| ![Home](out/01-home.png) | ![AI](out/05-ai.png) | ![MCP](out/06-mcp.png) |

[中文 README](README.md)

---

## 1. This is a Rune demo repository

RuneNote is first and foremost a **demo app for [Rune](https://github.com/anomalyco/rune)** — not an official Rune project.

- Rune (`anomalyco/rune`): native cross-platform UI framework in Rust, MIT, created 2026-10-22; about **11,888 stars / 539 forks** as of 2026-12-18. This repo pins `rev 6751b5f` (see `Cargo.toml` / `rust-toolchain.toml`).
- On top of it, RuneNote implements a usable desktop app: three-pane layout, tabs, Markdown editor/preview, command palette, settings dialog, themes, SSE streaming chat, JSON-RPC stdio process management, native file dialogs and headless screenshot scenes (debug builds).
- Shape: **a single native executable**, no Electron / WebView / Node runtime; one codebase for three platforms; 52–68 MB release binaries.
- Purpose: **a demo / showcase repo**. Single crate (`src/`, 9,355 lines / 25 files at v0.1 and growing in v0.2), **≥150 tests** (+3 `#[ignore]` real-network smoke tests), showing what Rune can do and how to fork it into your own app.

## 2. Competitor analysis (with numbers)

Data collected **2026-12-18**; stars/forks from the GitHub API, package sizes from each project's latest release asset (AppImage / DMG / raw binary). Numbers change over time.

| Project | Stack | License | GitHub ★ | Forks | Release asset example |
|---|---|---|---:|---:|---|
| **RuneNote (this repo)** | Rust + Rune, native | MIT | 0 (just-public demo) | 0 | **52.1–67.6 MB** (raw binary) |
| Obsidian | closed source · Electron | closed, freeware | 24,278 (`obsidian-releases`, not the app repo) | 8,074 | — |
| Logseq | Clojure · Electron | AGPL-3.0 | 45,933 | 2,913 | 173.1 MB (macOS arm64 dmg) |
| Joplin | TypeScript · Electron | open source (mixed) | 57,683 | 6,559 | 197.8 MB (AppImage) |
| SiYuan | TypeScript · Electron | AGPL-3.0 | 47,746 | 3,166 | 275.6 MB (AppImage) |
| AFFiNE | TypeScript · Electron | custom open source | 83,069 | 6,120 | 183.0 MB (AppImage) |
| AppFlowy | Dart · Flutter | AGPL-3.0 | 80,622 | 6,507 | 183.9 MB (AppImage) |

| Dimension | RuneNote | Obsidian | Logseq | Joplin | SiYuan | AFFiNE |
|---|---|---|---|---|---|---|
| Local Markdown files | ✅ plain `.md` | ✅ | ✅ | ✅ | ⚠️ own format | ⚠️ own format |
| Built-in AI panel | ✅ OpenAI-compatible SSE | ➖ plugins | ➖ plugins | ➖ plugins | ✅ | ✅ (cloud) |
| MCP | ✅ manage + connection test | ➖ | ➖ | ➖ | ➖ | ➖ |
| Skills / prompt manager | ✅ | ➖ | ➖ | ➖ | ➖ | ➖ |
| Plugin ecosystem | ❌ (no plugin system) | **11,844 plugins / 1,112 themes** | marketplace | marketplace | marketplace | marketplace |
| Mobile | ❌ | ✅ | ✅ | ✅ | ✅ | ✅ |
| Auto-update | ✅ portable files + version pointers | ✅ | ✅ | ✅ | ✅ | ✅ |

**Strengths**

- **Light**: 52–68 MB single file vs 150–305 MB Electron-style installers; no Chromium/Node runtime.
- **Local-first + BYO AI**: plain `.md`; any OpenAI-compatible gateway (local or cloud), no vendor lock-in, no telemetry.
- **Agent-native workflow**: built-in AI panel, MCP server manager/test, Skills directory (`skills/*.md` and `skills/<slug>/SKILL.md`).
- **Small and hackable**: MIT, one crate, ~10k lines; `AGENTS.md` + ≥150 tests + headless screenshots + 3-platform release CI + zero-installer updates.
- **Useful Rune showcase**: a template showing Rune + Rune Kit in a real desktop app.

**Weaknesses**

- **Demo-grade**: no plugin system, mobile app, graph view, canvas, collaboration, block references or databases.
- **Limited depth**: MCP is manage/test only (no tool execution); AI reads the current note but never writes files; sync does not propagate deletions and uses `.conflict-*` copies.
- **No signing / notarization / installer**: macOS Gatekeeper and Windows SmartScreen will warn; manual chmod or right-click open needed.
- **Performance not stress-tested**: body cache and search debounce exist, but no large-vault benchmarks yet.
- **Zero community**: brand new public demo — stars/issues/plugins start at 0; pinned to a specific Rune rev, upgrades need follow-up work.
- **Only 3 platforms**: Linux x64 / macOS arm64 / Windows x64 (no mac x64 package yet).

## 3. Take over with AI in one command

The repo is AI-friendly: `AGENTS.md` (agent rules), `BRIEF.md` (original v0.1 brief, historical), `REPORT.md` (v0.1 delivery report, historical), `CHANGELOG.md` (current state), `tests/` + mock servers.

```bash
git clone https://github.com/solider245/runenote.git
cd runenote
claude        # or codex / opencode / cursor — any terminal coding agent
```

Claude Code / Codex / opencode read `AGENTS.md` automatically; or paste this takeover prompt:

```text
You are the new maintainer of RuneNote. Read AGENTS.md, README.md and CHANGELOG.md first;
then BRIEF.md and REPORT.md (those are v0.1 historical snapshots — CHANGELOG is current).

1) Run `RUSTUP_TOOLCHAIN=1.99.1 cargo test --bin runenote` and confirm all tests pass (≥150 passed, 3 ignored).
2) Keep Rune pinned (Cargo.toml / rust-toolchain.toml); don't upgrade dependencies casually.
3) Pick one small, verifiable improvement from the README "known limitations" or CHANGELOG:
   code → tests → CHANGELOG → cargo check (0 warnings) + tests → one clear commit.
4) Respect constraints: #![deny(unsafe_code)], single crate, no Electron/Node, never commit secrets.
5) Report back in three lines: what changed / how it was verified / what's left.

Release: bump Cargo.toml version → push tag `vX.Y.Z` (or run the release workflow manually).
It builds 3-platform binaries + checksums.txt + latest.json. Test locally first.
```

Other one-liners:

- `claude "Read AGENTS.md and take over: run the tests, then pick one small improvement from the README limitations, add tests, update CHANGELOG, commit."`
- Requirements: Rust `1.99.1` (pinned); Python 3 is optional (only mock tests / pack scripts).

---

## 4. What it is

A local-first Markdown note-taking desktop app:

- **Editor / preview** — Markdown editing, preview, 2-second debounced autosave, tabs, file tree (sortable by last modified) and daily notes; saves are atomic (temp file → rename); configurable font size / line height; previews over 200 KB are truncated with a "view full text" escape hatch; `[[Title#Heading]]` jumps to the heading.
- **Search** — multi-word AND on note bodies with keyword-centred snippets, title ties broken by mtime, scan stops at 100 hits; an empty result state comes with a clear button.
- **AI panel** — OpenAI-compatible `/chat/completions` with SSE streaming; optional current-note attachment; enabled skills are appended to the system prompt; configurable `temperature` / `max_tokens`; `reasoning_content` shown separately; token usage and latency displayed; history trimmed (last 12 messages or 24k chars); retry keeps the previous prompt; model picker from `/models`; AI never writes files.
- **MCP manager** — CRUD on `mcp.json` (supports `cwd`, trims/dedupes names, paste-JSON bulk import); "test connection" spawns the stdio server and runs `initialize` + `tools/list`, "test all" does the whole list with timings; failures show the last 5 stderr lines.
- **Skills** — `skills/*.md` or `skills/<slug>/SKILL.md` with `>` / `|` block-scalar descriptions; bulk directory import, slug rename, enable/disable all, system-prompt preview, enabled-first ordering, and a 20k-char cap with a warning.
- **Sync / notifications / Git** — self-implemented AWS SigV4 S3 two-way sync (4 concurrent transfers, cancellable, one retry, progress and last 5 log lines; deletion propagation off by default; conflicts kept locally as `.conflict-*` and not synced); Telegram notifications (auto-split past 3900 chars, send-current-note hotkey, `getMe` in "send test", 60s event coalescing); one-click `git init` plus auto-commit with configurable template/debounce and a copyable short SHA.
- **Robustness** — shell paints first and the vault scan runs on `on_ready`; external edits picked up when the window returns to foreground; atomic `config.json`; single-instance lock; `app_dir/runenote.log` (1 MB rotation, `api_key`/tokens masked); panic hook logs and warns on next launch.
- **Auto-update** — background check at startup, sha256 verification, "Restart to update" chip, About page lists downloaded versions for switching/rolling back.

> Demo note: this is a demo project, not aiming for perfection. It works, it's hackable, you bring your own AI/config. No signing, notarization or installers.

## 5. Download & run

Get the latest from [Releases](https://github.com/solider245/runenote/releases) (v0.2.0+):

| Platform | File | How to run |
|---|---|---|
| Linux x64 | `runenote-<ver>-linux-x64` | `chmod +x runenote-* && ./runenote-<ver>-linux-x64` |
| macOS arm64 | `runenote-<ver>-macos-arm64` | `chmod +x runenote-* && ./runenote-<ver>-macos-arm64`; if Gatekeeper blocks: right-click → Open, or `xattr -d com.apple.quarantine runenote-*` |
| Windows x64 | `runenote-<ver>-windows-x64.exe` | Double-click; SmartScreen → More info → Run anyway |

- First launch creates `~/Documents/RuneVault` with `欢迎.md` / `使用说明.md`. Use `--vault <dir>` to open an existing Obsidian vault.
- Portable mode: keep the exe next to [scripts/portable/](scripts/portable/) launchers and set `RUNENOTE_APP_DIR` to keep config inside the folder; "Restart to update" writes `bin/current` for the launcher.
- App data dir (`config.json` / `mcp.json` / `skills/` / `bin/` / `runenote.log`): Linux `~/.config/runenote/` · macOS `~/Library/Application Support/RuneNote/` · Windows `%APPDATA%\RuneNote\`; override with `RUNENOTE_APP_DIR`. The runtime log is `runenote.log` (1 MB rotation, `api_key`/tokens masked).
- The same executable also has a CLI shape: `runenote --version` / `--help` / `--vault <dir>`, plus the optional `runenote serve` sync hub (headless HTTP server, see §9).

## 6. Five-minute tour

- **Hotkeys**: `⌘/Ctrl+K` (or `⌘/Ctrl+P`) palette · `⌘/Ctrl+O` quick open · `⌘/Ctrl+D` daily note · `⌘/Ctrl+T` new note · `⌘/Ctrl+E` edit/preview · `⌘/Ctrl+S` save · `⌘/Ctrl+W` close tab · `⌘/Ctrl+\` focus mode (v0.2) · `⌘/Ctrl+,` settings · `Esc` closes dialogs. A "keyboard shortcuts" dialog inside the app lists every binding (including the v0.2 Telegram send-current-note hotkey).
- **AI**: Settings → AI: Base URL (e.g. `https://api.openai.com/v1` or any local OpenAI-compatible gateway), API key, model (pick from `/models`), temperature, max tokens (default 4096); "Test connection" hits `/models`.
- **MCP**: Settings → MCP, add command/args/env/`cwd` or edit `mcp.json`, or paste a JSON block to bulk import; "Test connection" lists tools, "test all" runs the whole list with timings.
- **Skills**: Settings → Skills, or drop `my-skill.md` / `my-skill/SKILL.md` into `skills/` (bulk directory import works too); enabled bodies join the system prompt, with a preview of the assembled prompt.
- **Sync (optional)**: S3-compatible endpoint/bucket/key (MinIO / R2 / SeaweedFS); sync is cancellable and deletion propagation is off by default.
- **Notifications (optional)**: Settings → notifications, Telegram bot token + chat id; "send test" calls `getMe` and shows the bot name.
- **Updates**: Settings → About → check / restart to update; default source is GitHub Releases `latest.json`.

## 7. Customize: files are the API

| File | Purpose |
|---|---|
| `config.json` | all settings (most editable in UI) |
| `mcp.json` | MCP servers (`mcpServers`; unknown fields preserved) |
| `skills/*.md`, `skills/<slug>/SKILL.md` | Skills; frontmatter `name` / `description` / `enabled`, body is the prompt |
| vault directory | plain Markdown, editable with any editor |

Common `config.json` fields:

```json
{
  "vault_path": "~/Documents/RuneVault",
  "theme": "system",
  "ai": {
    "base_url": "https://api.openai.com/v1",
    "api_key": "",
    "model": "gpt-4o-mini",
    "max_tokens": 4096
  },
  "update": {
    "enabled": true,
    "url": "https://github.com/solider245/runenote/releases/latest/download/latest.json"
  },
  "left_width": 260,
  "right_width": 320,
  "autosave": true
}
```

Settings added in v0.2.0 (all editable in the Settings UI; the app writes them into
`config.json` — use the file the app itself writes as the field-name reference):

- AI: `ai.temperature` (#16), `ai.max_tokens` and `include_usage` usage display (#22).
- Editor: font size / line height (#10); last opened note and tabs are remembered (#14).
- Daily notes: `{{time}}` / `{{weekday}}` placeholders in the template (#11).
- Sync: deletion-propagation switch (off by default, #57), concurrency and retry behaviour (#48/#52), `prefix` normalisation (#53).
- Telegram: 60s event coalescing window (#64) and per-event notification toggles.
- Git: commit template (#66) and auto-commit debounce (#69).
- `config.json` itself is now written atomically (#87), so a crash can't truncate your settings.

## 8. How auto-update works

- On startup it fetches `update.url` (default: GitHub Releases `latest.json`), picks the platform asset, downloads to `<app_dir>/bin/runenote-<version>` and verifies sha256.
- The status bar shows "Restart to update <version>"; clicking saves tabs, writes `bin/current` / `bin/previous`, spawns the new binary and exits the old process (never overwrites a running executable).
- Settings → About lists downloaded versions in `bin/` for one-click switching/rollback; `bin/previous` always keeps the last version (e.g. roll back from 0.2.0 to 0.1.2) and `bin/ignored` records skipped versions.
- Self-hosted source: host the same manifest + assets on any HTTPS static host (R2 / object storage / your server) and change `update.url`.

## 9. `runenote serve` sync hub (optional)

A headless HTTP server in the same binary (`runenote serve`) for people who don't want to sync their vault to object storage:

- Run: `runenote serve --bind 127.0.0.1:8787 --data <dir> --token <token>` (token also via `RUNENOTE_HUB_TOKEN`; `/health` is open, everything else needs Bearer auth).
- The server only keeps vault files, an authoritative `seq` change log and `.runenote/history/<seq>/` snapshots; `GET /events?since=seq` provides SSE notifications.
- The client fills Hub URL / Hub Token in Settings → Sync (`sync.hub_url` non-empty switches to Hub mode; `RUNENOTE_HUB_TOKEN` overrides), pulls diffs with `since=<seq>` and pushes local edits by sha comparison.
- Conflicts still produce local `*.conflict-*` copies that are excluded from sync; deletion propagation is conservative (`sync.hub_delete` off by default).
- Reuses the existing progress / cancel / retry / last-5-lines logging; no web UI, no multi-user or account system.

> Protocol, data format and extension points: `docs/serve-hub.md`.

## 10. Known limitations / non-goals

- Unsigned/unnotarized, no installer, no `.app` bundle, no store distribution.
- No mobile, graph view, canvas, plugin system, collaboration, multi-vault windows, image/PDF embeds.
- MCP manage/test only (no tool execution); AI never edits files; no selection-level AI actions.
- Sync is not a true two-way source of truth: deletion propagation is off by default (toggle in Settings); conflicts stay as local `.conflict-*` copies.
- No i18n (UI is Chinese); no large-vault benchmarks yet (v0.2 added body caching, a search hit cap and debounce); no sidebar drag resize (edit `config.json`).
- Rune is moving fast: bumping the pinned rev may require API fixes.

## 11. Development

```bash
cargo check --bin runenote
cargo test --bin runenote       # ≥150 passed (+3 #[ignore] real-network smoke tests)
cargo clippy --bin runenote     # warning count is recorded only (0.2.0 baseline: 34), never fails CI
./scripts/run-acceptance.sh     # mock servers + tests + 11 mandatory screenshots (+3 v0.2 scenes) + secret scan
./scripts/gen_third_party_licenses.sh   # regenerate THIRD_PARTY_LICENSES.md from cargo metadata
cargo run -- --vault fixtures/vault
```

- Toolchain pinned in `rust-toolchain.toml` (`1.99.1`); Rune / Rune Kit pinned in `Cargo.toml`.
- Layout: `src/state.rs`, `src/app.rs`, `src/vault.rs`, `src/view/*`, `src/ai.rs`, `src/mcp.rs`, `src/skills.rs`, `src/sync.rs`, `src/update.rs`.
- CI (`.github/workflows/ci.yml`): `cargo check` + `cargo test` + a `THIRD_PARTY_LICENSES.md` freshness check; a `clippy` job that records warnings only (`continue-on-error`); a `windows` job doing x64 build/check on windows-latest.
- Formatting: `rustfmt.toml` + `.editorconfig`; `cargo fmt --check` is not a gate yet (the v0.1 code predates the config).
- Dependency inventory: `THIRD_PARTY_LICENSES.md` (169 crates; `--check` gives a drift check for CI).
- Release: bump `Cargo.toml` version → push tag `vX.Y.Z` (or run the `release` workflow manually); it builds linux-x64 / macos-arm64 / windows-x64 + `checksums.txt` + `latest.json`. `scripts/pack_release.py` / `scripts/sync_r2.sh` pack/mirror locally.
- History: `BRIEF.md` / `REPORT.md` are the original v0.1 brief and delivery report; see `CHANGELOG.md` for current changes.

## License

[MIT](LICENSE). Rune is MIT; RuneNote is a community demo, not affiliated with Rune.

Third-party crate licenses are inventoried in [THIRD_PARTY_LICENSES.md](THIRD_PARTY_LICENSES.md) (generated by `scripts/gen_third_party_licenses.sh` from `cargo metadata`, verified in CI since 0.2.0).
