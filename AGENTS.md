# AGENTS.md

This repository is a one-shot build of **RuneNote**.

- Read [`BRIEF.md`](BRIEF.md) first and follow it exactly. `BRIEF.md` is the source of truth for scope, acceptance, and the final report.
- Work in `main`; commit after each milestone (M1…M6) with a clear message. Do not rewrite history.
- Keep the app building at every commit (`cargo check`).
- Do not ask questions mid-run: when something is underspecified, pick the simpler path and note it in `REPORT.md` → "已知取舍".
- Run headless screenshots with `--vault fixtures/vault --scene <name> --snap out/<name>.png` — no display needed.
- Before you finish, re-read the §7 acceptance table in `BRIEF.md` and check every row against the actual output (not against your intent). Write the evidence into `REPORT.md`.
- Finish with: `REPORT.md`, `out/*.png`, all tests green, and a final commit.
