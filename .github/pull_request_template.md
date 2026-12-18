## What changed

<!-- One or two sentences. Link the issue or the CHANGELOG line it belongs to. -->

Fixes #

## How it was verified

<!-- Commands you actually ran, plus what you saw. Screenshots for UI changes. -->

- [ ] `cargo check --bin runenote` → **0 warnings**
- [ ] `cargo test --bin runenote` → all passed (list the new test names below)
- [ ] `./scripts/run-acceptance.sh` (UI / screenshot / mock-server changes)
- [ ] Not run — why: 

## Checklist

- [ ] New behaviour has a unit test (module `#[cfg(test)]` or `src/acceptance_tests.rs`)
- [ ] `CHANGELOG.md` updated for user-visible changes
- [ ] `README.md` / `README.en.md` updated when features, hotkeys or `config.json` keys changed
- [ ] No new dependency, and the pinned Rune rev in `Cargo.toml` is untouched
- [ ] No `unsafe`, still a single crate, no Electron / WebView / Node
- [ ] No secrets, tokens, personal paths or `target/` artifacts in the diff
- [ ] `THIRD_PARTY_LICENSES.md` regenerated if `Cargo.toml` / `Cargo.lock` changed
      (`./scripts/gen_third_party_licenses.sh`)
- [ ] Screenshots regenerated if a headless scene changed (`out/*.png`)

## Notes for the reviewer

<!-- Risk, follow-ups, anything you deliberately left out. -->
