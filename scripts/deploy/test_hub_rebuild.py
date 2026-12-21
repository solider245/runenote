#!/usr/bin/env python3
"""Integration test for hub-rebuild.py using a real `runenote serve` hub.

No production paths are touched: everything lives in one temp directory with
random free ports.

  RUNENOTE_BIN=/path/to/runenote python3 scripts/deploy/test_hub_rebuild.py

Without RUNENOTE_BIN it uses target/debug/runenote (building it if missing).
"""

import http.client
import json
import os
import random
import shutil
import socket
import string
import subprocess
import sys
import tempfile
import time
import urllib.parse
from pathlib import Path

HERE = Path(__file__).resolve().parent
REBUILD = HERE / "hub-rebuild.py"
WORKTREE = HERE.parent.parent
PASS = 0


def ok(msg):
    global PASS
    PASS += 1
    print(f"PASS {msg}", flush=True)


def fail(msg):
    print(f"FAIL {msg}", flush=True)
    sys.exit(1)


def free_port():
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


def wait_health(port, timeout=20):
    deadline = time.time() + timeout
    while time.time() < deadline:
        try:
            c = http.client.HTTPConnection("127.0.0.1", port, timeout=2)
            c.request("GET", "/health")
            r = c.getresponse()
            body = json.loads(r.read())
            c.close()
            if body.get("ok"):
                return body
        except OSError:
            pass
        time.sleep(0.2)
    return None


def binary():
    b = os.environ.get("RUNENOTE_BIN")
    if b:
        return b
    b = WORKTREE / "target" / "debug" / "runenote"
    if not b.exists():
        env = dict(os.environ)
        env.setdefault("RUSTUP_TOOLCHAIN", "1.99.1")
        env.setdefault("CARGO_TARGET_DIR", str(WORKTREE / "target"))
        r = subprocess.run(["cargo", "build", "--bin", "runenote"], cwd=WORKTREE, env=env)
        if r.returncode != 0:
            fail("cargo build --bin runenote")
    return str(b)


class Hub:
    def __init__(self, binary, data, token, port):
        self.binary, self.data, self.token, self.port = binary, data, token, port
        self.proc = None

    def start(self):
        log = open(Path(self.data).parent / f"hub-{self.port}.log", "ab")
        self.proc = subprocess.Popen(
            [self.binary, "serve", "--bind", f"127.0.0.1:{self.port}",
             "--data", self.data, "--token-file", self.token],
            stdout=log, stderr=log, stdin=subprocess.DEVNULL)
        h = wait_health(self.port)
        if not h:
            fail(f"hub did not start on {self.port}")
        return h

    def stop(self):
        if self.proc and self.proc.poll() is None:
            self.proc.terminate()
            try:
                self.proc.wait(timeout=10)
            except subprocess.TimeoutExpired:
                self.proc.kill()

    def put(self, rel, body):
        c = http.client.HTTPConnection("127.0.0.1", self.port, timeout=10)
        tok = Path(self.token).read_text().strip()
        c.request("PUT", f"/api/note?path={urllib.parse.quote(rel, safe='/')}",
                  body=body, headers={"Authorization": f"Bearer {tok}"})
        r = c.getresponse()
        r.read()
        c.close()
        if r.status != 200:
            fail(f"fixture PUT {rel}: HTTP {r.status}")


def run_rebuild(args, expect=0):
    r = subprocess.run([sys.executable, str(REBUILD), *args],
                       capture_output=True, text=True)
    if expect == 0 and r.returncode != 0:
        print(r.stdout)
        print(r.stderr, file=sys.stderr)
        fail(f"hub-rebuild.py {' '.join(args)}")
    if expect != 0 and r.returncode == 0:
        fail(f"hub-rebuild.py {' '.join(args)} should have failed")
    return r


def main():
    binary_path = binary()
    root = Path(tempfile.mkdtemp(prefix="hub-rebuild-test."))
    try:
        source = root / "vault"
        files = {}
        names = ["欢迎.md", "empty.md", "a/b/deep note.md", "01-工作 (Work)/周报 2026.md",
                 "unicode-中文-😀.md"]
        for i in range(25):
            names.append(f"bulk/{i:02d}-{''.join(random.choices(string.ascii_lowercase, k=6))}.md")
        for i, name in enumerate(names):
            p = source / name
            p.parent.mkdir(parents=True, exist_ok=True)
            body = "" if name == "empty.md" else f"# note {i}\n\ncontent {i} 中文\n"
            p.write_text(body, encoding="utf-8")
            files[name] = body

        data_root = root / "hub-root"
        data = data_root / "hub"
        bin_dir = data_root / "bin"
        bin_dir.mkdir(parents=True)
        os.symlink(binary_path, bin_dir / "runenote")
        token = data_root / "hub.token"
        token.write_text("t" * 64 + "\n")
        token.chmod(0o600)

        # Old hub data: a real hub with one marker note, so a rollback restores it.
        old_port = free_port()
        data.mkdir()
        old_hub = Hub(binary_path, str(data), str(token), old_port)
        old_hub.start()
        old_hub.put("old-marker.md", "old mixed data\n")
        old_hub.stop()
        old_hub.stop()

        port, staging = free_port(), free_port()
        common = ["--source", str(source), "--data-root", str(data_root),
                  "--backup-dir", str(root / "backups"), "--binary", str(bin_dir / "runenote"),
                  "--token-file", str(token), "--port", str(port),
                  "--staging-port", str(staging), "--expect", str(len(files)),
                  "--no-service"]

        # 1. dry-run changes nothing
        r = run_rebuild(common)
        if "dry-run" not in r.stdout:
            fail("dry-run banner missing")
        if not (data / "old-marker.md").exists():
            fail("dry-run touched the hub data")
        if (root / "backups").exists():
            fail("dry-run created a backup")
        ok("dry-run makes no changes")

        # 2. apply: clean mirror + backup + old dir kept
        r = run_rebuild(common + ["--apply"])
        old_dirs = list(data_root.glob("hub-old-*"))
        if len(old_dirs) != 1:
            fail(f"expected one hub-old dir, got {old_dirs}")
        backups = list((root / "backups").glob("runenote-hub-*-pre-rebuild.tar.gz"))
        if len(backups) != 1:
            fail("backup archive missing")
        check = subprocess.run(["tar", "-tzf", str(backups[0])], capture_output=True, text=True)
        if "old-marker.md" not in check.stdout:
            fail("backup does not contain the old marker note")
        report = json.loads((next(data_root.glob("rebuild-*/report.json"))).read_text())
        if not report.get("ok") or report.get("health", {}).get("notes") != len(files):
            fail(f"report not ok: {report}")
        # the swapped-in hub is a clean mirror
        p = free_port()
        h = Hub(binary_path, str(data), str(token), p)
        health = h.start()
        h.stop()
        if health.get("notes") != len(files):
            fail(f"clean hub notes={health.get('notes')} != {len(files)}")
        if (data / "old-marker.md").exists():
            fail("old marker survived the rebuild")
        ok(f"apply builds a clean {len(files)}-note hub, backs up and keeps the old dir")

        # 3. rollback restores the old hub
        rollback_port = free_port()
        run_rebuild(["--rollback-from", str(old_dirs[0]), "--data-root", str(data_root),
                     "--backup-dir", str(root / "backups"), "--binary", str(bin_dir / "runenote"),
                     "--token-file", str(token), "--port", str(rollback_port),
                     "--no-service", "--apply"])
        p = free_port()
        h = Hub(binary_path, str(data), str(token), p)
        health = h.start()
        h.stop()
        if health.get("notes") != 1 or not (data / "old-marker.md").exists():
            fail(f"rollback did not restore old data: {health}")
        ok("rollback puts the old hub back")

        # 4. a count mismatch refuses to apply and changes nothing
        before = sorted(x.name for x in data.iterdir())
        r = run_rebuild(["--source", str(source), "--data-root", str(data_root),
                         "--backup-dir", str(root / "backups"), "--binary", str(bin_dir / "runenote"),
                         "--token-file", str(token), "--port", str(port),
                         "--staging-port", str(staging), "--expect", "999", "--no-service",
                         "--apply"], expect=1)
        if sorted(x.name for x in data.iterdir()) != before:
            fail("failed apply changed the hub")
        ok("count mismatch refuses to apply and leaves the hub untouched")
    finally:
        shutil.rmtree(root, ignore_errors=True)
    print(f"\nALL PASS ({PASS} checks)")


if __name__ == "__main__":
    main()
