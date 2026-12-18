# RuneNote

An Obsidian-style local-first Markdown notes app, built in Rust on
[Rune](https://github.com/anomalyco/rune) — a plain-`.md` vault, a Markdown editor with a
live preview, an AI panel, an MCP server manager, a skill manager, S3-compatible two-way
sync, Telegram notifications and optional Git auto-commit.

| Home | AI panel |
| --- | --- |
| ![Home](out/01-home.png) | ![AI panel](out/05-ai.png) |

More screenshots: [`out/`](out/) (11 headless acceptance captures — preview, command
palette, settings, MCP manager, skill manager, light theme, sync settings, body search,
daily note).

## Features

- **Obsidian-style shell** — ribbon, file tree, multi-tab editor, right panel, status bar,
  command palette (`⌘K` / `Ctrl+K`), quick switcher (`⌘O`), daily note (`⌘D`), dark/light
  themes.
- **Plain Markdown vault** — reads/writes `.md` files as-is; YAML frontmatter is
  preserved byte-for-byte; `[[wikilinks]]` (and `[[target|alias]]`) open or create the
  target note; never touches `.obsidian/`. Delete moves notes to `.trash/<path>`.
- **Editing** — 2-second debounced autosave, save on tab switch / `⌘S` / window close,
  Markdown preview, title search plus body full-text search with line numbers and
  snippets, backlinks/outline.
- **AI panel** — OpenAI-compatible `/chat/completions` with SSE streaming; default
  prompts for Rewrite / Summarize / Translate; optional “attach current note” (truncated
  at 24 000 chars); enabled skills are appended to the system prompt; AI never writes
  files itself. Works with any OpenAI-compatible gateway (e.g. a local magpie, LiteLLM,
  Ollama, …). API errors surface as an error bubble; an empty key just shows a hint.
- **MCP manager** — CRUD on `mcp.json` (name, command, args, env); *test connection*
  spawns the stdio server and performs JSON-RPC `initialize` + `tools/list` with a 5 s
  timeout, showing tool names or an error. Session-only enable toggle (never written
  back); tools are not executed from RuneNote v0.1.
- **Skill manager** — `skills/*.md` files with `name` / `description` / `enabled`
  frontmatter; create, edit, save, toggle, delete; enabled skill bodies are injected into
  the AI system prompt.
- **S3-compatible sync** — self-implemented AWS SigV4 (no SDK); two-way sync of `.md`
  files over ListObjectsV2 / PUT / GET, skipping identical files; conflicting edits leave
  a `name.conflict-YYYYMMDD-HHMMSS.md` copy (local name untouched); deletions are never
  propagated; `sync-state.json` tracks last synced manifests. Tested against
  [SeaweedFS](https://github.com/seaweedfs/seaweedfs) S3; AWS known-vector unit tests pin
  the signer. Works with Cloudflare R2 / MinIO / S3 by setting `endpoint` + `region`.
- **Telegram notifications** — Bot API `sendMessage` for sync complete / sync failure /
  AI errors; “send current note” truncates at 3 900 chars with `…（已截断）`.
- **Git auto-commit** — when the vault itself is a git repository, saves trigger a
  debounced `git add -A && git commit -m "runenote: <note> <time>"` and the short SHA
  shows in the status bar. Disabled (and greyed out) for non-repo vaults.
- **Credential hygiene** — `config.json` / `mcp.json` are written with `0600` (owner-only)
  permissions on Unix; the UI shows secrets masked.

Not in v0.1 (on purpose): graph view, canvas, plugin system, mobile app, multi-vault
window, image/PDF embedding, Vim mode, MCP tool execution, AI file editing, encrypted
sync, deletion propagation.

## Quick start

Requirements: Rust `1.99.1` (pinned in [`rust-toolchain.toml`](rust-toolchain.toml));
Python 3 only for the optional acceptance/mock scripts. Rune and rune-kit are pulled
from GitHub at the rev pinned in `Cargo.toml`.

```bash
git clone <this repo> && cd runenote
cargo run --release --bin runenote                 # opens ~/Documents/RuneVault (created on first run)
cargo run --release -- --vault ~/my-notes          # or point at an existing folder of .md files

# try the demo vault (fixtures/vault) with the fixture config (AI points at a local mock)
RUNENOTE_APP_DIR=fixtures cargo run -- --vault fixtures/vault
```

The app data directory holds `config.json`, `mcp.json`, `skills/` and `sync-state.json`:

| OS | Default app dir |
| --- | --- |
| macOS | `~/Library/Application Support/RuneNote/` |
| Linux | `~/.config/runenote/` |
| Windows | `%APPDATA%\RuneNote\` |

Override with `RUNENOTE_APP_DIR`. Vault path precedence: `--vault <path>` (also
`--vault=<path>`) > `RUNENOTE_VAULT` env > `config.json` → `vault_path` > default vault.
Headless rendering: `runenote --vault fixtures/vault --scene home --snap out/01-home.png`
(scenes: `home`, `preview`, `light`, `palette`, `settings`, `ai`, `mcp`, `skills`,
`sync-settings`, `search`, `daily`).

### Configuration (`config.json`)

```json
{
  "vault_path": "~/Documents/RuneVault",
  "theme": "dark",
  "ai": { "base_url": "http://127.0.0.1:3435/v1", "api_key": "", "model": "deepseek-v4.1-flash" },
  "sync": {
    "enabled": false,
    "endpoint": "https://<account>.r2.cloudflarestorage.com",
    "region": "auto",
    "bucket": "my-runenote",
    "prefix": "runenote/",
    "access_key": "",
    "secret_key": ""
  },
  "notify": {
    "enabled": false, "bot_token": "", "chat_id": "",
    "on_sync": true, "on_sync_fail": true, "on_ai_error": false
  },
  "git": { "auto_commit": false },
  "autosave": true
}
```

Most of this is editable in Settings (`⌘,`): General, AI, Sync, Notify, Git, About.
`RUNENOTE_S3_ENDPOINT` overrides the S3 endpoint and `RUNENOTE_TG_API_BASE` overrides the
Telegram API base (used by the mock tests).

## Development

```bash
cargo check --bin runenote
cargo test --bin runenote                      # 93 tests (unit + end-to-end with Python mocks)
./scripts/run-acceptance.sh                    # mock servers + tests + 11 screenshots + secret scan
```

The acceptance script starts three Python stdlib mocks (`tests/mock_sse.py`,
`tests/mock_s3.py`, `tests/mock_tg.py`), runs the test suite, renders the 11 headless
screenshots via `--scene/--snap`, checks they are valid PNGs ≥ 60 KB, and scans `out/`
and `logs/` for plaintext credentials.

### Real-network smoke tests (ignored by default)

`src/smoke_tests.rs` carries three `#[ignore]` tests that exercise the real client code
paths when credentials are supplied:

```bash
# AI gateway: GET /models + streaming chat
RUNENOTE_SMOKE_AI_URL=http://192.168.1.214:3435/v1 RUNENOTE_SMOKE_AI_KEY=... \
RUNENOTE_SMOKE_AI_MODEL=bj-magpie/auto/deepseek-v4.1-flash \
  cargo test --bin runenote -- --ignored real_ai_gateway_smoke --nocapture

# S3-compatible storage: List/PUT/GET + a sync round (upload then skip)
RUNENOTE_SMOKE_S3_ENDPOINT=http://127.0.0.1:8333 RUNENOTE_SMOKE_S3_REGION=us-east-1 \
RUNENOTE_SMOKE_S3_BUCKET=runenote-smoke RUNENOTE_SMOKE_S3_PREFIX=smoke/ \
RUNENOTE_SMOKE_S3_ACCESS_KEY=... RUNENOTE_SMOKE_S3_SECRET_KEY=... \
  cargo test --bin runenote -- --ignored real_s3_smoke --nocapture

# Telegram: one sendMessage
RUNENOTE_SMOKE_TG_TOKEN=... RUNENOTE_SMOKE_TG_CHAT_ID=... \
  cargo test --bin runenote -- --ignored real_telegram_smoke --nocapture
```

All three were run against a real gateway (DeepSeek via magpie, reply `pong`),
SeaweedFS S3 (upload + skip) and the Telegram Bot API before the first public release.

### Layout

```
src/
  main.rs            entry: prewarm_gpu, window-close save, CJK font fallback
  app.rs             AppSpec, 11 headless scenes, poll loop (autosave/git/AI/sync/MCP/notify)
  state.rs           Config/Tab/AI/Sync/Git/Search state and app actions, command table
  vault.rs           vault scan, note IO, byte-exact frontmatter, wikilinks, trash
  search.rs          title fuzzy filter + body full-text search (line/snippet)
  daily.rs           daily note path + template rendering
  ai.rs              prompt assembly, SSE parsing, streaming thread, /models test
  mcp.rs             mcp.json IO + stdio JSON-RPC connection test (5 s timeout)
  skills.rs          skills/*.md scan/save/delete + system-prompt suffix
  sync.rs            SigV4, S3 client, sync decisions, conflict handling, manifest
  notify.rs          Telegram sendMessage, 3900-char truncation, event switches
  git.rs             repo detection, short sha, add -A && commit
  theme.rs           Obsidian dark/light tokens
  view/              root view, sidebar, editor, right panel, palette, settings, mcp, skills
  acceptance_tests.rs  13 end-to-end tests (mocks, headless Runtime, temp dirs)
  smoke_tests.rs    3 ignored real-network smoke tests (AI / S3 / Telegram)
tests/               mock_sse.py, mock_s3.py, mock_tg.py, mock_mcp.py (stdlib only)
scripts/             run-acceptance.sh, init-vault-git.sh
fixtures/            demo vault, skills, config, mcp.json (test doubles, no real secrets)
out/                 11 acceptance screenshots
```

## Provenance

Built as a one-shot agent-driven project from [`BRIEF.md`](BRIEF.md) (spec) and
[`REPORT.md`](REPORT.md) (delivery report with per-item acceptance evidence, trade-offs
and Rune gotchas).

## License

MIT — see [`LICENSE`](LICENSE). Rune itself is MIT-licensed (© Anomaly).
