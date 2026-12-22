# Third-party licenses

RuneNote itself is licensed under **MIT** (see [LICENSE](LICENSE)). This file inventories every third-party crate that ends up in the build.

## How this file is produced

```bash
scripts/gen_third_party_licenses.sh           # regenerate this file
scripts/gen_third_party_licenses.sh --check   # fail if it is out of date
```

It is generated from `cargo metadata --format-version 1 --locked`, walking the `resolve` graph from the `runenote` crate so the list always matches `Cargo.lock`. The graph is **not** filtered by platform, so Linux-, macOS- and Windows-only dependencies are all listed. Output is sorted and contains no timestamps, so a re-run only produces a diff when dependencies actually change — `--check` is safe to use in CI.

The `License` column is the verbatim SPDX expression from each crate's `Cargo.toml` (`license` field). When a crate offers a choice (`A OR B`), RuneNote uses it under any of the listed licenses.

## Summary

- Root crate: `runenote 0.6.0`
- Third-party crates: **183**
- Distinct license expressions: 19

| License expression | Crates |
|---|---:|
| MIT OR Apache-2.0 | 73 |
| MIT | 65 |
| Unicode-3.0 | 18 |
| Apache-2.0 OR MIT | 6 |
| MIT/Apache-2.0 | 4 |
| BSD-2-Clause OR Apache-2.0 OR MIT | 2 |
| CDLA-Permissive-2.0 | 2 |
| ISC | 2 |
| (MIT OR Apache-2.0) AND Unicode-3.0 | 1 |
| Apache-2.0 AND ISC | 1 |
| Apache-2.0 OR ISC OR MIT | 1 |
| Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT | 1 |
| BSD-3-Clause | 1 |
| MIT AND BSD-3-Clause | 1 |
| MIT AND OFL-1.1 | 1 |
| MIT OR Apache-2.0 OR LGPL-2.1-or-later | 1 |
| MIT OR Apache-2.0 OR Zlib | 1 |
| Unlicense OR MIT | 1 |
| Zlib OR Apache-2.0 OR MIT | 1 |

Git dependencies (pinned, not from crates.io):

- `git anomalyco/rune @ 6751b5f` — 61 crates (Rune + Rune Kit framework crates)

## Crates

| Crate | Version | License | Source |
|---|---|---|---|
| `ahash` | 0.8.17 | MIT OR Apache-2.0 | crates.io |
| `android_system_properties` | 0.1.7 | MIT OR Apache-2.0 | crates.io |
| `autocfg` | 1.5.2 | Apache-2.0 OR MIT | crates.io |
| `base64` | 0.22.1 | MIT OR Apache-2.0 | crates.io |
| `bitflags` | 2.13.2 | MIT OR Apache-2.0 | crates.io |
| `block-buffer` | 0.10.4 | MIT OR Apache-2.0 | crates.io |
| `bumpalo` | 3.20.4 | MIT OR Apache-2.0 | crates.io |
| `bytemuck` | 1.25.2 | Zlib OR Apache-2.0 OR MIT | crates.io |
| `cc` | 1.14.0 | MIT OR Apache-2.0 | crates.io |
| `cfg-if` | 1.0.5 | MIT OR Apache-2.0 | crates.io |
| `chrono` | 0.4.46 | MIT OR Apache-2.0 | crates.io |
| `core-foundation-sys` | 0.8.7 | MIT OR Apache-2.0 | crates.io |
| `cpufeatures` | 0.2.17 | MIT OR Apache-2.0 | crates.io |
| `crypto-common` | 0.1.7 | MIT OR Apache-2.0 | crates.io |
| `digest` | 0.10.7 | MIT OR Apache-2.0 | crates.io |
| `displaydoc` | 0.2.7 | MIT OR Apache-2.0 | crates.io |
| `fallible-iterator` | 0.3.0 | MIT/Apache-2.0 | crates.io |
| `fallible-streaming-iterator` | 0.1.9 | MIT/Apache-2.0 | crates.io |
| `find-msvc-tools` | 0.1.18 | MIT OR Apache-2.0 | crates.io |
| `form_urlencoded` | 1.2.3 | MIT OR Apache-2.0 | crates.io |
| `futures-core` | 0.3.34 | MIT OR Apache-2.0 | crates.io |
| `futures-task` | 0.3.34 | MIT OR Apache-2.0 | crates.io |
| `futures-util` | 0.3.34 | MIT OR Apache-2.0 | crates.io |
| `generic-array` | 0.14.7 | MIT | crates.io |
| `getrandom` | 0.2.17 | MIT OR Apache-2.0 | crates.io |
| `getrandom` | 0.4.4 | MIT OR Apache-2.0 | crates.io |
| `hashbrown` | 0.14.5 | MIT OR Apache-2.0 | crates.io |
| `hashlink` | 0.9.1 | MIT OR Apache-2.0 | crates.io |
| `hmac` | 0.12.1 | MIT OR Apache-2.0 | crates.io |
| `iana-time-zone` | 0.1.65 | MIT OR Apache-2.0 | crates.io |
| `iana-time-zone-haiku` | 0.1.2 | MIT OR Apache-2.0 | crates.io |
| `icu_collections` | 2.4.0 | Unicode-3.0 | crates.io |
| `icu_locale_core` | 2.4.0 | Unicode-3.0 | crates.io |
| `icu_normalizer` | 2.4.0 | Unicode-3.0 | crates.io |
| `icu_normalizer_data` | 2.4.0 | Unicode-3.0 | crates.io |
| `icu_properties` | 2.4.0 | Unicode-3.0 | crates.io |
| `icu_properties_data` | 2.4.0 | Unicode-3.0 | crates.io |
| `icu_provider` | 2.4.0 | Unicode-3.0 | crates.io |
| `idna` | 1.1.0 | MIT OR Apache-2.0 | crates.io |
| `idna_adapter` | 1.2.2 | Apache-2.0 OR MIT | crates.io |
| `itoa` | 1.0.19 | MIT OR Apache-2.0 | crates.io |
| `js-sys` | 0.3.107 | MIT OR Apache-2.0 | crates.io |
| `libc` | 0.2.191 | MIT OR Apache-2.0 | crates.io |
| `libsqlite3-sys` | 0.30.1 | MIT | crates.io |
| `litemap` | 0.8.3 | Unicode-3.0 | crates.io |
| `log` | 0.4.35 | MIT OR Apache-2.0 | crates.io |
| `memchr` | 2.8.4 | Unlicense OR MIT | crates.io |
| `num-traits` | 0.2.19 | MIT OR Apache-2.0 | crates.io |
| `once_cell` | 1.21.4 | MIT OR Apache-2.0 | crates.io |
| `percent-encoding` | 2.3.2 | MIT OR Apache-2.0 | crates.io |
| `pin-project-lite` | 0.2.19 | Apache-2.0 OR MIT | crates.io |
| `pkg-config` | 0.3.34 | MIT OR Apache-2.0 | crates.io |
| `potential_utf` | 0.1.6 | Unicode-3.0 | crates.io |
| `proc-macro2` | 1.0.107 | MIT OR Apache-2.0 | crates.io |
| `procwatch` | 0.1.0 | MIT | git anomalyco/rune @ 6751b5f |
| `quote` | 1.0.47 | MIT OR Apache-2.0 | crates.io |
| `r-efi` | 7.2.0 | MIT OR Apache-2.0 OR LGPL-2.1-or-later | crates.io |
| `raw-window-handle` | 0.6.2 | MIT OR Apache-2.0 OR Zlib | crates.io |
| `ring` | 0.17.14 | Apache-2.0 AND ISC | crates.io |
| `rune` | 0.0.1 | MIT | git anomalyco/rune @ 6751b5f |
| `rune-a11y` | 0.0.1 | MIT | git anomalyco/rune @ 6751b5f |
| `rune-alloc` | 0.1.0 | MIT | git anomalyco/rune @ 6751b5f |
| `rune-brotli` | 0.1.0 | MIT | git anomalyco/rune @ 6751b5f |
| `rune-codecs` | 0.1.0 | MIT | git anomalyco/rune @ 6751b5f |
| `rune-core` | 0.0.1 | MIT | git anomalyco/rune @ 6751b5f |
| `rune-cpu-boot` | 0.0.1 | MIT | git anomalyco/rune @ 6751b5f |
| `rune-dbus` | 0.0.1 | MIT | git anomalyco/rune @ 6751b5f |
| `rune-deflate` | 0.1.0 | MIT | git anomalyco/rune @ 6751b5f |
| `rune-devtools` | 0.0.1 | MIT | git anomalyco/rune @ 6751b5f |
| `rune-edit` | 0.0.1 | MIT | git anomalyco/rune @ 6751b5f |
| `rune-el` | 0.0.1 | MIT | git anomalyco/rune @ 6751b5f |
| `rune-font` | 0.1.0 | MIT | git anomalyco/rune @ 6751b5f |
| `rune-gpu` | 0.0.1 | MIT | git anomalyco/rune @ 6751b5f |
| `rune-headless` | 0.0.1 | MIT | git anomalyco/rune @ 6751b5f |
| `rune-host` | 0.0.1 | MIT | git anomalyco/rune @ 6751b5f |
| `rune-hunspell` | 0.1.0 | MIT | git anomalyco/rune @ 6751b5f |
| `rune-image` | 0.0.1 | MIT | git anomalyco/rune @ 6751b5f |
| `rune-jpeg` | 0.1.0 | MIT | git anomalyco/rune @ 6751b5f |
| `rune-json` | 0.1.0 | MIT | git anomalyco/rune @ 6751b5f |
| `rune-justify` | 0.1.0 | MIT | git anomalyco/rune @ 6751b5f |
| `rune-kit` | 0.0.1 | MIT | git anomalyco/rune @ 6751b5f |
| `rune-kit-core` | 0.0.1 | MIT | git anomalyco/rune @ 6751b5f |
| `rune-layout` | 0.0.1 | MIT | git anomalyco/rune @ 6751b5f |
| `rune-markdown` | 0.1.0 | MIT | git anomalyco/rune @ 6751b5f |
| `rune-media-av` | 0.0.1 | MIT | git anomalyco/rune @ 6751b5f |
| `rune-media-surface` | 0.0.1 | MIT | git anomalyco/rune @ 6751b5f |
| `rune-motion` | 0.1.0 | MIT | git anomalyco/rune @ 6751b5f |
| `rune-objc` | 0.1.0 | MIT | git anomalyco/rune @ 6751b5f |
| `rune-paint` | 0.0.1 | MIT | git anomalyco/rune @ 6751b5f |
| `rune-present` | 0.0.1 | MIT | git anomalyco/rune @ 6751b5f |
| `rune-preview` | 0.0.1 | MIT | git anomalyco/rune @ 6751b5f |
| `rune-render-core` | 0.0.1 | MIT | git anomalyco/rune @ 6751b5f |
| `rune-render-fx` | 0.0.1 | MIT | git anomalyco/rune @ 6751b5f |
| `rune-runtime` | 0.0.1 | MIT | git anomalyco/rune @ 6751b5f |
| `rune-runtime-a11y` | 0.0.1 | MIT | git anomalyco/rune @ 6751b5f |
| `rune-runtime-paint` | 0.0.1 | MIT | git anomalyco/rune @ 6751b5f |
| `rune-shape` | 0.0.1 | MIT | git anomalyco/rune @ 6751b5f |
| `rune-shell` | 0.0.1 | MIT | git anomalyco/rune @ 6751b5f |
| `rune-spell` | 0.0.1 | MIT | git anomalyco/rune @ 6751b5f |
| `rune-staging` | 0.0.1 | MIT | git anomalyco/rune @ 6751b5f |
| `rune-svg` | 0.0.1 | MIT AND BSD-3-Clause | git anomalyco/rune @ 6751b5f |
| `rune-text` | 0.0.1 | MIT | git anomalyco/rune @ 6751b5f |
| `rune-text-fonts` | 0.0.1 | MIT AND OFL-1.1 | git anomalyco/rune @ 6751b5f |
| `rune-text-raster` | 0.0.1 | MIT | git anomalyco/rune @ 6751b5f |
| `rune-text-types` | 0.0.1 | MIT | git anomalyco/rune @ 6751b5f |
| `rune-time` | 0.1.0 | MIT | git anomalyco/rune @ 6751b5f |
| `rune-transfer` | 0.0.1 | MIT | git anomalyco/rune @ 6751b5f |
| `rune-unicode` | 0.1.0 | MIT | git anomalyco/rune @ 6751b5f |
| `rune-unix` | 0.1.0 | MIT | git anomalyco/rune @ 6751b5f |
| `rune-vector` | 0.0.1 | MIT | git anomalyco/rune @ 6751b5f |
| `rune-vk-ffi` | 0.0.1 | MIT | git anomalyco/rune @ 6751b5f |
| `rune-wayland` | 0.0.1 | MIT | git anomalyco/rune @ 6751b5f |
| `rune-webp` | 0.1.0 | MIT | git anomalyco/rune @ 6751b5f |
| `rune-wgsl` | 0.0.1 | MIT | git anomalyco/rune @ 6751b5f |
| `rune-win-com` | 0.0.1 | MIT | git anomalyco/rune @ 6751b5f |
| `rune-win32` | 0.1.0 | MIT | git anomalyco/rune @ 6751b5f |
| `rune-window` | 0.0.1 | MIT | git anomalyco/rune @ 6751b5f |
| `rune-x11` | 0.0.1 | MIT | git anomalyco/rune @ 6751b5f |
| `rune-xkb` | 0.1.0 | MIT | git anomalyco/rune @ 6751b5f |
| `rusqlite` | 0.32.1 | MIT | crates.io |
| `rustls` | 0.23.49 | Apache-2.0 OR ISC OR MIT | crates.io |
| `rustls-pki-types` | 1.16.0 | MIT OR Apache-2.0 | crates.io |
| `rustls-webpki` | 0.103.17 | ISC | crates.io |
| `rustversion` | 1.0.23 | MIT OR Apache-2.0 | crates.io |
| `serde` | 1.0.230 | MIT OR Apache-2.0 | crates.io |
| `serde_core` | 1.0.230 | MIT OR Apache-2.0 | crates.io |
| `serde_derive` | 1.0.230 | MIT OR Apache-2.0 | crates.io |
| `serde_json` | 1.0.157 | MIT OR Apache-2.0 | crates.io |
| `sha2` | 0.10.9 | MIT OR Apache-2.0 | crates.io |
| `shlex` | 2.0.1 | MIT OR Apache-2.0 | crates.io |
| `slab` | 0.4.12 | MIT | crates.io |
| `smallvec` | 1.16.6 | MIT OR Apache-2.0 | crates.io |
| `stable_deref_trait` | 1.2.1 | MIT OR Apache-2.0 | crates.io |
| `subtle` | 2.6.1 | BSD-3-Clause | crates.io |
| `syn` | 2.0.119 | MIT OR Apache-2.0 | crates.io |
| `syn` | 3.0.10 | MIT OR Apache-2.0 | crates.io |
| `synstructure` | 0.14.0 | MIT | crates.io |
| `tinystr` | 0.8.5 | Unicode-3.0 | crates.io |
| `typenum` | 1.20.1 | MIT OR Apache-2.0 | crates.io |
| `unicode-ident` | 1.0.27 | (MIT OR Apache-2.0) AND Unicode-3.0 | crates.io |
| `untrusted` | 0.9.0 | ISC | crates.io |
| `ureq` | 2.12.1 | MIT OR Apache-2.0 | crates.io |
| `url` | 2.5.9 | MIT OR Apache-2.0 | crates.io |
| `utf8_iter` | 1.1.0 | Apache-2.0 OR MIT | crates.io |
| `utf_types` | 1.0.0 | Apache-2.0 OR MIT | crates.io |
| `vcpkg` | 0.2.15 | MIT/Apache-2.0 | crates.io |
| `version_check` | 0.9.5 | MIT/Apache-2.0 | crates.io |
| `wasi` | 0.11.1+wasi-snapshot-preview1 | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT | crates.io |
| `wasm-bindgen` | 0.2.130 | MIT OR Apache-2.0 | crates.io |
| `wasm-bindgen-macro` | 0.2.130 | MIT OR Apache-2.0 | crates.io |
| `wasm-bindgen-macro-support` | 0.2.130 | MIT OR Apache-2.0 | crates.io |
| `wasm-bindgen-shared` | 0.2.130 | MIT OR Apache-2.0 | crates.io |
| `web-sys` | 0.3.107 | MIT OR Apache-2.0 | crates.io |
| `webpki-roots` | 0.26.11 | CDLA-Permissive-2.0 | crates.io |
| `webpki-roots` | 1.0.12 | CDLA-Permissive-2.0 | crates.io |
| `windows-core` | 0.62.2 | MIT OR Apache-2.0 | crates.io |
| `windows-implement` | 0.60.2 | MIT OR Apache-2.0 | crates.io |
| `windows-interface` | 0.59.3 | MIT OR Apache-2.0 | crates.io |
| `windows-link` | 0.2.1 | MIT OR Apache-2.0 | crates.io |
| `windows-result` | 0.4.1 | MIT OR Apache-2.0 | crates.io |
| `windows-strings` | 0.5.1 | MIT OR Apache-2.0 | crates.io |
| `windows-sys` | 0.52.0 | MIT OR Apache-2.0 | crates.io |
| `windows-targets` | 0.52.6 | MIT OR Apache-2.0 | crates.io |
| `windows_aarch64_gnullvm` | 0.52.6 | MIT OR Apache-2.0 | crates.io |
| `windows_aarch64_msvc` | 0.52.6 | MIT OR Apache-2.0 | crates.io |
| `windows_i686_gnu` | 0.52.6 | MIT OR Apache-2.0 | crates.io |
| `windows_i686_gnullvm` | 0.52.6 | MIT OR Apache-2.0 | crates.io |
| `windows_i686_msvc` | 0.52.6 | MIT OR Apache-2.0 | crates.io |
| `windows_x86_64_gnu` | 0.52.6 | MIT OR Apache-2.0 | crates.io |
| `windows_x86_64_gnullvm` | 0.52.6 | MIT OR Apache-2.0 | crates.io |
| `windows_x86_64_msvc` | 0.52.6 | MIT OR Apache-2.0 | crates.io |
| `writeable` | 0.6.4 | Unicode-3.0 | crates.io |
| `yoke` | 0.8.4 | Unicode-3.0 | crates.io |
| `yoke-derive` | 0.8.4 | Unicode-3.0 | crates.io |
| `zerocopy` | 0.8.66 | BSD-2-Clause OR Apache-2.0 OR MIT | crates.io |
| `zerocopy-derive` | 0.8.66 | BSD-2-Clause OR Apache-2.0 OR MIT | crates.io |
| `zerofrom` | 0.1.8 | Unicode-3.0 | crates.io |
| `zerofrom-derive` | 0.1.8 | Unicode-3.0 | crates.io |
| `zeroize` | 1.9.2 | Apache-2.0 OR MIT | crates.io |
| `zerotrie` | 0.2.5 | Unicode-3.0 | crates.io |
| `zerovec` | 0.11.9 | Unicode-3.0 | crates.io |
| `zerovec-derive` | 0.11.7 | Unicode-3.0 | crates.io |
| `zmij` | 1.0.23 | MIT | crates.io |

## Where the full license texts live

This file is an inventory, not the license texts themselves. Each crate ships its own `LICENSE`/`LICENSE-*` file, and they are all present locally once the dependencies are fetched:

- crates.io packages: `~/.cargo/registry/src/<registry>/<crate>-<version>/`
- git packages (Rune / Rune Kit): `~/.cargo/git/checkouts/`

Referencing the upstream license files keeps this document short and avoids reproducing texts incorrectly. If you redistribute a binary built from this repo, ship these texts (and the MIT `LICENSE` for RuneNote) alongside it.

If `scripts/gen_third_party_licenses.sh` ever fails with `no license field for <crate>`, that crate is missing SPDX metadata: check its license by hand, record the finding here, and file an upstream issue. Do not silently drop the crate from the inventory.
