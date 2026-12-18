# AGENTS.md

RuneNote is a demo desktop app built on **Rune** (`anomalyco/rune`, Rust native UI framework).
This file is for any coding agent taking over the repo.

## First 5 minutes

- Read `README.md` (Chinese; `README.en.md` for English) and `CHANGELOG.md`.
  `BRIEF.md` and `REPORT.md` are v0.1 historical snapshots — `CHANGELOG.md` is current.
- Run `RUSTUP_TOOLCHAIN=1.99.1 cargo test --bin runenote` (expect ~106 passed, 3 ignored).
- `cargo check --bin runenote` must stay at **0 warnings**.

## Ground rules

- Toolchain is pinned in `rust-toolchain.toml` (`1.99.1`); Rune / Rune Kit are pinned to one rev in `Cargo.toml` — don't bump dependencies casually.
- Single crate, `#![deny(unsafe_code)]`, no Electron / Node / WebView — UI is `rune` + `rune-kit` only.
- Never commit API keys, tokens, personal configs, or `target/` artifacts.
- Keep commits small and focused; update `CHANGELOG.md` for user-visible changes.
- Tests: module unit tests + `src/acceptance_tests.rs` (mock servers in `tests/`); real-network smoke tests are `#[ignore]`.
- Headless screenshots work in **debug** builds only:
  `cargo run -- --vault fixtures/vault --scene home --snap out/01-home.png`
  (scenes: `home`, `preview`, `light`, `palette`, `settings`, `ai`, `mcp`, `skills`, `sync-settings`, `search`, `daily`).
- Release: bump `Cargo.toml` `version`, commit, push tag `vX.Y.Z` (or run the `release` workflow manually).
  It builds linux-x64 / macos-arm64 / windows-x64 + `checksums.txt` + `latest.json` as a GitHub Release.
  The updater manifest format and default `update.url` are documented in README §8.
- Don't run mutating commands against a user's real vault when testing; use temp dirs / `fixtures/vault`.

## Where things are

- `src/state.rs` — AppState, config IO, persisted settings, commands (AI/MCP/skills/sync/git/update glue).
- `src/app.rs` — scenes, `init()`, `poll()` (debounces, background task results), keyboard shortcuts.
- `src/vault.rs` — Markdown scan/read/write/rename/trash, frontmatter parser, wikilinks, backlinks.
- `src/view/*` — UI (editor, sidebar, right panel, palette, settings, MCP/Skills views, status bar).
- `src/ai.rs` — OpenAI-compatible request builder + SSE streaming parser.
- `src/mcp.rs` — `mcp.json` IO (unknown fields preserved) + stdio JSON-RPC connection test.
- `src/skills.rs` — `skills/*.md` and `skills/<slug>/SKILL.md` scanning/saving.
- `src/sync.rs` — self-implemented S3 SigV4 two-way sync, conflict copies, manifest.
- `src/update.rs` — portable self-update: manifest, sha256 download, `bin/current|previous|ignored` pointers.
- `src/main.rs` — CLI (`--version`, `--help`, `--vault`), window setup.

## Good next steps (pick something small and verifiable)

- README "Known limitations": sync deletion propagation / conflict policy, MCP tool execution, AI selection-level actions,
  i18n, large-vault performance benchmarks, settings UI for sidebar drag, mac x64 build, etc.
- Always add a test and update `CHANGELOG.md`; verify with `cargo check` (0 warnings) + `cargo test`.
- Final report in three lines: what changed / how it was verified / what's left.
