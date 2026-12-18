#!/usr/bin/env python3
"""Pack RuneNote release assets, checksums.txt and latest.json for the portable updater.

Example (inside a release workflow):

    python3 scripts/pack_release.py --version 0.2.0 \
      --verify-cargo Cargo.toml \
      --base-url https://github.com/OWNER/REPO/releases/download/v0.2.0 \
      --out dist \
      --asset linux-x64=target/release/runenote \
      --asset macos-arm64=target/release/runenote \
      --asset windows-x64=target/release/runenote.exe

Outputs in --out:
  runenote-<ver>-<platform>[.exe]   renamed binary (chmod 755 on Unix)
  checksums.txt                     "<sha256>  <filename>" lines
  latest.json                       UpdateManifest compatible with src/update.rs:
                                    {"releases":[{"version","notes","assets":{platform:{url,sha256}}}]}
"""

import argparse
import hashlib
import json
import os
import re
import shutil
import sys

PLATFORMS = ("linux-x64", "linux-arm64", "macos-arm64", "macos-x64", "windows-x64")


def parse_cargo_version(path: str) -> str:
    text = open(path, encoding="utf-8").read()
    m = re.search(r'(?m)^version\s*=\s*"([^"]+)"', text)
    if not m:
        raise SystemExit(f"could not read package version from {path}")
    return m.group(1)


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--version", required=True)
    ap.add_argument("--base-url", required=True, help="URL prefix where the renamed binaries will be downloadable")
    ap.add_argument("--out", default="dist")
    ap.add_argument("--notes-file")
    ap.add_argument("--asset", action="append", default=[], metavar="PLATFORM=PATH")
    ap.add_argument("--verify-cargo", metavar="Cargo.toml")
    args = ap.parse_args()

    version = args.version.strip().lstrip("v")
    if not version:
        raise SystemExit("empty --version")

    if args.verify_cargo:
        cargo_version = parse_cargo_version(args.verify_cargo)
        if cargo_version != version:
            raise SystemExit(
                f"version mismatch: --version {version} vs {args.verify_cargo} {cargo_version}"
            )

    notes = ""
    if args.notes_file and os.path.isfile(args.notes_file):
        notes = open(args.notes_file, encoding="utf-8").read().strip()

    os.makedirs(args.out, exist_ok=True)
    manifest_assets = {}
    checksum_lines = []

    for spec in args.asset:
        platform, _, src = spec.partition("=")
        if platform not in PLATFORMS:
            raise SystemExit(f"unknown platform {platform!r}; expected one of {PLATFORMS}")
        if not src or not os.path.isfile(src):
            raise SystemExit(f"missing binary for {platform}: {src!r}")
        ext = ".exe" if platform.startswith("windows") else ""
        name = f"runenote-{version}-{platform}{ext}"
        dst = os.path.join(args.out, name)
        shutil.copyfile(src, dst)
        if os.name != "nt":
            os.chmod(dst, 0o755)
        sha = hashlib.sha256(open(dst, "rb").read()).hexdigest()
        manifest_assets[platform] = {
            "url": args.base_url.rstrip("/") + "/" + name,
            "sha256": sha,
        }
        checksum_lines.append(f"{sha}  {name}")

    if not manifest_assets:
        raise SystemExit("no --asset given")

    latest = {"releases": [{"version": version, "notes": notes, "assets": manifest_assets}]}
    with open(os.path.join(args.out, "latest.json"), "w", encoding="utf-8") as f:
        json.dump(latest, f, ensure_ascii=False, indent=2)
        f.write("\n")
    with open(os.path.join(args.out, "checksums.txt"), "w", encoding="utf-8") as f:
        f.write("\n".join(checksum_lines) + "\n")

    print("packed:")
    for line in checksum_lines:
        print(" ", line)
    print(f"  latest.json (version {version}, {len(manifest_assets)} platform(s))")
    return 0


if __name__ == "__main__":
    sys.exit(main())
