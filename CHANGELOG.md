# Changelog

## v0.2.0 (in progress)

- **Sync hub (`runenote serve`)**: the same binary now ships a windowless sync hub —
  `runenote serve --bind 127.0.0.1:8787 --data <dir> --token <token>` (token also via
  `RUNENOTE_HUB_TOKEN`). Authoritative `seq` change log in `<data>/.runenote/state.json`,
  per-seq history snapshots in `<data>/.runenote/history/<seq>/`, Bearer-token auth on
  `/api/*` + `/events` (`/health` stays open), and a `GET /events?since=<seq>` SSE stream.
  Settings → 同步 gained **Hub URL / Hub Token / 传播删除**: a non-empty `sync.hub_url`
  switches sync to Hub mode (delta pull by `seq`, sha-based push, `*.conflict-*` copies,
  deletions conservative unless `sync.hub_delete` is on) while the S3 path is unchanged.
  Protocol and client rules: `docs/serve-hub.md`.

## v0.1.2 — 2026-12-18

Pre-publish demo polish:

- AI: `max_tokens` is configurable (config.json + Settings → AI, default 4096);
  default AI base URL/model are now neutral (`https://api.openai.com/v1`, `gpt-4o-mini`).
- MCP: unknown fields in `mcp.json` (e.g. `type`, `url`, `headers`) are preserved on save;
  failed connection tests now include the last 5 stderr lines.
- Skills: frontmatter block scalars (`>` / `|`) parse into full descriptions; `skills/<slug>/SKILL.md`
  folders are scanned and edited in place alongside flat `skills/*.md`.
- Sync: `*.conflict-*` copies are no longer synced.
- Performance: note bodies are cached by mtime+size for search/backlinks; body search is debounced 150ms.
- UI: sidebar widths read from `config.json` (`left_width` / `right_width`).
- Updates: default update URL points at GitHub Releases `latest.json`; the startup check now
  fires from app init instead of waiting for a rendered frame (works when the window is hidden).
- CLI: `--version` / `-V` and `--help` / `-h`.
- First-run vault notes now document where to customize config, MCP and skills.

## v0.1.1 — 2026-12-18

- Bumped version; release workflow builds linux-x64, macos-arm64 and windows-x64 binaries plus
  `latest.json` and `checksums.txt`; private R2 mirror for automatic updates.

## v0.1.0 — 2026-12-18

- First demo release: Markdown editor with preview, search, backlinks, daily notes, AI panel
  (SSE streaming), MCP manager, skill manager, S3-compatible sync, Telegram notifications,
  Git auto-commit, portable self-update.
