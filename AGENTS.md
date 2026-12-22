# AGENTS.md

RuneNote is a demo desktop app built on **Rune** (`anomalyco/rune`, Rust native UI framework).
This file is for any coding agent taking over the repo.

## First 5 minutes

- Read `ONBOARDING.md` first if you are setting the app up on a machine (`runenote setup` / `runenote doctor`).
- Read `README.md` (Chinese; `README.en.md` for English) and `CHANGELOG.md`.
  `BRIEF.md` and `REPORT.md` are v0.1 historical snapshots — `CHANGELOG.md` is current.
- Run `RUSTUP_TOOLCHAIN=1.99.1 cargo test --bin runenote` (expect **1101 passed**, 10 ignored).
- `cargo check --bin runenote` must stay at **0 warnings**.
- `cargo clippy --bin runenote` is recorded, not enforced (0.2.x baseline: 47 warnings); don't add new ones.
- Version is `0.5.1` (see `CHANGELOG.md`); `THIRD_PARTY_LICENSES.md` must match `Cargo.lock`
  (`./scripts/gen_third_party_licenses.sh --check`).

## Ground rules

- Toolchain is pinned in `rust-toolchain.toml` (`1.99.1`); Rune / Rune Kit are pinned to one rev in `Cargo.toml` — don't bump dependencies casually.
- Single crate, `#![deny(unsafe_code)]`, no Electron / Node / WebView — UI is `rune` + `rune-kit` only.
- Never commit API keys, tokens, personal configs, or `target/` artifacts.
- Keep commits small and focused; update `CHANGELOG.md` for user-visible changes.
- Tests: module unit tests + `src/acceptance_tests.rs` (mock servers in `tests/`); real-network smoke tests are `#[ignore]`.
- Headless screenshots work in **debug** builds only:
  `cargo run -- --vault fixtures/vault --scene home --snap out/01-home.png`
  (v0.1 scenes: `home`, `preview`, `light`, `palette`, `settings`, `ai`, `mcp`, `skills`,
  `sync-settings`, `search`, `daily`; v0.2 scenes: `keys-help`, `focus-mode`,
  `search-empty`; plugin framework scene: `plugins` — all 15 are rendered by
  `scripts/run-acceptance.sh`).
- Formatting config lives in `rustfmt.toml` / `.editorconfig`; `cargo fmt --check` is not a
  CI gate, and lanes must not reformat shared files (`src/state.rs`, `src/view/settings.rs`).
- CI (`.github/workflows/ci.yml`): `test` (check + test + license freshness), `clippy`
  (records the warning count, `continue-on-error`), `windows` (windows-latest x64 build/check).
- Release: bump `Cargo.toml` `version` (plus the `runenote` entry in `Cargo.lock`, or
  `cargo metadata --locked` will complain), regenerate `THIRD_PARTY_LICENSES.md`, commit,
  push tag `vX.Y.Z` (or run the `release` workflow manually).
  It builds linux-x64 / macos-arm64 / windows-x64 + `checksums.txt` + `latest.json` as a GitHub Release.
  The updater manifest format and default `update.url` are documented in README §8.
- Linux release builds are pinned to `ubuntu-22.04` (glibc 2.35) on purpose, so `linux-x64` assets also run on Debian 12+/Ubuntu 22.04+/older servers (v0.2.1's `ubuntu-latest` build needed glibc 2.43 and failed on Debian 13). Do not switch back casually.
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
- `src/hub.rs` — `runenote serve` sync hub: headless HTTP + SSE, `/health` open, rest Bearer-token
  guarded, `.runenote/state.json` + `history/<seq>/` snapshots; protocol in `docs/serve-hub.md`.
- `src/log.rs` — `app_dir/runenote.log` (1 MB rolling), redacts `api_key`/tokens, panic hook +
  one startup line per launch.
- `src/instance.rs` — single-instance file lock on `app_dir`; a second launch exits and reports
  the owning pid.
- `src/plugins.rs` — plugin host (manifest v1, `plugins list|validate|test|enable|disable|run`, `publish`, subprocess JSON stdio, output cap/timeout, `plugin-data` config).
- `src/templates.rs` — AI-first frontmatter `kind`, 9 built-in templates, template discovery/rendering, `runenote template list|show|new`.
- `src/update.rs` — portable self-update: manifest, sha256 download, `bin/current|previous|ignored` pointers.
- `src/main.rs` — CLI (`--version`, `--help`, `--vault`, `serve`, `init`, `template`, `plugins`, `publish`), window setup.
- `src/init.rs` — idempotent `runenote init` (vault/templates/default config); app icon is `assets/icon.png` (Kubai `book-sparkle`, MIT) set via `rune::set_app_icon`.
- Reference docs: `docs/serve-hub.md` (serve protocol, data format, extension points),
  `docs/PLUGIN-FRAMEWORK-PLAN-2026-12-19.md` (plugin v1 protocol & roadmap), `docs/recipes/`
  (recipes: competitor analysis, change ledger, incident review); reference plugins in
  `examples/plugins/`, fixtures in `fixtures/plugins/`.

## Pre-push guardrails & AI-surface discipline (Darkline-inspired, 2026-12-20)

- Run `./scripts/guardrails.sh` before committing/pushing (fast, no compile: version / test-count / unsafe / plans / whitespace). CI keeps the slow gates.
- Put deferred work in `docs/plans.md` as one line: what / why deferred / date / revisit condition.
- When a CLI command is exposed to MCP/agents, generate the MCP input schema from the same clap/command definitions (single source, no drift), and enforce a `--root` directory boundary, a 16 MiB result cap, bounded workers, and untrusted-note content framing (top warning + `_meta.untrustedContent`).
- Prefer tests that protect real regressions: security findings (failing test first), key end-to-end paths, and actual bugs.

## Good next steps (pick something small and verifiable)

- README "Known limitations": sync deletion propagation / conflict policy, MCP tool execution, AI selection-level actions,
  i18n, large-vault performance benchmarks, settings UI for sidebar drag, mac x64 build, etc.
- Always add a test and update `CHANGELOG.md`; verify with `cargo check` (0 warnings) + `cargo test`.
- Final report in three lines: what changed / how it was verified / what's left.
