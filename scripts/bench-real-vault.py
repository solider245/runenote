#!/usr/bin/env python3
"""Real-vault benchmark for RuneNote (L2 `real-bench`, v0.3.7).

Mirrors the `.md` files of a real notes directory into an isolated bench vault
(hardlink by default, copy fallback), writes an isolated bench app dir, then
measures the installed release binary:

  - headless `home` and `search` scenes (first / second run, wall + peak RSS)
  - `check-note --all --json`
  - one local Hub round-trip (`serve` on an ephemeral port: first sync + no-op)
  - one AI HTTP smoke request against a local OpenAI-compatible gateway

Safety rules enforced by this script:
  - the source tree is only ever read: hardlinks are created, never written
    through, and source size/mtime are compared before and after the whole run;
  - `~/Documents/RuneVault` is refused as a source or bench path;
  - the production Hub ports 8787 / 8790 are refused (the Hub uses a random
    loopback port and a throw-away data dir);
  - every child process gets `RUNENOTE_APP_DIR=<bench>/app`, so the user's
    `~/.config/runenote` config is never read or written.

Only the standard library is used. Peak RSS comes from `os.wait4`
(`ru_maxrss`, per child) and `/proc/<pid>/status` `VmHWM` for the long-lived
`serve` process.

Example
-------
    ./scripts/bench-real-vault.py --bin ~/.config/runenote/bin/runenote-0.3.5
    ./scripts/bench-real-vault.py --reuse-vault --skip-sync --skip-ai
"""

from __future__ import annotations

import argparse
import json
import os
import platform
import shutil
import socket
import stat
import subprocess
import sys
import tempfile
import threading
import time
import urllib.error
import urllib.request
from collections import Counter
from pathlib import Path

DEFAULT_SOURCE = Path.home() / "notes"
DEFAULT_BENCH_DIR = Path.home() / "AlmaProjects" / "runenote-bench"
DEFAULT_AI_BASE = "http://127.0.0.1:3435/v1"
DEFAULT_AI_MODEL = "bj-magpie/usa-magpie/openrouter/prime-intellect/intellect-4:free"
HUB_TOKEN = "bench-token"
PROTECTED_VAULT = Path.home() / "Documents" / "RuneVault"
PROTECTED_PORTS = {8787, 8790}
# Same rules as `vault::is_ignored_component` in src/vault.rs.
IGNORED_COMPONENTS = {"node_modules", "target", "vendor", "dist"}
SCENE_RUNS = 2
CHECK_RUNS = 2


def eprint(*args: object) -> None:
    print(*args, file=sys.stderr, flush=True)


def human_bytes(n: int) -> str:
    value = float(n)
    for unit in ("B", "KB", "MB", "GB"):
        if value < 1024 or unit == "GB":
            return f"{value:.1f} {unit}" if unit != "B" else f"{int(value)} B"
        value /= 1024
    return f"{n} B"


def read_text(path: Path, limit: int | None = None) -> str:
    try:
        with path.open("rb") as fh:
            data = fh.read() if limit is None else fh.read(limit)
        return data.decode("utf-8", "replace")
    except OSError:
        return ""


# ---------------------------------------------------------------------------
# Safety guards
# ---------------------------------------------------------------------------


def is_within(path: Path, root: Path) -> bool:
    try:
        path.resolve().relative_to(root.resolve())
        return True
    except (ValueError, OSError):
        return False


def guard_paths(source: Path, bench_dir: Path) -> None:
    """Refuse anything that could touch the real RuneVault or nest the mirror."""
    vault = bench_dir / "vault"
    for label, path in (("source", source), ("bench-dir", bench_dir), ("bench-vault", vault)):
        if is_within(path, PROTECTED_VAULT) or is_within(PROTECTED_VAULT, path) and path == PROTECTED_VAULT:
            raise SystemExit(f"拒绝：{label} 与 {PROTECTED_VAULT} 重叠：{path}")
    if is_within(bench_dir, source) or is_within(source, vault) or is_within(vault, source):
        raise SystemExit(f"拒绝：source 与 bench 目录不能互相嵌套：{source} / {bench_dir}")


def guard_port(port: int) -> int:
    if port in PROTECTED_PORTS:
        raise SystemExit(f"拒绝：随机端口撞上生产 Hub 端口 {port}")
    return port


# ---------------------------------------------------------------------------
# Machine / binary
# ---------------------------------------------------------------------------


def machine_specs() -> dict:
    cpu = platform.processor() or ""
    for line in read_text(Path("/proc/cpuinfo")).splitlines():
        if line.startswith("model name"):
            cpu = line.split(":", 1)[1].strip()
            break
    os_name = platform.platform()
    for line in read_text(Path("/etc/os-release")).splitlines():
        if line.startswith("PRETTY_NAME="):
            os_name = line.split("=", 1)[1].strip().strip('"')
            break
    mem_total = None
    for line in read_text(Path("/proc/meminfo")).splitlines():
        if line.startswith("MemTotal:"):
            mem_total = int(line.split()[1]) * 1024
            break
    return {
        "host": socket.gethostname(),
        "os": os_name,
        "kernel": platform.release(),
        "arch": platform.machine(),
        "cpu": cpu,
        "cpu_count": os.cpu_count(),
        "memory_bytes": mem_total,
        "python": platform.python_version(),
        "tmp_dir": tempfile.gettempdir(),
        "tmp_free_bytes": shutil.disk_usage(tempfile.gettempdir()).free,
    }


def default_bin() -> Path | None:
    base = Path.home() / ".config" / "runenote" / "bin"
    current = read_text(base / "current").strip()
    if current:
        candidate = base / f"runenote-{current}"
        if candidate.is_file():
            return candidate
    return None


def resolve_bin(value: Path | None) -> Path:
    if value is None:
        found = default_bin()
        if found is None:
            raise SystemExit(
                "找不到默认二进制：~/.config/runenote/bin/runenote-<current> 不存在；请用 --bin <path>"
            )
        return found
    path = value.expanduser().resolve()
    if not path.is_file():
        raise SystemExit(f"二进制不存在：{path}")
    return path


# ---------------------------------------------------------------------------
# Measurement
# ---------------------------------------------------------------------------


def run_measured(
    cmd: list[str],
    *,
    env: dict[str, str],
    timeout: float,
    cwd: Path,
    stdout_path: Path,
    stderr_path: Path,
) -> dict:
    """Run one command, returning wall time, exit code and peak RSS of that child."""
    stdout_path.parent.mkdir(parents=True, exist_ok=True)
    started = time.perf_counter()
    with stdout_path.open("wb") as out, stderr_path.open("wb") as err:
        proc = subprocess.Popen(
            cmd,
            cwd=str(cwd),
            env=env,
            stdout=out,
            stderr=err,
            stdin=subprocess.DEVNULL,
            start_new_session=True,
        )
        timed_out = {"value": False}

        def kill_group() -> None:
            timed_out["value"] = True
            try:
                os.killpg(proc.pid, 9)
            except OSError:
                pass

        timer = threading.Timer(timeout, kill_group)
        timer.start()
        try:
            _, status, usage = os.wait4(proc.pid, 0)
        finally:
            timer.cancel()
        proc.returncode = os.waitstatus_to_exitcode(status)
    wall_ms = (time.perf_counter() - started) * 1000.0
    return {
        "cmd": cmd,
        "code": proc.returncode,
        "timed_out": timed_out["value"],
        "wall_ms": round(wall_ms, 1),
        "cpu_user_ms": round(usage.ru_utime * 1000.0, 1),
        "cpu_sys_ms": round(usage.ru_stime * 1000.0, 1),
        "max_rss_kb": usage.ru_maxrss,
        "stdout": str(stdout_path),
        "stderr": str(stderr_path),
    }


def base_env(app_dir: Path) -> dict[str, str]:
    env = dict(os.environ)
    env["RUNENOTE_APP_DIR"] = str(app_dir)
    # Keep the benchmark away from anything a user configured globally, and
    # never hand a real AI key to a child process.
    for name in ("RUNENOTE_VAULT", "RUNENOTE_HUB_TOKEN", "RUNENOTE_HUB_DATA", "RUNENOTE_BENCH_AI_KEY"):
        env.pop(name, None)
    return env


def summarize_runs(runs: list[dict]) -> dict:
    walls = sorted(r["wall_ms"] for r in runs)
    rss = [r["max_rss_kb"] for r in runs]
    return {
        "runs": len(runs),
        "wall_ms_min": walls[0],
        "wall_ms_median": walls[len(walls) // 2],
        "wall_ms_max": walls[-1],
        "max_rss_kb": max(rss),
    }


def load_json_file(path: Path) -> object | None:
    try:
        return json.loads(read_text(path))
    except (OSError, ValueError):
        return None


def proc_vmhwm_kb(pid: int) -> int | None:
    try:
        for line in Path(f"/proc/{pid}/status").read_text().splitlines():
            if line.startswith("VmHWM:"):
                return int(line.split()[1])
    except (OSError, ValueError, IndexError):
        return None
    return None


def dir_size(path: Path) -> int:
    total = 0
    for entry in path.rglob("*"):
        if entry.is_file():
            try:
                total += entry.stat().st_size
            except OSError:
                pass
    return total


# ---------------------------------------------------------------------------
# Source walk + mirror
# ---------------------------------------------------------------------------


def is_ignored_name(name: str) -> bool:
    return name.startswith(".") or name in IGNORED_COMPONENTS or ".sync-conflict-" in name


def iter_source_md(source: Path, stats: dict):
    """Yield (rel, path) for .md files, following only symlinks that stay inside source.

    Rules mirror `vault::ScanSession`: hidden/build/sync-conflict components are
    skipped, external and broken symlinks are skipped, directory cycles are cut.
    """
    root_real = source.resolve()
    visited: set[str] = set()
    stats.setdefault("skipped_ignored", 0)
    stats.setdefault("skipped_external_symlinks", 0)
    stats.setdefault("skipped_broken_symlinks", 0)
    stats.setdefault("internal_symlink_dirs", 0)
    stats.setdefault("internal_symlink_files", 0)
    stats.setdefault("symlink_cycle_skips", 0)
    stats.setdefault("read_errors", [])

    def walk(real_dir: Path, rel_prefix: str):
        canon = os.path.realpath(real_dir)
        if canon in visited:
            stats["symlink_cycle_skips"] += 1
            return
        visited.add(canon)
        try:
            entries = sorted(os.scandir(real_dir), key=lambda e: e.name)
        except OSError as exc:
            stats["read_errors"].append(f"{real_dir}: {exc}")
            return
        for entry in entries:
            name = entry.name
            rel = f"{rel_prefix}/{name}" if rel_prefix else name
            if is_ignored_name(name):
                stats["skipped_ignored"] += 1
                continue
            try:
                if entry.is_symlink():
                    try:
                        target = Path(entry.path).resolve(strict=True)
                    except OSError:
                        stats["skipped_broken_symlinks"] += 1
                        continue
                    if not is_within(target, root_real):
                        stats["skipped_external_symlinks"] += 1
                        continue
                    if target.is_dir():
                        stats["internal_symlink_dirs"] += 1
                        yield from walk(target, rel)
                    elif target.is_file() and name.endswith(".md"):
                        stats["internal_symlink_files"] += 1
                        yield rel, target
                    continue
                if entry.is_dir(follow_symlinks=False):
                    yield from walk(Path(entry.path), rel)
                elif entry.is_file(follow_symlinks=False) and name.endswith(".md"):
                    yield rel, Path(entry.path)
            except OSError as exc:
                stats["read_errors"].append(f"{rel}: {exc}")

    yield from walk(source, "")


def source_signature(source: Path) -> dict[str, tuple[int, int]]:
    sig: dict[str, tuple[int, int]] = {}
    for rel, path in iter_source_md(source, {}):
        try:
            st = os.stat(path)
        except OSError:
            continue
        sig[rel] = (st.st_size, st.st_mtime_ns)
    return sig


def materialize(src: Path, dst: Path, mode: str, stats: dict) -> str:
    src_stat = os.stat(src)
    if dst.exists() or dst.is_symlink():
        dst_stat = os.lstat(dst)
        if stat.S_ISREG(dst_stat.st_mode) and (dst_stat.st_dev, dst_stat.st_ino) == (src_stat.st_dev, src_stat.st_ino):
            return "existing-hardlink"
        dst.unlink()
    if mode == "hardlink":
        try:
            os.link(src, dst)
            return "hardlink"
        except OSError as exc:
            key = type(exc).__name__ + (f" errno={exc.errno}" if exc.errno else "")
            stats["hardlink_fallbacks"][key] += 1
    shutil.copy2(src, dst)
    return "copy"


def prune_vault(vault: Path, keep: set[str]) -> int:
    removed = 0
    for root, dirs, files in os.walk(vault, topdown=False):
        for name in files:
            path = Path(root) / name
            rel = path.relative_to(vault).as_posix()
            if rel not in keep:
                try:
                    path.unlink()
                    removed += 1
                except OSError:
                    pass
        for name in dirs:
            try:
                (Path(root) / name).rmdir()
            except OSError:
                pass
    return removed


def mirror_vault(source: Path, vault: Path, mode: str, limit: int | None) -> dict:
    stats: dict = {"hardlink_fallbacks": Counter()}
    vault.mkdir(parents=True, exist_ok=True)
    started = time.perf_counter()
    pairs: list[tuple[str, Path, Path, str]] = []
    for rel, src in iter_source_md(source, stats):
        if limit is not None and len(pairs) >= limit:
            break
        dst = vault / rel
        dst.parent.mkdir(parents=True, exist_ok=True)
        outcome = materialize(src, dst, mode, stats)
        pairs.append((rel, src, dst, outcome))
    elapsed_ms = (time.perf_counter() - started) * 1000.0
    keep = {rel for rel, _, _, _ in pairs}
    pruned = prune_vault(vault, keep) if limit is None else 0
    outcomes = Counter(outcome for _, _, _, outcome in pairs)
    total_bytes = sum(os.stat(dst).st_size for _, _, dst, _ in pairs)
    nlink_hist: Counter = Counter()
    inode_matches = 0
    inode_mismatches = []
    for rel, src, dst, _ in pairs:
        src_stat = os.stat(src)
        dst_stat = os.stat(dst)
        nlink_hist[dst_stat.st_nlink] += 1
        if (src_stat.st_dev, src_stat.st_ino) == (dst_stat.st_dev, dst_stat.st_ino):
            inode_matches += 1
        else:
            inode_mismatches.append(rel)
    return {
        "source": str(source),
        "vault": str(vault),
        "mode": mode,
        "files": len(pairs),
        "bytes": total_bytes,
        "dirs": len({dst.parent for _, _, dst, _ in pairs}),
        "outcomes": dict(outcomes),
        "hardlink_fallbacks": dict(stats["hardlink_fallbacks"]),
        "inode_matches": inode_matches,
        "inode_mismatches": inode_mismatches[:20],
        "nlink_hist": {str(k): v for k, v in sorted(nlink_hist.items())},
        "skipped_ignored": stats["skipped_ignored"],
        "skipped_external_symlinks": stats["skipped_external_symlinks"],
        "skipped_broken_symlinks": stats["skipped_broken_symlinks"],
        "internal_symlink_dirs": stats["internal_symlink_dirs"],
        "internal_symlink_files": stats["internal_symlink_files"],
        "symlink_cycle_skips": stats["symlink_cycle_skips"],
        "read_errors": stats["read_errors"][:20],
        "pruned_stale": pruned,
        "elapsed_ms": round(elapsed_ms, 1),
    }


def count_vault_md(vault: Path) -> dict:
    files = [p for p in vault.rglob("*.md") if p.is_file()]
    return {"files": len(files), "bytes": sum(p.stat().st_size for p in files)}


def diff_signatures(before: dict, after: dict) -> dict:
    added = sorted(set(after) - set(before))
    removed = sorted(set(before) - set(after))
    changed = sorted(k for k in before.keys() & after.keys() if before[k] != after[k])
    return {
        "unchanged": not (added or removed or changed),
        "added": added[:20],
        "removed": removed[:20],
        "changed": changed[:20],
        "added_count": len(added),
        "removed_count": len(removed),
        "changed_count": len(changed),
    }


# ---------------------------------------------------------------------------
# Bench app dir + README
# ---------------------------------------------------------------------------


def bench_config(vault: Path) -> dict:
    """Full Config schema (missing top-level fields make RuneNote fall back to defaults)."""
    return {
        "vault_path": str(vault),
        "theme": "system",
        "ai": {
            "base_url": DEFAULT_AI_BASE,
            "api_key": "local",
            "model": DEFAULT_AI_MODEL,
            "max_tokens": 4096,
            "temperature": 0.2,
        },
        "window": {"w": 1280.0, "h": 800.0},
        "sync": {
            "enabled": False,
            "endpoint": "",
            "region": "auto",
            "bucket": "",
            "prefix": "runenote/",
            "access_key": "",
            "secret_key": "",
            "delete_remote": False,
            "hub_url": "",
            "hub_token": "",
            "hub_delete": False,
            "ignore": [
                "**/.obsidian/**",
                "**/.trash/**",
                "**/.runenote/**",
                "**/.git/**",
                "**/.stfolder/**",
                "**/*.sync-conflict-*",
            ],
            "interval_minutes": 0,
        },
        "notify": {
            "enabled": False,
            "bot_token": "",
            "chat_id": "",
            "on_sync": True,
            "on_sync_fail": True,
            "on_ai_error": False,
        },
        "git": {
            "auto_commit": False,
            "debounce_secs": 2.0,
            "commit_template": "runenote: {note} {time}",
        },
        "update": {
            "enabled": False,
            "url": "https://github.com/solider245/runenote/releases/latest/download/latest.json",
        },
        "search": {"max_hits": 100},
        "left_width": 260.0,
        "right_width": 320.0,
        "autosave": True,
        "auto_rename_untitled_notes": False,
        "editor_font_size": 13.0,
        "editor_line_height": 17.5,
    }

def write_bench_config(app_dir: Path, vault: Path) -> Path:
    app_dir.mkdir(parents=True, exist_ok=True)
    path = app_dir / "config.json"
    path.write_text(json.dumps(bench_config(vault), ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    return path


def write_readme(bench_dir: Path, vault: Path, counts: dict, mirror: dict | None) -> Path:
    mode_line = ""
    if mirror and "mode" in mirror:
        mode_line = (
            f"本次镜像：`{mirror['mode']}`，{mirror['files']} 个 .md / {human_bytes(mirror['bytes'])}，"
            f"inode 一致 {mirror['inode_matches']}/{mirror['files']}。\n"
        )
    elif mirror and mirror.get("reused"):
        mode_line = f"本次复用已有 vault（{mirror.get('files')} 个 .md）。\n"
    text = f"""# runenote-bench

真实语料 bench 目录（v0.3.7 L2 `real-bench`），源：`~/notes`，只读镜像。
{mode_line}
当前 vault：`{vault}`（{counts['files']} 个 .md，{human_bytes(counts['bytes'])}）。

## 用独立 app 打开

`app/config.json` 已指向本目录的 vault，`sync.enabled=false`，不会碰真实配置
`~/.config/runenote`，也不会连生产 Hub：

```bash
RUNENOTE_APP_DIR="$HOME/AlmaProjects/runenote-bench/app" \\
  "$HOME/.config/runenote/bin/runenote-0.3.5" \\
  --vault "$HOME/AlmaProjects/runenote-bench/vault"
```

（把 `runenote-0.3.5` 换成当前 `~/.config/runenote/bin/current` 指向的版本。）

## AI

- `ai.base_url`: `{DEFAULT_AI_BASE}`
- `ai.model`: `{DEFAULT_AI_MODEL}`（免费模型）
- `ai.api_key`: `local` 占位。要用真实 key 时在启动前 `export RUNENOTE_BENCH_AI_KEY=...`
  （脚本只把它用于 HTTP 冒烟，不写进配置、不打印）。

本地 gateway 需自己在 `127.0.0.1:3435` 上运行；模型是否可用以实际请求为准。

## sync.ignore 示例

`config.json` 里的 `sync.ignore` 默认是：

```json
["**/.obsidian/**", "**/.trash/**", "**/.runenote/**", "**/.git/**",
 "**/.stfolder/**", "**/*.sync-conflict-*"]
```

要测本地 Hub，可临时把 `sync.enabled` 设为 `true` 并填 `hub_url` / `hub_token`
（`scripts/bench-real-vault.py` 就是这么做的，测完会恢复本文件）。

## 重要：硬链接是只读的

默认用 hardlink 镜像（省 119 MB）。bench vault 里的文件和 `~/notes` 是**同一个 inode**：
在这里编辑/删除/改权限都会直接改到源笔记。只读使用；需要可写副本请重新跑：

```bash
./scripts/bench-real-vault.py --mode copy --bench-dir ~/AlmaProjects/runenote-bench
```

## 脚本

仓库 `scripts/bench-real-vault.py`（纯标准库）：

```bash
./scripts/bench-real-vault.py --help
./scripts/bench-real-vault.py --reuse-vault --skip-sync --skip-ai   # 只重跑场景/CLI
./scripts/bench-real-vault.py --skip-sync --skip-ai                  # 重新镜像 + 场景/CLI
```

可选：`--source`、`--bench-dir`、`--mode hardlink|copy`、`--limit N`、`--bin`、
`--skip-sync`、`--skip-ai`、`--reuse-vault`。
"""
    path = bench_dir / "README.md"
    path.write_text(text, encoding="utf-8")
    return path


# ---------------------------------------------------------------------------
# Scenes / CLI
# ---------------------------------------------------------------------------

FIRST_FRAME_RE = r"first frame ([0-9.]+) ms"
SCAN_LOG_RE = r"scan (\d+) notes in (\d+) ms"


def scene_metrics(run: dict) -> dict:
    import re

    text = read_text(Path(run["stderr"]))
    out = dict(run)
    match = re.search(FIRST_FRAME_RE, text)
    out["first_frame_ms"] = float(match.group(1)) if match else None
    gpu = re.search(r"gpu init ([0-9.]+) ms", text)
    out["gpu_init_ms"] = float(gpu.group(1)) if gpu else None
    out["gpu_fallback"] = "falling back to CpuPainter" in text
    scan = re.search(SCAN_LOG_RE, text)
    out["scan_log"] = scan.group(0) if scan else None
    return out


def bench_scenes(bin_path: Path, vault: Path, app_dir: Path, work: Path, timeout: float) -> dict:
    scenes: dict[str, object] = {}
    shots = work / "shots"
    shots.mkdir(parents=True, exist_ok=True)
    for scene in ("home", "search"):
        runs = []
        for i in range(1, SCENE_RUNS + 1):
            eprint(f"[bench] scene {scene} run {i}/{SCENE_RUNS}")
            run = run_measured(
                [str(bin_path), "--vault", str(vault), "--scene", scene, "--snap", str(shots / f"{scene}-{i}.png")],
                env=base_env(app_dir),
                timeout=timeout,
                cwd=Path.cwd(),
                stdout_path=work / "logs" / f"scene-{scene}-{i}.out",
                stderr_path=work / "logs" / f"scene-{scene}-{i}.err",
            )
            metrics = scene_metrics(run)
            png = shots / f"{scene}-{i}.png"
            metrics["png_bytes"] = png.stat().st_size if png.exists() else None
            runs.append(metrics)
        scenes[scene] = runs
    return scenes


def bench_check_note(bin_path: Path, vault: Path, app_dir: Path, work: Path, timeout: float) -> dict:
    runs = []
    for i in range(1, CHECK_RUNS + 1):
        eprint(f"[bench] check-note --all run {i}/{CHECK_RUNS}")
        run = run_measured(
            [str(bin_path), "check-note", "--all", "--json", "--vault", str(vault)],
            env=base_env(app_dir),
            timeout=timeout,
            cwd=Path.cwd(),
            stdout_path=work / "logs" / f"check-note-{i}.out",
            stderr_path=work / "logs" / f"check-note-{i}.err",
        )
        payload = load_json_file(Path(run["stdout"]))
        if isinstance(payload, dict) and isinstance(payload.get("files"), list):
            run["ok"] = payload.get("ok")
            run["files_checked"] = len(payload["files"])
            run["hints"] = sum(len(f.get("hints", [])) for f in payload["files"])
        runs.append(run)
    summary = summarize_runs(runs)
    for key in ("ok", "files_checked", "hints"):
        summary[key] = runs[-1].get(key) if runs else None
    summary["all_runs"] = runs
    return summary


# ---------------------------------------------------------------------------
# Local Hub sync
# ---------------------------------------------------------------------------


def free_port() -> int:
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as sock:
        sock.bind(("127.0.0.1", 0))
        return guard_port(int(sock.getsockname()[1]))


def http_json(url: str, timeout: float = 2.0) -> dict | None:
    try:
        with urllib.request.urlopen(url, timeout=timeout) as resp:
            return json.loads(resp.read().decode("utf-8"))
    except Exception:
        return None


def start_hub(bin_path: Path, hub_data: Path, port: int, work: Path) -> tuple[subprocess.Popen, dict]:
    hub_data.mkdir(parents=True, exist_ok=True)
    url = f"http://127.0.0.1:{port}"
    hub_out = work / "logs" / "hub-serve.out"
    hub_err = work / "logs" / "hub-serve.err"
    hub_out.parent.mkdir(parents=True, exist_ok=True)
    proc = subprocess.Popen(
        [str(bin_path), "serve", "--bind", f"127.0.0.1:{port}", "--data", str(hub_data), "--token", HUB_TOKEN],
        env=base_env(work / "app-hub"),
        cwd=str(Path.cwd()),
        stdout=hub_out.open("wb"),
        stderr=hub_err.open("wb"),
        stdin=subprocess.DEVNULL,
        start_new_session=True,
    )
    deadline = time.time() + 20
    while time.time() < deadline:
        if proc.poll() is not None:
            break
        health = http_json(url + "/health")
        if health:
            return proc, health
        time.sleep(0.2)
    raise RuntimeError(f"hub 未在 20s 内就绪（bind {url}）；见 {hub_err}")


def stop_hub(proc: subprocess.Popen) -> None:
    if proc.poll() is not None:
        return
    try:
        os.killpg(proc.pid, 15)
    except OSError:
        proc.terminate()
    try:
        proc.wait(timeout=10)
    except subprocess.TimeoutExpired:
        try:
            os.killpg(proc.pid, 9)
        except OSError:
            proc.kill()
        proc.wait(timeout=5)


def sync_once(bin_path: Path, app_dir: Path, vault: Path, work: Path, label: str, timeout: float) -> dict:
    run = run_measured(
        [str(bin_path), "sync", "--vault", str(vault), "--json"],
        env=base_env(app_dir),
        timeout=timeout,
        cwd=Path.cwd(),
        stdout_path=work / "logs" / f"sync-{label}.out",
        stderr_path=work / "logs" / f"sync-{label}.err",
    )
    payload = load_json_file(Path(run["stdout"]))
    run["label"] = label
    run["json"] = payload if isinstance(payload, dict) else None
    if isinstance(payload, dict):
        for key in (
            "ok", "backend", "uploaded", "downloaded", "skipped", "conflicts",
            "deleted_remote", "pruned", "errors", "summary", "duration_ms", "seq",
        ):
            if key in payload:
                run[key] = payload[key]
    return run


def bench_hub_sync(bin_path: Path, vault: Path, bench_dir: Path, work: Path, timeout: float) -> dict:
    hub_data = bench_dir / "hub-tmp"
    app_dir = work / "app-sync"
    app_dir.mkdir(parents=True, exist_ok=True)
    port = free_port()
    proc = None
    result: dict = {"skipped": False, "hub_port": port}
    try:
        proc, health = start_hub(bin_path, hub_data, port, work)
        url = f"http://127.0.0.1:{port}"
        result["hub_url"] = url
        result["hub_health_start"] = health
        config = bench_config(vault)
        config["sync"].update({"enabled": True, "hub_url": url, "hub_token": HUB_TOKEN})
        (app_dir / "config.json").write_text(json.dumps(config, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")

        eprint("[bench] sync: first round (all notes)")
        first = sync_once(bin_path, app_dir, vault, work, "first", timeout)
        result["first"] = first
        eprint(f"[bench] sync: first round uploaded={first.get('uploaded')} duration_ms={first.get('duration_ms')}")

        if first.get("timed_out") or first.get("code") != 0:
            result["noop"] = {"skipped": True, "reason": "first round did not complete"}
            eprint("[bench] sync: skipping the no-op round (first round failed)")
        else:
            eprint("[bench] sync: second round (no changes expected)")
            second = sync_once(bin_path, app_dir, vault, work, "noop", timeout)
            result["noop"] = second
            eprint(f"[bench] sync: no-op uploaded={second.get('uploaded')} skipped={second.get('skipped')}")
        result["hub_end"] = {
            "health": http_json(url + "/health"),
            "serve_vmhwm_kb": proc_vmhwm_kb(proc.pid),
            "hub_data_bytes": dir_size(hub_data),
        }
    except Exception as exc:  # noqa: BLE001 - record, never crash the suite
        result["skipped"] = True
        result["reason"] = f"{type(exc).__name__}: {exc}"
        eprint(f"[bench] sync skipped: {result['reason']}")
    finally:
        if proc is not None:
            if "hub_end" not in result:
                result["hub_end"] = {}
            result["hub_end"]["serve_vmhwm_kb_before_stop"] = proc_vmhwm_kb(proc.pid)
            stop_hub(proc)
            result["hub_stopped"] = proc.poll() is not None
        shutil.rmtree(hub_data, ignore_errors=True)
        result["hub_tmp_removed"] = not hub_data.exists()
    return result


# ---------------------------------------------------------------------------
# AI smoke
# ---------------------------------------------------------------------------


def ai_smoke(base_url: str, model: str, key: str, timeout: float) -> dict:
    url = base_url.rstrip("/") + "/chat/completions"
    attempts = []
    started = time.perf_counter()
    for i in range(3):
        max_tokens = 1024 if i == 0 else 2048
        payload = {
            "model": model,
            "messages": [{"role": "user", "content": "用一句中文回答：1+1 等于几？"}],
            "max_tokens": max_tokens,
            "temperature": 0,
        }
        headers = {"Content-Type": "application/json", "Authorization": f"Bearer {key}"}
        request = urllib.request.Request(
            url, data=json.dumps(payload).encode("utf-8"), headers=headers, method="POST"
        )
        attempt_started = time.perf_counter()
        entry: dict = {"attempt": i + 1, "max_tokens": max_tokens}
        try:
            with urllib.request.urlopen(request, timeout=timeout) as resp:
                status = resp.status
                body = resp.read().decode("utf-8", "replace")
        except urllib.error.HTTPError as exc:
            status = exc.code
            body = exc.read().decode("utf-8", "replace")[:2000]
        except Exception as exc:  # noqa: BLE001 - timeout/connection errors are results too
            status = None
            body = ""
            entry["error"] = f"{type(exc).__name__}: {exc}"
        entry["status"] = status
        entry["wall_ms"] = round((time.perf_counter() - attempt_started) * 1000.0, 1)
        content = ""
        if body:
            try:
                data = json.loads(body)
            except ValueError:
                data = None
            if isinstance(data, dict):
                if isinstance(data.get("error"), (dict, str)):
                    entry["api_error"] = str(data["error"])[:500]
                choices = data.get("choices")
                if isinstance(choices, list) and choices:
                    message = choices[0].get("message") or {}
                    content = message.get("content") or ""
                    reasoning = message.get("reasoning_content") or message.get("reasoning") or ""
                    entry["finish_reason"] = choices[0].get("finish_reason")
                    entry["reasoning_len"] = len(reasoning)
                entry["usage"] = data.get("usage")
        entry["content_len"] = len(content)
        entry["content_nonempty"] = bool(content.strip())
        entry["content_preview"] = content.strip()[:120]
        attempts.append(entry)
        retryable = status is None or status == 429 or (status is not None and status >= 500)
        if status == 200 and entry["content_nonempty"]:
            break
        if not retryable and not (status == 200 and not entry["content_nonempty"]):
            break
        time.sleep(4 * (i + 1))
    last = attempts[-1] if attempts else {}
    return {
        "url": url,
        "model": model,
        "key_used": "RUNENOTE_BENCH_AI_KEY" if os.environ.get("RUNENOTE_BENCH_AI_KEY") else "local placeholder",
        "wall_ms_total": round((time.perf_counter() - started) * 1000.0, 1),
        "attempts": attempts,
        "status": last.get("status"),
        "http_429": any(a.get("status") == 429 for a in attempts),
        "content_nonempty": bool(last.get("content_nonempty")),
        "content_len": last.get("content_len"),
        "note": "直接 HTTP 冒烟，不等于 GUI 全链路（不经过 RuneNote 的 AI 面板）。",
    }


# ---------------------------------------------------------------------------
# Main
# ---------------------------------------------------------------------------


def parse_args(argv: list[str]) -> argparse.Namespace:
    parser = argparse.ArgumentParser(
        description="RuneNote real-vault benchmark: mirror ~/notes into an isolated bench vault, "
                    "then measure the installed release binary (scenes, check-note, local Hub sync, AI smoke).",
        formatter_class=argparse.ArgumentDefaultsHelpFormatter,
    )
    parser.add_argument("--source", type=Path, default=DEFAULT_SOURCE, help="real notes directory (read-only)")
    parser.add_argument("--bench-dir", type=Path, default=DEFAULT_BENCH_DIR, help="isolated bench directory")
    parser.add_argument("--mode", choices=("hardlink", "copy"), default="hardlink",
                        help="mirror mode; hardlink is read-only (shares inodes with the source)")
    parser.add_argument("--limit", type=int, default=None, help="mirror only the first N .md files")
    parser.add_argument("--bin", type=Path, default=None,
                        help="runenote binary (default: ~/.config/runenote/bin/runenote-<current>)")
    parser.add_argument("--skip-sync", action="store_true", help="skip the local Hub sync round-trip")
    parser.add_argument("--skip-ai", action="store_true", help="skip the AI HTTP smoke request")
    parser.add_argument("--reuse-vault", action="store_true", help="do not re-mirror an existing bench vault")
    parser.add_argument("--scene-timeout", type=float, default=300.0, help="seconds per scene render")
    parser.add_argument("--check-timeout", type=float, default=300.0, help="seconds per check-note run")
    parser.add_argument("--sync-timeout", type=float, default=1800.0, help="seconds per sync command")
    parser.add_argument("--ai-timeout", type=float, default=180.0, help="seconds per AI HTTP request")
    parser.add_argument("--ai-base", default=DEFAULT_AI_BASE, help="OpenAI-compatible base URL")
    parser.add_argument("--ai-model", default=DEFAULT_AI_MODEL, help="model name for the AI smoke")
    parser.add_argument("--out", type=Path, default=None, help="write raw results as JSON to this file")
    return parser.parse_args(argv)


def main(argv: list[str]) -> int:
    args = parse_args(argv)
    bin_path = resolve_bin(args.bin)
    source = args.source.expanduser().resolve()
    bench_dir = args.bench_dir.expanduser().resolve()
    if not source.is_dir():
        eprint(f"错误：source 目录不存在：{source}")
        return 2
    if args.limit is not None and args.limit < 1:
        eprint("错误：--limit 至少为 1")
        return 2
    guard_paths(source, bench_dir)

    vault = bench_dir / "vault"
    app_dir = bench_dir / "app"
    bench_dir.mkdir(parents=True, exist_ok=True)
    work = Path(tempfile.mkdtemp(prefix="runenote-realbench-"))
    started = time.time()
    results: dict = {
        "meta": {
            "script": str(Path(__file__).resolve()),
            "source": str(source),
            "bench_dir": str(bench_dir),
            "vault": str(vault),
            "app_dir": str(app_dir),
            "bin": str(bin_path),
            "bin_size_bytes": bin_path.stat().st_size,
            "bin_mtime": time.strftime("%Y-%m-%dT%H:%M:%S", time.localtime(bin_path.stat().st_mtime)),
            "mode": args.mode,
            "limit": args.limit,
            "reuse_vault": args.reuse_vault,
            "sync_enabled": not args.skip_sync,
            "ai_enabled": not args.skip_ai,
            "started_at": time.strftime("%Y-%m-%dT%H:%M:%S%z"),
        },
        "machine": machine_specs(),
    }
    eprint(f"[bench] binary: {bin_path}")
    eprint(f"[bench] source: {source} -> vault: {vault} ({args.mode})")

    before_sig = source_signature(source)
    results["source_before"] = {
        "md_files": len(before_sig),
        "bytes": sum(size for size, _ in before_sig.values()),
    }

    try:
        if args.reuse_vault and vault.is_dir():
            eprint("[bench] reusing existing bench vault")
            results["mirror"] = {"reused": True, "files": count_vault_md(vault)["files"]}
        else:
            eprint("[bench] mirroring .md files (source is read-only)")
            results["mirror"] = mirror_vault(source, vault, args.mode, args.limit)
            eprint(
                f"[bench] mirrored {results['mirror']['files']} notes, "
                f"{human_bytes(results['mirror']['bytes'])}, outcomes {results['mirror']['outcomes']}"
            )
        counts = count_vault_md(vault)
        results["vault"] = counts
        results["mirror_counts_equal"] = (
            args.limit is not None
            or (counts["files"] == len(before_sig) and counts["bytes"] == results["source_before"]["bytes"])
        )
        results["app_config"] = str(write_bench_config(app_dir, vault))
        results["readme"] = str(write_readme(bench_dir, vault, counts, results.get("mirror")))
        eprint(f"[bench] app config + README written ({app_dir})")

        version = run_measured(
            [str(bin_path), "--version"],
            env=base_env(app_dir),
            timeout=30,
            cwd=Path.cwd(),
            stdout_path=work / "logs" / "version.out",
            stderr_path=work / "logs" / "version.err",
        )
        results["meta"]["bin_version"] = read_text(Path(version["stdout"])).strip()

        results["scenes"] = bench_scenes(bin_path, vault, app_dir, work, args.scene_timeout)
        results["cli"] = {"check_note_all": bench_check_note(bin_path, vault, app_dir, work, args.check_timeout)}

        if args.skip_sync:
            results["sync"] = {"skipped": True, "reason": "--skip-sync"}
        else:
            results["sync"] = bench_hub_sync(bin_path, vault, bench_dir, work, args.sync_timeout)

        if args.skip_ai:
            results["ai"] = {"skipped": True, "reason": "--skip-ai"}
        else:
            eprint(f"[bench] AI smoke: {args.ai_base} model {args.ai_model}")
            key = os.environ.get("RUNENOTE_BENCH_AI_KEY") or "local"
            results["ai"] = ai_smoke(args.ai_base, args.ai_model, key, args.ai_timeout)
    finally:
        # The persistent bench app config always ends in the safe state.
        write_bench_config(app_dir, vault)
        after_sig = source_signature(source)
        results["source_after"] = {
            "md_files": len(after_sig),
            "bytes": sum(size for size, _ in after_sig.values()),
        }
        results["source_unchanged"] = diff_signatures(before_sig, after_sig)
        results["meta"]["elapsed_s"] = round(time.time() - started, 1)
        results["meta"]["workdir"] = str(work)
        shutil.rmtree(work, ignore_errors=True)
        shutil.rmtree(bench_dir / "hub-tmp", ignore_errors=True)

    summary = compact_summary(results)
    print(json.dumps(summary, ensure_ascii=False, indent=2))
    if args.out:
        args.out.parent.mkdir(parents=True, exist_ok=True)
        args.out.write_text(json.dumps(results, ensure_ascii=False, indent=2), encoding="utf-8")
        eprint(f"[bench] raw results written to {args.out}")
    if not results.get("source_unchanged", {}).get("unchanged", True):
        eprint("[bench] ERROR: source tree changed during the run!")
        return 1
    return 0


def compact_summary(results: dict) -> dict:
    mirror = results.get("mirror", {})
    scenes = results.get("scenes", {})
    cli = results.get("cli", {}).get("check_note_all", {})
    sync = results.get("sync", {})
    ai = results.get("ai", {})
    summary = {
        "bin": results["meta"].get("bin"),
        "bin_version": results["meta"].get("bin_version"),
        "source": results["meta"].get("source"),
        "vault": results.get("vault"),
        "mirror": {
            k: mirror.get(k)
            for k in ("mode", "files", "bytes", "outcomes", "hardlink_fallbacks", "inode_matches", "nlink_hist", "elapsed_ms")
        },
        "mirror_counts_equal": results.get("mirror_counts_equal"),
        "scenes": {
            scene: [
                {
                    "wall_ms": r["wall_ms"],
                    "first_frame_ms": r.get("first_frame_ms"),
                    "max_rss_kb": r["max_rss_kb"],
                    "png_bytes": r.get("png_bytes"),
                    "gpu_fallback": r.get("gpu_fallback"),
                }
                for r in runs
            ]
            for scene, runs in scenes.items()
        },
        "check_note_all": {
            k: cli.get(k)
            for k in ("wall_ms_min", "wall_ms_median", "wall_ms_max", "max_rss_kb", "files_checked", "hints", "ok")
        },
        "sync": (
            sync
            if sync.get("skipped")
            else {
                "hub_url": sync.get("hub_url"),
                "first": {
                    k: sync.get("first", {}).get(k)
                    for k in ("wall_ms", "duration_ms", "uploaded", "skipped", "errors", "seq", "max_rss_kb")
                },
                "noop": {
                    k: sync.get("noop", {}).get(k)
                    for k in ("wall_ms", "duration_ms", "uploaded", "skipped", "errors", "seq", "max_rss_kb")
                },
                "hub_end": sync.get("hub_end"),
                "hub_stopped": sync.get("hub_stopped"),
                "hub_tmp_removed": sync.get("hub_tmp_removed"),
            }
        ),
        "ai": ai,
        "source_unchanged": results.get("source_unchanged"),
        "elapsed_s": results["meta"].get("elapsed_s"),
    }
    return summary


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
