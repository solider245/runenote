#!/usr/bin/env python3
"""B1 measurement helper: wall / CPU / peak RSS for one command, repeated.

No third-party modules. Peak RSS and CPU come from ``os.wait4`` (per child),
wall time from ``time.monotonic``. Two conveniences for the startup-scan lane:

* ``--drop-cache DIR`` walks DIR and calls ``posix_fadvise(DONTNEED)`` on every
  regular file before each run, so the next run reads from disk again. This is
  a targeted, non-sudo page-cache drop (no /proc/sys/vm/drop_caches).
* ``--until-file FILE --until-regex RE`` polls FILE while the child runs and
  terminates it as soon as RE matches (used to stop the GUI right after it
  logged ``scan N notes in M ms``).

Example:
    scripts/perf/B1-measure.py --label gui-real --repeats 3 \
        --until-file /tmp/perf-b1-app/runenote.log --until-regex 'scan .* notes in' \
        --drop-cache ~/notes/Obsidian -- \
        target/release/runenote --vault ~/notes/Obsidian
"""

from __future__ import annotations

import argparse
import json
import os
import re
import signal
import statistics
import subprocess
import sys
import time
from pathlib import Path


def drop_cache(root: Path) -> int:
    """Evict clean page cache for every regular file under root (no sudo)."""
    dropped = 0
    for dirpath, _dirnames, filenames in os.walk(root):
        for name in filenames:
            p = os.path.join(dirpath, name)
            try:
                fd = os.open(p, os.O_RDONLY)
            except OSError:
                continue
            try:
                os.posix_fadvise(fd, 0, 0, os.POSIX_FADV_DONTNEED)
                dropped += 1
            except OSError:
                pass
            finally:
                os.close(fd)
    return dropped


def percentile(sorted_vals: list[float], p: float) -> float:
    if not sorted_vals:
        return float("nan")
    if len(sorted_vals) == 1:
        return sorted_vals[0]
    rank = max(1, min(len(sorted_vals), int(round(p / 100.0 * len(sorted_vals) + 0.5))))
    return sorted_vals[rank - 1]


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--label", required=True)
    ap.add_argument("--repeats", type=int, default=1)
    ap.add_argument("--timeout", type=float, default=120.0)
    ap.add_argument("--drop-cache", action="append", default=[])
    ap.add_argument("--until-file")
    ap.add_argument("--until-regex")
    ap.add_argument("--kill-grace", type=float, default=5.0)
    ap.add_argument("--json-out")
    ap.add_argument("cmd", nargs=argparse.REMAINDER)
    args = ap.parse_args()

    cmd = args.cmd
    if cmd and cmd[0] == "--":
        cmd = cmd[1:]
    if not cmd:
        ap.error("missing command after --")

    until_re = re.compile(args.until_regex) if args.until_regex else None
    records = []
    for i in range(args.repeats):
        # `{run}` lets each repetition use its own app dir / log file.
        run_cmd = [c.replace("{run}", str(i)) for c in cmd]
        until_file = args.until_file.replace("{run}", str(i)) if args.until_file else None
        if args.drop_cache:
            for d in args.drop_cache:
                drop_cache(Path(os.path.expanduser(d)))
        started = time.monotonic()
        proc = subprocess.Popen(run_cmd)
        matched = None
        timed_out = False
        deadline = started + args.timeout
        terminated_at = None
        status = ru = None
        # Reap with wait4(WNOHANG) ourselves so the child's rusage is not lost
        # (Popen.poll() would reap it first and return no rusage).
        while True:
            wpid, wstatus, wru = os.wait4(proc.pid, os.WNOHANG)
            if wpid == proc.pid:
                status, ru = wstatus, wru
                proc.returncode = os.waitstatus_to_exitcode(wstatus)
                break
            if terminated_at is None and until_re is not None and until_file:
                try:
                    text = Path(until_file).read_text(errors="replace")
                except OSError:
                    text = ""
                for line in text.splitlines():
                    if until_re.search(line):
                        matched = line
                        break
                if matched:
                    proc.send_signal(signal.SIGTERM)
                    terminated_at = time.monotonic()
            if terminated_at is None and time.monotonic() > deadline:
                timed_out = True
                proc.send_signal(signal.SIGTERM)
                terminated_at = time.monotonic()
            if terminated_at is not None and time.monotonic() - terminated_at > args.kill_grace:
                proc.kill()
                terminated_at = time.monotonic()  # give SIGKILL one more grace window
            time.sleep(0.02)
        wall_ms = (time.monotonic() - started) * 1000.0
        rec = {
            "label": args.label,
            "run": i,
            "wall_ms": round(wall_ms, 1),
            "cpu_user_ms": round(ru.ru_utime * 1000.0, 1) if ru else None,
            "cpu_sys_ms": round(ru.ru_stime * 1000.0, 1) if ru else None,
            "maxrss_mb": round(ru.ru_maxrss / 1024.0, 1) if ru else None,
            "exit": os.waitstatus_to_exitcode(status) if status >= 0 else status,
            "timed_out": timed_out,
            "matched": matched,
            "cmd": run_cmd,
        }
        records.append(rec)
        print(json.dumps(rec, ensure_ascii=False), flush=True)

    walls = sorted(r["wall_ms"] for r in records)
    rss = sorted(r["maxrss_mb"] for r in records if r["maxrss_mb"] is not None)
    summary = {
        "label": args.label,
        "n": len(records),
        "wall_ms": {
            "min": walls[0],
            "p50": statistics.median(walls),
            "p95": percentile(walls, 95),
            "max": walls[-1],
        },
        "maxrss_mb": {
            "min": rss[0] if rss else None,
            "p50": statistics.median(rss) if rss else None,
            "max": rss[-1] if rss else None,
        },
        "runs": records,
    }
    print(json.dumps({"summary": summary}, ensure_ascii=False), flush=True)
    if args.json_out:
        Path(args.json_out).write_text(json.dumps(summary, ensure_ascii=False, indent=2))
    return 0


if __name__ == "__main__":
    sys.exit(main())
