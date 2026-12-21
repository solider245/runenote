#!/usr/bin/env python3
"""Rebuild a RuneNote Hub data directory as a clean mirror of a Markdown vault.

Why: the production hub accumulated mixed test notes over many versions. The
hub does not index arbitrary files dropped into its data directory (it only
trusts `.runenote/state.json` + `journal.log`), so a clean mirror is built by
pushing every `.md` file through `PUT /api/note` into a fresh hub instance.

Every run is a dry-run unless --apply is given.

  hub-rebuild.py                     # dry-run against the defaults
  hub-rebuild.py --apply             # backup, rebuild, swap, restart, verify
  hub-rebuild.py --rollback-from DIR # put an old hub data dir back

Apply sequence (all reversible):
  1. preflight: source exists, vault-relative paths are hub-safe, binary and
     token file are readable, expected note count matches
  2. back up the live hub data dir to BACKUP_DIR (tar.gz + sha256 + meta)
  3. start a throwaway hub on 127.0.0.1:STAGING_PORT over an empty data dir
     with the same token file, push every note, verify /health
  4. stop the production service, move DATA to DATA-old-<ts>, move the clean
     dir into place
  5. optionally rewrite the service --bind (backing up the unit file),
     daemon-reload, start, verify /health + a few note bodies
  6. on any failure after the swap, move the old dir back and restart

It never touches hub.token, the binary, or user notes outside the hub data
directory.
"""

import argparse
import hashlib
import http.client
import json
import os
import re
import shutil
import signal
import socket
import subprocess
import sys
import tarfile
import tempfile
import time
import urllib.parse
from datetime import datetime

DEFAULT_SOURCE = "/vol2/1000/notes/Obsidian"
DEFAULT_DATA_ROOT = "/vol2/1000/runenote-hub"
DEFAULT_BACKUP_DIR = "/vol2/1000/runenote-hub-backups"
DEFAULT_PORT = 8787
DEFAULT_BIND = "0.0.0.0"
DEFAULT_SERVICE = "runenote-hub.service"
DEFAULT_EXPECT = 8128

PROG = "hub-rebuild"


def info(msg):
    print(msg, flush=True)


def warn(msg):
    print(f"{PROG}: warning: {msg}", file=sys.stderr, flush=True)


def die(msg, code=1):
    print(f"{PROG}: error: {msg}", file=sys.stderr, flush=True)
    sys.exit(code)


def stamp():
    return datetime.now().strftime("%Y%m%d-%H%M%S")


def human(n):
    for unit in ("B", "KiB", "MiB", "GiB", "TiB"):
        if n < 1024 or unit == "TiB":
            return f"{n:.0f}{unit}" if unit == "B" else f"{n:.1f}{unit}"
        n /= 1024.0


def norm(p):
    return os.path.realpath(os.path.abspath(p))


def unique_path(base):
    if not os.path.exists(base):
        return base
    n = 1
    while os.path.exists(f"{base}-{n}"):
        n += 1
    return f"{base}-{n}"


# ---------------------------------------------------------------------------
# vault scan + path validation (mirrors src/hub.rs::safe_hub_rel for notes)
# ---------------------------------------------------------------------------

def bad_rel_reason(rel):
    rel = rel.strip()
    if not rel:
        return "empty path"
    if len(rel.encode("utf-8")) > 1024:
        return "path longer than 1024 bytes"
    if rel.startswith("/") or "\\" in rel or "\0" in rel:
        return "leading slash, backslash or NUL"
    for comp in rel.split("/"):
        if comp in ("", ".", ".."):
            return "empty/dot/dotdot component"
        if comp.startswith("."):
            return f"hidden component {comp!r}"
    name = rel.rsplit("/", 1)[-1]
    if name == ".md":
        return "file named only .md"
    if ".conflict-" in name:
        return "conflict copy stays local"
    if not rel.endswith(".md"):
        return "not a .md note"
    return None


def scan_source(source):
    """Return (valid [(rel, path, size)], skipped [(rel, reason)])."""
    valid, skipped = [], []
    for dirpath, dirnames, filenames in os.walk(source):
        dirnames[:] = sorted(d for d in dirnames if not d.startswith("."))
        for name in sorted(filenames):
            if not name.endswith(".md"):
                continue
            path = os.path.join(dirpath, name)
            rel = os.path.relpath(path, source).replace(os.sep, "/")
            reason = bad_rel_reason(rel)
            if reason:
                skipped.append((rel, reason))
                continue
            try:
                size = os.path.getsize(path)
            except OSError as e:
                skipped.append((rel, f"stat failed: {e}"))
                continue
            if size > 8 * 1024 * 1024:
                skipped.append((rel, f"{size} bytes exceeds the 8 MiB hub limit"))
                continue
            valid.append((rel, path, size))
    return valid, skipped


# ---------------------------------------------------------------------------
# token + HTTP
# ---------------------------------------------------------------------------

def read_token(path):
    try:
        with open(path, "r", encoding="utf-8") as f:
            token = f.read().strip()
    except OSError as e:
        die(f"cannot read token file {path}: {e}")
    if not token:
        die(f"token file {path} is empty")
    return token


def health(host, port, timeout=3):
    try:
        conn = http.client.HTTPConnection(host, port, timeout=timeout)
        conn.request("GET", "/health")
        resp = conn.getresponse()
        body = resp.read()
        conn.close()
        if resp.status != 200:
            return None
        return json.loads(body)
    except (OSError, ValueError, http.client.HTTPException):
        return None


def wait_health(host, port, want_notes=None, timeout=30):
    deadline = time.time() + timeout
    last = None
    while time.time() < deadline:
        h = health(host, port)
        if h and h.get("ok"):
            last = h
            if want_notes is None or h.get("notes") == want_notes:
                return h
        time.sleep(0.25)
    return last


class HubClient:
    def __init__(self, host, port, token, timeout=30):
        self.host, self.port, self.token, self.timeout = host, port, token, timeout
        self.conn = None

    def _connect(self):
        if self.conn is None:
            self.conn = http.client.HTTPConnection(self.host, self.port, timeout=self.timeout)
        return self.conn

    def close(self):
        if self.conn is not None:
            try:
                self.conn.close()
            except OSError:
                pass
            self.conn = None

    def put_note(self, rel, body):
        q = urllib.parse.quote(rel, safe="/")
        headers = {
            "Authorization": f"Bearer {self.token}",
            "Content-Type": "text/markdown; charset=utf-8",
        }
        for attempt in range(1, 4):
            try:
                conn = self._connect()
                conn.request("PUT", f"/api/note?path={q}", body=body, headers=headers)
                resp = conn.getresponse()
                raw = resp.read()
                if resp.status == 200:
                    return json.loads(raw)
                if resp.status in (500, 502, 503, 504) and attempt < 3:
                    self.close()
                    time.sleep(0.5 * attempt)
                    continue
                raise RuntimeError(f"HTTP {resp.status}: {raw[:200]!r}")
            except (OSError, http.client.HTTPException) as e:
                self.close()
                if attempt == 3:
                    raise RuntimeError(str(e)) from e
                time.sleep(0.5 * attempt)
        raise RuntimeError("unreachable")

    def get_note(self, rel):
        q = urllib.parse.quote(rel, safe="/")
        conn = self._connect()
        conn.request("GET", f"/api/note?path={q}",
                     headers={"Authorization": f"Bearer {self.token}"})
        resp = conn.getresponse()
        body = resp.read()
        if resp.status != 200:
            raise RuntimeError(f"HTTP {resp.status}: {body[:200]!r}")
        return body


# ---------------------------------------------------------------------------
# hub process / service
# ---------------------------------------------------------------------------

class StagingHub:
    def __init__(self, binary, data, token_file, port, log_path):
        self.binary, self.data, self.token_file = binary, data, token_file
        self.port, self.log_path = port, log_path
        self.proc = None
        self.log = None

    def start(self):
        self.log = open(self.log_path, "ab")
        cmd = [self.binary, "serve", "--bind", f"127.0.0.1:{self.port}",
               "--data", self.data, "--token-file", self.token_file]
        self.proc = subprocess.Popen(cmd, stdout=self.log, stderr=self.log,
                                    stdin=subprocess.DEVNULL)
        h = wait_health("127.0.0.1", self.port, timeout=30)
        if not h:
            self.stop()
            die(f"staging hub did not become healthy on 127.0.0.1:{self.port} "
                f"(see {self.log_path})")
        return h

    def stop(self):
        if self.proc is not None and self.proc.poll() is None:
            self.proc.send_signal(signal.SIGTERM)
            try:
                self.proc.wait(timeout=15)
            except subprocess.TimeoutExpired:
                self.proc.kill()
                self.proc.wait()
        if self.log is not None:
            self.log.close()
            self.log = None
        self.proc = None


def systemctl(*args, check=True):
    env = dict(os.environ)
    if "XDG_RUNTIME_DIR" not in env and os.path.isdir(f"/run/user/{os.getuid()}"):
        env["XDG_RUNTIME_DIR"] = f"/run/user/{os.getuid()}"
    cmd = ["systemctl", "--user", *args]
    r = subprocess.run(cmd, capture_output=True, text=True, env=env)
    if check and r.returncode != 0:
        raise RuntimeError(f"{' '.join(cmd)} failed: {r.stderr.strip() or r.stdout.strip()}")
    return r


def service_active(service):
    r = systemctl("is-active", service, check=False)
    return r.stdout.strip()


def unit_path(service):
    return os.path.join(os.path.expanduser("~/.config/systemd/user"), service)


def update_unit_bind(service, bind, port):
    """Point ExecStart at --bind BIND:PORT. Returns backup path or None."""
    path = unit_path(service)
    if not os.path.isfile(path):
        die(f"service unit not found: {path}")
    with open(path, "r", encoding="utf-8") as f:
        text = f.read()
    new, n = re.subn(r"--bind\s+\S+", f"--bind {bind}:{port}", text)
    if n == 0:
        warn(f"{path} has no --bind in ExecStart; leaving it unchanged")
        return None
    if new == text:
        info(f"service bind already {bind}:{port}")
        return None
    bak = f"{path}.bak-{stamp()}"
    shutil.copy2(path, bak)
    with open(path, "w", encoding="utf-8") as f:
        f.write(new)
    info(f"service bind -> {bind}:{port} (unit backup {bak})")
    systemctl("daemon-reload")
    return bak


# ---------------------------------------------------------------------------
# backup
# ---------------------------------------------------------------------------

def backup_hub(data, out_dir):
    os.makedirs(out_dir, exist_ok=True)
    ts = stamp()
    archive = unique_path(os.path.join(out_dir, f"runenote-hub-{ts}-pre-rebuild.tar.gz"))
    snap = tempfile.mkdtemp(prefix="hub-rebuild-snap.")
    try:
        for attempt in (1, 2):
            shutil.rmtree(snap, ignore_errors=True)
            os.makedirs(snap)
            r = subprocess.run(["cp", "-a", f"{data}/.", snap], capture_output=True, text=True)
            if r.returncode == 0:
                break
            if attempt == 2:
                die(f"snapshot copy failed: {r.stderr.strip()}")
            warn("files changed while snapshotting; retrying once")
        for dirpath, _dirs, files in os.walk(snap):
            for name in files:
                if name.startswith(".runenote-tmp-") or "tmp-" in name:
                    try:
                        os.unlink(os.path.join(dirpath, name))
                    except OSError:
                        pass
        tmp = archive + f".part.{os.getpid()}"
        with tarfile.open(tmp, "w:gz") as tar:
            tar.add(snap, arcname=".")
        os.chmod(tmp, 0o600)
        with tarfile.open(tmp, "r:gz") as tar:
            entries = sum(1 for _ in tar)
        os.replace(tmp, archive)
    finally:
        shutil.rmtree(snap, ignore_errors=True)
    h = hashlib.sha256()
    with open(archive, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    sha = h.hexdigest()
    with open(archive + ".sha256", "w", encoding="utf-8") as f:
        f.write(f"{sha}  {os.path.basename(archive)}\n")
    meta = {
        "created": datetime.now().astimezone().isoformat(),
        "data": data,
        "archive": archive,
        "sha256": sha,
        "entries": entries,
        "bytes": os.path.getsize(archive),
    }
    with open(archive + ".meta.json", "w", encoding="utf-8") as f:
        json.dump(meta, f, indent=2)
    return archive, sha, entries


# ---------------------------------------------------------------------------
# CLI
# ---------------------------------------------------------------------------

def build_parser():
    p = argparse.ArgumentParser(
        prog="hub-rebuild.py",
        description="Rebuild the RuneNote Hub as a clean mirror of a Markdown vault "
                    "(dry-run unless --apply).",
        formatter_class=argparse.RawDescriptionHelpFormatter,
        epilog=__doc__.split("Every run is a dry-run", 1)[1] if "Every run" in __doc__ else None,
    )
    p.add_argument("--source", default=DEFAULT_SOURCE, help="Markdown vault (default %(default)s)")
    p.add_argument("--data-root", default=DEFAULT_DATA_ROOT, help="hub root (default %(default)s)")
    p.add_argument("--data", default=None, help="hub data dir (default DATA_ROOT/hub)")
    p.add_argument("--backup-dir", default=DEFAULT_BACKUP_DIR, help="backup dir (default %(default)s)")
    p.add_argument("--binary", default=None, help="hub binary (default DATA_ROOT/bin/runenote)")
    p.add_argument("--token-file", default=None, help="token file (default DATA_ROOT/hub.token)")
    p.add_argument("--port", type=int, default=DEFAULT_PORT, help="hub port (default %(default)s)")
    p.add_argument("--bind", default=DEFAULT_BIND,
                   help="service bind address to ensure, or 'keep' (default %(default)s)")
    p.add_argument("--staging-port", type=int, default=None, help="throwaway hub port (default PORT+1)")
    p.add_argument("--service", default=DEFAULT_SERVICE, help="systemd --user unit (default %(default)s)")
    p.add_argument("--no-service", action="store_true", help="do not touch systemd (tests)")
    p.add_argument("--expect", type=int, default=DEFAULT_EXPECT,
                   help="expected number of notes (default %(default)s)")
    p.add_argument("--allow-count-mismatch", action="store_true",
                   help="continue even when the note count differs from --expect")
    p.add_argument("--preserve", default="bin",
                   help="comma-separated non-note entries copied from the old hub "
                        "data dir into the clean one (default bin: the installed "
                        "backup script lives there)")
    p.add_argument("--skip-backup", action="store_true", help="tests only: do not back up")
    p.add_argument("--apply", action="store_true", help="actually make changes")
    p.add_argument("--rollback-from", metavar="DIR", default=None,
                   help="move this old hub data dir back into place")
    return p


def resolve(args):
    args.data_root = norm(args.data_root)
    args.data = norm(args.data or os.path.join(args.data_root, "hub"))
    args.backup_dir = norm(args.backup_dir)
    args.source = norm(args.source)
    args.binary = norm(args.binary or os.path.join(args.data_root, "bin", "runenote"))
    args.token_file = norm(args.token_file or os.path.join(args.data_root, "hub.token"))
    if args.staging_port is None:
        args.staging_port = args.port + 1


def print_plan(args, valid, skipped, total_bytes):
    info("== hub rebuild (dry-run) ==")
    info(f"source:      {args.source}")
    info(f"notes:       {len(valid)} .md ({human(total_bytes)})"
         + (f", {len(skipped)} skipped" if skipped else ""))
    info(f"expect:      {args.expect}" + ("" if len(valid) == args.expect else "  <-- MISMATCH"))
    info(f"hub data:    {args.data}")
    info(f"backup dir:  {args.backup_dir}")
    info(f"binary:      {args.binary}")
    info(f"token file:  {args.token_file}")
    info(f"service:     {'(none)' if args.no_service else args.service}")
    info(f"bind:        {'(keep)' if args.bind == 'keep' else args.bind}:{args.port}")
    info(f"staging:     127.0.0.1:{args.staging_port}")
    cur = None if args.no_service else (health("127.0.0.1", args.port)
                                        or health("10.126.126.9", args.port))
    info(f"current /health: {json.dumps(cur) if cur else '(not reachable)'}")
    if skipped:
        info("skipped paths:")
        for rel, reason in skipped[:30]:
            info(f"  - {rel}: {reason}")
        if len(skipped) > 30:
            info(f"  ... and {len(skipped) - 30} more")
    info("steps with --apply:")
    info("  1. back up the live hub data dir (tar.gz + sha256 + meta)")
    info("  2. push every note into a throwaway hub over an empty data dir")
    info(f"  3. verify /health notes == {len(valid)} and seq == {len(valid)}")
    info("  4. stop the service, keep the old dir as hub-old-<ts>, swap the clean dir in")
    if not args.no_service and args.bind != "keep":
        info(f"  5. ensure the unit binds {args.bind}:{args.port} (unit file backed up)")
    info("  6. start, verify /health, print rollback commands")
    info("No changes made; re-run with --apply.")


def push_all(client, valid, log_path, progress_every=250):
    pushed, failed = 0, []
    with open(log_path, "a", encoding="utf-8") as logf:
        logf.write(f"# push start {datetime.now().isoformat()} items={len(valid)}\n")
        for i, (rel, path, _size) in enumerate(valid, 1):
            try:
                with open(path, "rb") as f:
                    body = f.read()
                r = client.put_note(rel, body)
                pushed += 1
                logf.write(f"OK {r.get('seq')} {rel}\n")
            except (OSError, RuntimeError) as e:
                failed.append((rel, str(e)))
                logf.write(f"FAIL {rel}: {e}\n")
                warn(f"push failed: {rel}: {e}")
            if i % progress_every == 0:
                info(f"  pushed {i}/{len(valid)} (ok {pushed}, failed {len(failed)})")
        logf.write(f"# push end {datetime.now().isoformat()} ok={pushed} failed={len(failed)}\n")
    return pushed, failed


def verify(host, port, token, valid, expect_seq):
    h = wait_health(host, port, want_notes=len(valid), timeout=15)
    if not h:
        raise RuntimeError(f"hub not healthy on {host}:{port}")
    if h.get("notes") != len(valid):
        raise RuntimeError(f"/health notes={h.get('notes')} != pushed {len(valid)}")
    if h.get("seq") != expect_seq:
        raise RuntimeError(f"/health seq={h.get('seq')} != pushed {expect_seq}")
    client = HubClient(host, port, token)
    try:
        sample = valid[:: max(1, len(valid) // 5)][:5]
        for rel, path, _size in sample:
            with open(path, "rb") as f:
                want = f.read()
            got = client.get_note(rel)
            if got != want:
                raise RuntimeError(f"content mismatch for {rel}")
    finally:
        client.close()
    return h


def write_rollback(data_root, data, old_dir, unit_bak, service, port):
    ts = stamp()
    path = os.path.join(data_root, f"rollback-{ts}.txt")
    lines = [
        "# Rollback for the hub rebuild " + ts,
        "# Run on the NAS as the hub user (systemd --user).",
        f"HUB={data}",
        f"OLD={old_dir}",
    ]
    if service:
        lines += [
            f"systemctl --user stop {service}",
            f'mv "$HUB" "$HUB.failed-{ts}"',
            f'mv "$OLD" "$HUB"',
        ]
        if unit_bak:
            lines.append(f"cp -a {unit_bak} {unit_path(service)}")
            lines.append("systemctl --user daemon-reload")
        lines += [f"systemctl --user start {service}", f"curl -s http://127.0.0.1:{port}/health; echo"]
    else:
        lines += [f'mv "$HUB" "$HUB.failed-{ts}"', f'mv "$OLD" "$HUB"']
    with open(path, "w", encoding="utf-8") as f:
        f.write("\n".join(lines) + "\n")
    return path


def apply(args, valid):
    service = None if args.no_service else args.service
    ts = stamp()
    for d in (args.data_root, args.data, args.binary, args.token_file):
        if not os.path.exists(d):
            die(f"missing: {d}")
    lock = os.path.join(args.data_root, ".hub-rebuild.lock")
    try:
        fd = os.open(lock, os.O_CREAT | os.O_EXCL | os.O_WRONLY, 0o600)
    except FileExistsError:
        die(f"another rebuild holds {lock}; remove it only if no rebuild is running")
    os.write(fd, str(os.getpid()).encode())
    os.close(fd)
    work = os.path.join(args.data_root, f"rebuild-{ts}")
    os.makedirs(work, mode=0o700)

    token = read_token(args.token_file)
    staging_data = os.path.join(work, "hub-clean")
    os.makedirs(staging_data, mode=0o700)
    push_log = os.path.join(work, "push.log")
    staging = StagingHub(args.binary, staging_data, args.token_file,
                         args.staging_port, os.path.join(work, "staging-hub.log"))
    old_dir = unique_path(os.path.join(args.data_root, f"hub-old-{ts}"))
    unit_bak = None
    swapped = False
    service_stopped = False
    report = {"started": datetime.now().astimezone().isoformat(), "source": args.source,
              "notes": len(valid), "work": work, "data": args.data, "old_dir": old_dir}
    try:
        # 1. backup the live hub before any destructive step
        if args.skip_backup:
            warn("--skip-backup: no hub backup will be made")
            report["backup"] = None
        else:
            info("backing up the live hub ...")
            archive, sha, entries = backup_hub(args.data, args.backup_dir)
            info(f"backup: {archive} ({entries} entries, sha256 {sha[:16]}...)")
            report["backup"] = {"archive": archive, "sha256": sha, "entries": entries}

        # 2. push into a throwaway hub
        h0 = staging.start()
        info(f"staging hub up on 127.0.0.1:{args.staging_port}: {json.dumps(h0)}")
        client = HubClient("127.0.0.1", args.staging_port, token)
        try:
            pushed, failed = push_all(client, valid, push_log)
        finally:
            client.close()
        if failed:
            raise RuntimeError(f"{len(failed)} note(s) failed to push; see {push_log}")
        h = verify("127.0.0.1", args.staging_port, token, valid, pushed)
        info(f"staging verified: {json.dumps(h)}")
        report["staging_health"] = h
        staging.stop()

        # Operational, non-note entries (e.g. bin/hub-backup.sh installed by
        # `hub-backup.sh install-timer`) live inside the data dir; keep them.
        preserved = []
        for name in [n.strip() for n in args.preserve.split(",") if n.strip()]:
            src = os.path.join(args.data, name)
            dst = os.path.join(staging_data, name)
            if os.path.exists(src) and not os.path.exists(dst):
                if os.path.isdir(src):
                    shutil.copytree(src, dst, symlinks=True)
                else:
                    shutil.copy2(src, dst)
                preserved.append(name)
        if preserved:
            info(f"preserved from old hub: {', '.join(preserved)}")
        report["preserved"] = preserved

        # 3. swap
        if service:
            info(f"stopping {service}")
            systemctl("stop", service)
            service_stopped = True
        os.rename(args.data, old_dir)
        os.rename(staging_data, args.data)
        swapped = True
        info(f"swapped: {old_dir} -> kept, clean data now at {args.data}")

        if service:
            if args.bind != "keep":
                unit_bak = update_unit_bind(service, args.bind, args.port)
            systemctl("start", service)
            service_stopped = False
            if args.bind in ("0.0.0.0", "127.0.0.1"):
                host = "127.0.0.1"
            elif args.bind == "keep":
                host = "10.126.126.9"
            else:
                host = args.bind
            h = verify(host, args.port, token, valid, pushed)
        else:
            verify_hub = StagingHub(args.binary, args.data, args.token_file,
                                    args.port, os.path.join(work, "verify-hub.log"))
            h = verify_hub.start()
            try:
                h = verify("127.0.0.1", args.port, token, valid, pushed)
            finally:
                verify_hub.stop()
        info(f"production verified: {json.dumps(h)}")
        report["health"] = h
        rollback = write_rollback(args.data_root, args.data, old_dir, unit_bak,
                                  service, args.port)
        report.update({"ok": True, "finished": datetime.now().astimezone().isoformat(),
                       "rollback_file": rollback, "unit_backup": unit_bak})
        info(f"rollback: {rollback}")
        info("done.")
    except BaseException as e:
        warn(f"rebuild failed: {e}")
        staging.stop()
        try:
            if swapped:
                if service:
                    systemctl("stop", service, check=False)
                failed_dir = unique_path(args.data + f".failed-{stamp()}")
                os.rename(args.data, failed_dir)
                os.rename(old_dir, args.data)
                if service and unit_bak:
                    shutil.copy2(unit_bak, unit_path(service))
                    systemctl("daemon-reload", check=False)
                if service:
                    systemctl("start", service, check=False)
                warn(f"rolled back to {old_dir}; failed data kept at {failed_dir}")
            elif service_stopped and service:
                systemctl("start", service, check=False)
        except Exception as e2:  # noqa: BLE001 - last resort, keep the original error
            warn(f"automatic rollback failed: {e2}")
        report.update({"ok": False, "error": str(e),
                       "finished": datetime.now().astimezone().isoformat()})
        raise
    finally:
        staging.stop()
        try:
            os.unlink(lock)
        except OSError:
            pass
        with open(os.path.join(work, "report.json"), "w", encoding="utf-8") as f:
            json.dump(report, f, indent=2, ensure_ascii=False)


def rollback(args):
    old = norm(args.rollback_from)
    if not os.path.isdir(old):
        die(f"rollback dir not found: {old}")
    service = None if args.no_service else args.service
    if not args.apply:
        info("== rollback (dry-run) ==")
        info(f"data: {args.data}")
        info(f"old:  {old}")
        info(f"service: {service or '(none)'}")
        info("would stop the service, move the current data aside and put the old dir back.")
        info("No changes made; re-run with --apply.")
        return
    token = read_token(args.token_file)
    failed = unique_path(args.data + f".failed-{stamp()}")
    if service:
        systemctl("stop", service)
    os.rename(args.data, failed)
    os.rename(old, args.data)
    if service:
        systemctl("start", service)
    info(f"rolled back: {old} -> {args.data} (current kept at {failed})")
    if not service:
        info("no service configured; start a hub against the data dir to verify")
        return
    h = wait_health("127.0.0.1", args.port, timeout=15)
    if not h:
        die("rollback done but the hub is not healthy; check the service", 2)
    info(f"/health: {json.dumps(h)}")


def main(argv=None):
    args = build_parser().parse_args(argv)
    resolve(args)
    if args.rollback_from:
        rollback(args)
        return
    if not os.path.isdir(args.source):
        die(f"source not found: {args.source}")
    info("scanning source ...")
    valid, skipped = scan_source(args.source)
    total_bytes = sum(s for _, _, s in valid)
    if len(valid) != args.expect:
        msg = f"note count {len(valid)} != expected {args.expect}"
        if args.apply and not args.allow_count_mismatch:
            die(msg + " (use --allow-count-mismatch to override)")
        warn(msg)
    if not args.apply:
        print_plan(args, valid, skipped, total_bytes)
        return
    info(f"== hub rebuild (apply) == {len(valid)} notes, {human(total_bytes)}")
    apply(args, valid)


if __name__ == "__main__":
    main()
