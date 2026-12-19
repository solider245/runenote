#!/usr/bin/env python3
"""Repeatable scale benchmark for RuneNote vaults (L1 `vault-bench`, v0.3.4).

What it does
------------
1. Generates a throw-away vault in the system temp directory (never the real
   vault): Chinese file names, nested sub-directories, frontmatter, wikilinks and
   1-20 KB notes. Default is 8000 notes (~90-110 MB).
2. Measures the current `target/debug/runenote` (or `--bin <path>`):
   - headless scenes: `--scene home --snap` and `--scene search --snap`,
     first and second invocation, against an empty-vault baseline;
   - CLI: `template list --json --vault`, `check-note --all --json --vault`
     (the latter is the closest CLI-visible "scan + read every note" cost);
   - optionally a local Hub round-trip: `runenote serve` on an ephemeral port,
     first push, no-op incremental, pull into an empty vault, incremental
     push/pull after touching a few notes.
3. Prints a compact summary and, with `--out`, writes the raw numbers as JSON.

Peak RSS comes from `os.wait4` (`ru_maxrss`, per child) and, for the long-lived
`serve` process, `/proc/<pid>/status` `VmHWM`. No third-party modules are used.

The vault, app dirs and Hub data live under one temp directory that is removed
at the end unless `--keep` is given. No command ever receives the real vault or
the production Hub (8787) as an argument.

Example
-------
    ./scripts/bench-vault.py --notes 8000 --out /tmp/runenote-bench.json
"""

from __future__ import annotations

import argparse
import json
import os
import platform
import random
import re
import shutil
import socket
import subprocess
import sys
import tempfile
import threading
import time
import urllib.request
from pathlib import Path

DEFAULT_NOTES = 8000
DEFAULT_SEED = 20261220
DEFAULT_RUNS = 3
SCRIPT_DIR = Path(__file__).resolve().parent
REPO_ROOT = SCRIPT_DIR.parent
DEFAULT_BIN = REPO_ROOT / "target" / "debug" / "runenote"
HUB_TOKEN = "bench-hub-token"

# ---------------------------------------------------------------------------
# Small helpers
# ---------------------------------------------------------------------------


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


def machine_specs(tmp_base: Path) -> dict:
    cpu = platform.processor() or ""
    try:
        for line in read_text(Path("/proc/cpuinfo")).splitlines():
            if line.startswith("model name"):
                cpu = line.split(":", 1)[1].strip()
                break
    except OSError:
        pass
    os_name = platform.platform()
    try:
        for line in read_text(Path("/etc/os-release")).splitlines():
            if line.startswith("PRETTY_NAME="):
                os_name = line.split("=", 1)[1].strip().strip('"')
                break
    except OSError:
        pass
    mem_total = None
    try:
        for line in read_text(Path("/proc/meminfo")).splitlines():
            if line.startswith("MemTotal:"):
                mem_total = int(line.split()[1]) * 1024
                break
    except OSError:
        pass
    disk = shutil.disk_usage(tmp_base)
    return {
        "os": os_name,
        "kernel": platform.release(),
        "arch": platform.machine(),
        "cpu": cpu,
        "cpu_count": os.cpu_count(),
        "memory_bytes": mem_total,
        "python": platform.python_version(),
        "tmp_dir": str(tmp_base),
        "tmp_free_bytes": disk.free,
    }


# ---------------------------------------------------------------------------
# Vault generation
# ---------------------------------------------------------------------------

DIRS = [
    "学习/编程/Rust",
    "学习/读书",
    "工作/会议",
    "工作/周报",
    "项目/RuneNote/设计",
    "项目/RuneNote/运维",
    "生活/日记/2026",
    "生活/菜谱",
    "归档/2025",
    "收件箱",
]
ADJECTIVES = [
    "安静的", "锋利的", "缓慢的", "明亮的", "旧的", "新的", "零散的", "完整的",
    "临时的", "长期的", "北方的", "冬天的", "纸上的", "深夜的", "清晨的", "远处的",
]
NOUNS = [
    "紫水晶", "项目复盘", "读书笔记", "会议纪要", "旅行清单", "代码片段", "灵感",
    "菜谱", "周报", "设计稿", "数据模型", "运维手册", "面试准备", "电影清单",
    "健身计划", "财务记录", "产品需求", "论文摘要", "方言", "咖啡",
]
PARAGRAPHS = [
    "这一段用来模拟真实笔记里的长段落：有叙述、有细节，也有偶尔出现的英文术语，比如 cache、render、scan 和 sync。",
    "先把问题写清楚，再记录尝试过的方案。大多数时候，真正有用的不是结论，而是当时为什么排除了另外两条路。",
    "今天的进度比预期慢，原因是环境里没有 GPU，所有画面都由 CPU 绘制。好在功能验证不受影响。",
    "清单：确认输入、确认输出、确认失败时的行为。三步都过了，才算这件事真的做完。",
    "引用一段别人的话：好的工具应该让人忘记工具本身，只记得自己想做的事情。",
    "数据口径很重要。同一个「耗时」可能指进程总时间、首帧时间，或者某一段内部逻辑的时间，报告里必须写清楚。",
    "临时目录里的东西可以随便改，但真实 vault 不行。这条规则在脚本里要写成硬约束，而不是口头约定。",
    "如果一段代码需要注释才能看懂，也许应该先试着把它变简单；如果还是看不懂，再写注释。",
    "```rust\nlet started = Instant::now();\nlet (notes, dirs) = scan(&root);\n```",
    "副作用要收敛到边缘：读文件、写文件、发请求。中间那层最好只有纯函数，方便测试。",
    "记录一次失败：端口被占用，服务起不来。后来改成先向系统要一个空闲端口，再启动。",
    "中文文件名、空格、括号和 emoji 都应该被当成正常输入，而不是需要用户改名的例外。",
    "性能问题通常不是某一个点，而是一条链：扫描、读文件、解析、渲染、写盘。先量再改。",
    "备份的意义不在于备份本身，而在于恢复演练。没有演练过的备份，只能算半个备份。",
    "一个小技巧：把 --help 的输出也纳入测试，帮助文本和真实参数不一致时，测试会先发现。",
    "关于取舍：debug 构建慢但信息多；release 构建快但符号少。基准要写清楚用的是哪一种。",
    "任务拆小之后，每一步都可以独立验收，出错时也更容易回退。",
    "结尾留一个 TODO：下次记得在同一台机器、同样的电源模式下重跑，数字才有可比性。",
]
FRONTMATTER_KINDS = ["note", "daily", "report", "decision", "checklist"]


def make_names(count: int, rng: random.Random) -> list[str]:
    """Stable Chinese note names (file stem), index 0 is the welcome note."""
    names = ["欢迎"]
    for i in range(1, count):
        adj = ADJECTIVES[rng.randrange(len(ADJECTIVES))]
        noun = NOUNS[rng.randrange(len(NOUNS))]
        names.append(f"{i:05d}-{adj}{noun}")
    return names


def pad_to_bytes(text: str, target: int, unit: str) -> str:
    """Append `unit` until the UTF-8 size is close to `target` (never over)."""
    size = len(text.encode("utf-8"))
    if size >= target:
        return text
    repeats = (target - size) // max(1, len(unit.encode("utf-8")))
    text += unit * repeats
    size = len(text.encode("utf-8"))
    remaining = target - size
    if remaining > 0:
        text += unit.encode("utf-8")[:remaining].decode("utf-8", "ignore")
    return text


def generate_vault(root: Path, count: int, seed: int) -> dict:
    rng = random.Random(seed)
    names = make_names(count, rng)
    root.mkdir(parents=True, exist_ok=True)
    total_bytes = 0
    sizes: list[int] = []
    frontmatter_count = 0
    wikilinks = 0
    for i, stem in enumerate(names):
        rel_dir = "" if i == 0 else DIRS[(i * 7 + rng.randrange(len(DIRS))) % len(DIRS)]
        directory = root / rel_dir if rel_dir else root
        directory.mkdir(parents=True, exist_ok=True)
        title = stem
        frontmatter = ""
        if i == 0 or rng.random() < 0.9:
            kind = FRONTMATTER_KINDS[rng.randrange(len(FRONTMATTER_KINDS))]
            frontmatter = (
                "---\n"
                f"title: {title}\n"
                f"kind: {kind}\n"
                f"tags: [bench, 中文, {NOUNS[i % len(NOUNS)]}]\n"
                f"created: 2026-12-{(i % 28) + 1:02d}\n"
                "---\n"
            )
            frontmatter_count += 1
        body = [f"# {title}\n"]
        if i == 0:
            body.append("\n这是基准测试生成的欢迎笔记，用来让 headless home 场景有固定的打开目标。\n")
        links = 1 if count < 4 else rng.randint(1, 3)
        linked = []
        for k in range(links):
            other = names[(i * 31 + 7 + k * 17) % count]
            if other != stem:
                linked.append(f"[[{other}]]")
        if linked:
            wikilinks += len(linked)
            body.append("\n相关笔记：" + "、".join(linked) + "\n")
        for heading in ("背景", "细节", "结论"):
            body.append(f"\n## {heading}\n\n")
            body.append(rng.choice(PARAGRAPHS) + "\n")
            if rng.random() < 0.5:
                body.append("- " + rng.choice(PARAGRAPHS) + "\n")
        # Only a handful of notes carry the search keyword, so the search scene
        # has to read every body instead of stopping at the 100-hit cap.
        if i > 0 and i % 1600 == 0:
            body.append("\n关键词：紫水晶出现在这里，用来验证正文搜索。\n")
        target = rng.randint(1024, 20480)
        text = frontmatter + "".join(body)
        text = pad_to_bytes(text, target, rng.choice(PARAGRAPHS) + "\n")
        if not text.endswith("\n"):
            text += "\n"
        data = text.encode("utf-8")
        (directory / f"{stem}.md").write_bytes(data)
        total_bytes += len(data)
        sizes.append(len(data))
    sizes.sort()
    return {
        "path": str(root),
        "notes": count,
        "dirs": 1 + len(DIRS),
        "bytes": total_bytes,
        "min_bytes": sizes[0],
        "max_bytes": sizes[-1],
        "avg_bytes": total_bytes // max(1, len(sizes)),
        "median_bytes": sizes[len(sizes) // 2],
        "frontmatter_notes": frontmatter_count,
        "wikilinks": wikilinks,
    }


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
        # Keep Popen's bookkeeping consistent after reaping by hand.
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
    # Keep the benchmark away from anything a user configured globally.
    env.pop("RUNENOTE_VAULT", None)
    env.pop("RUNENOTE_HUB_TOKEN", None)
    env.pop("RUNENOTE_HUB_DATA", None)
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


FIRST_FRAME_RE = re.compile(r"first frame ([0-9.]+) ms")
SCAN_LOG_RE = re.compile(r"scan (\d+) notes in (\d+) ms")


def scene_metrics(run: dict) -> dict:
    text = read_text(Path(run["stderr"]))
    out = dict(run)
    match = FIRST_FRAME_RE.search(text)
    out["first_frame_ms"] = float(match.group(1)) if match else None
    gpu = re.search(r"gpu init ([0-9.]+) ms", text)
    out["gpu_init_ms"] = float(gpu.group(1)) if gpu else None
    out["gpu_fallback"] = "falling back to CpuPainter" in text
    scan = SCAN_LOG_RE.search(text)
    out["scan_log"] = scan.group(0) if scan else None
    return out


def load_json_file(path: Path) -> object | None:
    try:
        return json.loads(read_text(path))
    except (OSError, ValueError):
        return None


def free_port() -> int:
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as sock:
        sock.bind(("127.0.0.1", 0))
        return int(sock.getsockname()[1])


def http_json(url: str, timeout: float = 2.0) -> dict | None:
    try:
        with urllib.request.urlopen(url, timeout=timeout) as resp:
            return json.loads(resp.read().decode("utf-8"))
    except Exception:
        return None


def write_sync_config(app_dir: Path, vault: Path, hub_url: str | None = None) -> None:
    app_dir.mkdir(parents=True, exist_ok=True)
    sync = {"enabled": True}
    if hub_url:
        sync["hub_url"] = hub_url
        sync["hub_token"] = HUB_TOKEN
    config = {"vault_path": str(vault), "sync": sync}
    (app_dir / "config.json").write_text(json.dumps(config, ensure_ascii=False), encoding="utf-8")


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
# Benchmark sections
# ---------------------------------------------------------------------------


def bench_scenes(bin_path: Path, vault: Path, empty_vault: Path, work: Path, timeout: float) -> dict:
    scenes: dict[str, object] = {}
    shots = work / "shots"
    shots.mkdir(parents=True, exist_ok=True)
    app = work / "app-scene"

    def one(scene: str, vault_path: Path, label: str) -> dict:
        run = run_measured(
            [str(bin_path), "--vault", str(vault_path), "--scene", scene, "--snap", str(shots / f"{label}.png")],
            env=base_env(app),
            timeout=timeout,
            cwd=REPO_ROOT,
            stdout_path=work / "logs" / f"scene-{label}.out",
            stderr_path=work / "logs" / f"scene-{label}.err",
        )
        metrics = scene_metrics(run)
        png = shots / f"{label}.png"
        metrics["png_bytes"] = png.stat().st_size if png.exists() else None
        metrics["label"] = label
        return metrics

    eprint("[bench] scene: empty-vault home baseline")
    baseline = one("home", empty_vault, "home-empty")
    scenes["home_empty"] = baseline
    eprint("[bench] scene: home on scale vault (first / second)")
    home = [one("home", vault, "home-1"), one("home", vault, "home-2")]
    scenes["home"] = home
    eprint("[bench] scene: search on scale vault (first / second)")
    search = [one("search", vault, "search-1"), one("search", vault, "search-2")]
    scenes["search"] = search
    base_wall = baseline["wall_ms"]
    scenes["derived"] = {
        "home_minus_empty_wall_ms": round(home[0]["wall_ms"] - base_wall, 1),
        "search_minus_empty_wall_ms": round(search[0]["wall_ms"] - base_wall, 1),
        "note": "Difference to the empty-vault home scene, i.e. vault-dependent work "
                "(scan + open note + search); it is NOT a pure scan measurement.",
    }
    return scenes


def bench_cli(bin_path: Path, vault: Path, work: Path, runs: int, timeout: float) -> dict:
    app = work / "app-cli"
    config = {"vault_path": str(vault)}
    app.mkdir(parents=True, exist_ok=True)
    (app / "config.json").write_text(json.dumps(config), encoding="utf-8")
    specs = {
        "template_list": [str(bin_path), "template", "list", "--json", "--vault", str(vault)],
        "check_note_all": [str(bin_path), "check-note", "--all", "--json", "--vault", str(vault)],
    }
    results: dict[str, object] = {}
    for name, cmd in specs.items():
        runs_out = []
        for i in range(runs):
            run = run_measured(
                cmd,
                env=base_env(app),
                timeout=timeout,
                cwd=REPO_ROOT,
                stdout_path=work / "logs" / f"cli-{name}-{i + 1}.out",
                stderr_path=work / "logs" / f"cli-{name}-{i + 1}.err",
            )
            runs_out.append(run)
        summary = summarize_runs(runs_out)
        summary["all_runs"] = runs_out
        if name == "template_list":
            payload = load_json_file(Path(runs_out[-1]["stdout"]))
            summary["templates"] = len(payload) if isinstance(payload, list) else None
        if name == "check_note_all":
            payload = load_json_file(Path(runs_out[-1]["stdout"]))
            if isinstance(payload, dict) and isinstance(payload.get("files"), list):
                files = payload["files"]
                summary["files_checked"] = len(files)
                summary["hints"] = sum(len(f.get("hints", [])) for f in files)
        results[name] = summary
        eprint(f"[bench] CLI {name}: median {summary['wall_ms_median']} ms")
    return results


def start_hub(bin_path: Path, work: Path, hub_data: Path, bind_port: int) -> tuple[subprocess.Popen, dict, Path, Path]:
    hub_data.mkdir(parents=True, exist_ok=True)
    url = f"http://127.0.0.1:{bind_port}"
    hub_out = work / "logs" / "hub-serve.out"
    hub_err = work / "logs" / "hub-serve.err"
    hub_out.parent.mkdir(parents=True, exist_ok=True)
    env = base_env(work / "app-hub")
    proc = subprocess.Popen(
        [str(bin_path), "serve", "--bind", f"127.0.0.1:{bind_port}", "--data", str(hub_data), "--token", HUB_TOKEN],
        env=env,
        cwd=str(REPO_ROOT),
        stdout=hub_out.open("wb"),
        stderr=hub_err.open("wb"),
        stdin=subprocess.DEVNULL,
        start_new_session=True,
    )
    deadline = time.time() + 20
    health = None
    while time.time() < deadline:
        if proc.poll() is not None:
            break
        health = http_json(url + "/health")
        if health:
            return proc, health, hub_out, hub_err
        time.sleep(0.2)
    raise RuntimeError(f"hub 未在 20s 内就绪（bind {url}）；见 {hub_err}")


def verify_vaults(source: Path, pulled: Path) -> dict:
    """Compare note count and total bytes of two vaults (cheap end-to-end pull check)."""
    src = sorted(source.rglob("*.md"))
    dst = sorted(pulled.rglob("*.md"))
    src_bytes = sum(p.stat().st_size for p in src)
    dst_bytes = sum(p.stat().st_size for p in dst)
    return {
        "source_notes": len(src),
        "pulled_notes": len(dst),
        "source_bytes": src_bytes,
        "pulled_bytes": dst_bytes,
        "equal": len(src) == len(dst) and src_bytes == dst_bytes,
    }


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
        cwd=REPO_ROOT,
        stdout_path=work / "logs" / f"sync-{label}.out",
        stderr_path=work / "logs" / f"sync-{label}.err",
    )
    payload = load_json_file(Path(run["stdout"]))
    run["label"] = label
    run["json"] = payload if isinstance(payload, dict) else None
    if isinstance(payload, dict):
        for key in ("ok", "backend", "uploaded", "downloaded", "skipped", "conflicts", "errors", "duration_ms", "seq", "summary"):
            if key in payload:
                run[key] = payload[key]
    return run


def bench_hub_sync(
    bin_path: Path,
    vault: Path,
    work: Path,
    *,
    timeout: float,
    incremental_notes: int = 5,
) -> dict:
    hub_data = work / "hub-data"
    app_a = work / "app-hub-a"
    app_b = work / "app-hub-b"
    vault_b = work / "vault-b"
    vault_b.mkdir(parents=True, exist_ok=True)
    port = free_port()
    proc = None
    result: dict[str, object] = {"skipped": False}
    try:
        proc, health, _, _ = start_hub(bin_path, work, hub_data, port)
        url = f"http://127.0.0.1:{port}"
        result["hub_url"] = url
        result["hub_health_start"] = health
        write_sync_config(app_a, vault, url)
        write_sync_config(app_b, vault_b, url)

        eprint("[bench] hub sync: first push of scale vault")
        first_push = sync_once(bin_path, app_a, vault, work, "a-first-push", timeout)
        result["first_push"] = first_push

        eprint("[bench] hub sync: no-op incremental")
        noop = sync_once(bin_path, app_a, vault, work, "a-noop", timeout)
        result["incremental_noop"] = noop

        eprint("[bench] hub sync: pull into empty vault")
        first_pull = sync_once(bin_path, app_b, vault_b, work, "b-first-pull", timeout)
        result["first_pull"] = first_pull
        result["pull_verification"] = verify_vaults(vault, vault_b)

        # Touch a few notes so the next round is a real incremental transfer.
        touched = []
        files = sorted(p for p in vault.rglob("*.md"))[:incremental_notes]
        for path in files:
            with path.open("ab") as fh:
                fh.write("\n增量基准标记 2026-12-20\n".encode("utf-8"))
            touched.append(str(path.relative_to(vault)))
        result["touched_notes"] = touched

        eprint("[bench] hub sync: incremental push of touched notes")
        inc_push = sync_once(bin_path, app_a, vault, work, "a-inc-push", timeout)
        result["incremental_push"] = inc_push

        eprint("[bench] hub sync: incremental pull of touched notes")
        inc_pull = sync_once(bin_path, app_b, vault_b, work, "b-inc-pull", timeout)
        result["incremental_pull"] = inc_pull

        result["final_verification"] = verify_vaults(vault, vault_b)
        result["hub_end"] = {
            "health": http_json(url + "/health"),
            "serve_vmhwm_kb": proc_vmhwm_kb(proc.pid),
            "hub_data_bytes": dir_size(hub_data),
        }
    except Exception as exc:  # noqa: BLE001 - benchmark records, never crashes the suite
        result["skipped"] = True
        result["reason"] = f"{type(exc).__name__}: {exc}"
        eprint(f"[bench] hub sync skipped: {result['reason']}")
    finally:
        if proc is not None:
            if "hub_end" not in result:
                result["hub_end"] = {}
            result["hub_end"]["serve_vmhwm_kb_before_stop"] = proc_vmhwm_kb(proc.pid)
            stop_hub(proc)
    return result


# ---------------------------------------------------------------------------
# Main
# ---------------------------------------------------------------------------


def parse_args(argv: list[str]) -> argparse.Namespace:
    parser = argparse.ArgumentParser(
        description="RuneNote vault scale benchmark (temp vault, stdlib only).",
        formatter_class=argparse.ArgumentDefaultsHelpFormatter,
    )
    parser.add_argument("--notes", type=int, default=DEFAULT_NOTES, help="number of .md notes to generate")
    parser.add_argument("--keep", action="store_true", help="keep the temp vault/app dirs and print their path")
    parser.add_argument("--out", type=Path, default=None, help="write raw results as JSON to this file (or dir)")
    parser.add_argument("--bin", type=Path, default=DEFAULT_BIN, help="runenote binary to benchmark")
    parser.add_argument("--seed", type=int, default=DEFAULT_SEED, help="vault generation seed")
    parser.add_argument("--runs", type=int, default=DEFAULT_RUNS, help="repetitions for CLI measurements")
    parser.add_argument(
        "--skip-sync",
        action="store_true",
        help="skip the local Hub sync round-trip (at 8k notes the debug build needs many minutes; the 100-note smoke took ~4s to push)",
    )
    parser.add_argument("--skip-scenes", action="store_true", help="skip the headless scene renders")
    parser.add_argument("--scene-timeout", type=float, default=240.0, help="seconds per scene render")
    parser.add_argument("--cli-timeout", type=float, default=300.0, help="seconds per CLI command")
    parser.add_argument("--sync-timeout", type=float, default=600.0, help="seconds per sync command")
    parser.add_argument("--workdir", type=Path, default=None, help="temp base directory (default: system temp)")
    return parser.parse_args(argv)


def main(argv: list[str]) -> int:
    args = parse_args(argv)
    bin_path: Path = args.bin.expanduser().resolve()
    if not bin_path.is_file():
        eprint(f"错误：找不到二进制 {bin_path}")
        eprint("先构建（仓库根目录）：")
        eprint("  RUSTUP_TOOLCHAIN=1.99.1 CARGO_TARGET_DIR=target cargo build --bin runenote")
        eprint("或用 --bin <path> 指定已有二进制。")
        return 2
    if args.notes < 2:
        eprint("错误：--notes 至少为 2")
        return 2

    tmp_base = args.workdir or Path(tempfile.gettempdir())
    tmp_base.mkdir(parents=True, exist_ok=True)
    work = Path(tempfile.mkdtemp(prefix="runenote-bench-", dir=str(tmp_base)))
    vault = work / "vault"
    empty_vault = work / "vault-empty"
    (work / "logs").mkdir(parents=True, exist_ok=True)
    empty_vault.mkdir(parents=True, exist_ok=True)
    keep = args.keep
    started = time.time()
    results: dict[str, object] = {
        "meta": {
            "script": str(Path(__file__).resolve()),
            "repo": str(REPO_ROOT),
            "bin": str(bin_path),
            "bin_size_bytes": bin_path.stat().st_size,
            "bin_mtime": time.strftime("%Y-%m-%dT%H:%M:%S", time.localtime(bin_path.stat().st_mtime)),
            "notes_requested": args.notes,
            "seed": args.seed,
            "runs": args.runs,
            "started_at": time.strftime("%Y-%m-%dT%H:%M:%S%z"),
            "sync_enabled": not args.skip_sync,
            "scenes_enabled": not args.skip_scenes,
        },
        "machine": machine_specs(tmp_base),
    }
    version = run_measured(
        [str(bin_path), "--version"],
        env=base_env(work / "app-version"),
        timeout=30,
        cwd=REPO_ROOT,
        stdout_path=work / "logs" / "version.out",
        stderr_path=work / "logs" / "version.err",
    )
    results["meta"]["bin_version"] = read_text(Path(version["stdout"])).strip()
    eprint(f"[bench] binary: {bin_path} ({results['meta']['bin_version']})")

    try:
        eprint(f"[bench] generating {args.notes} notes in {vault}")
        gen_started = time.time()
        vault_stats = generate_vault(vault, args.notes, args.seed)
        vault_stats["generation_ms"] = round((time.time() - gen_started) * 1000.0, 1)
        results["vault"] = vault_stats
        eprint(
            f"[bench] vault: {vault_stats['notes']} notes, {human_bytes(vault_stats['bytes'])}, "
            f"min/avg/max {vault_stats['min_bytes']}/{vault_stats['avg_bytes']}/{vault_stats['max_bytes']} B"
        )

        if not args.skip_scenes:
            results["scenes"] = bench_scenes(bin_path, vault, empty_vault, work, args.scene_timeout)
        else:
            results["scenes"] = {"skipped": True, "reason": "--skip-scenes"}

        results["cli"] = bench_cli(bin_path, vault, work, max(1, args.runs), args.cli_timeout)

        if not args.skip_sync:
            results["hub_sync"] = bench_hub_sync(bin_path, vault, work, timeout=args.sync_timeout)
        else:
            results["hub_sync"] = {"skipped": True, "reason": "--skip-sync"}

        # Scan evidence: collect any `scan N notes in M ms` line the binary emitted,
        # plus the CLI-visible proxies. Never invent a scan number.
        logs = "\n".join(read_text(p) for p in sorted((work / "logs").glob("*.err")))
        results["scan_evidence"] = {
            "scan_log_lines": sorted(set(SCAN_LOG_RE.findall(logs))),
            "scan_log_note": "Headless scenes and the CLI do not log the scan summary; "
                             "empty list means no `scan N notes in M ms` line was available.",
            "check_note_all_median_ms": results["cli"]["check_note_all"]["wall_ms_median"],
            "scene_home_minus_empty_ms": (
                results["scenes"]["derived"]["home_minus_empty_wall_ms"]
                if isinstance(results.get("scenes"), dict) and "derived" in results["scenes"]
                else None
            ),
        }
        hub = results.get("hub_sync")
        if isinstance(hub, dict) and not hub.get("skipped"):
            results["scan_evidence"]["hub_first_push_duration_ms"] = hub["first_push"].get("duration_ms")
            results["scan_evidence"]["hub_first_pull_duration_ms"] = hub["first_pull"].get("duration_ms")
    finally:
        elapsed = time.time() - started
        results["meta"]["elapsed_s"] = round(elapsed, 1)
        results["meta"]["workdir"] = str(work)
        results["meta"]["kept"] = keep
        if not keep:
            shutil.rmtree(work, ignore_errors=True)
    results["meta"]["elapsed_s"] = round(time.time() - started, 1)

    if args.out:
        out_path = args.out
        if out_path.is_dir() or str(out_path).endswith(os.sep):
            out_path = out_path / "bench-results.json"
        out_path.parent.mkdir(parents=True, exist_ok=True)
        out_path.write_text(json.dumps(results, ensure_ascii=False, indent=2), encoding="utf-8")
        eprint(f"[bench] results written to {out_path}")

    print(json.dumps(compact_summary(results), ensure_ascii=False, indent=2))
    if keep:
        eprint(f"[bench] kept work dir: {work}")
    else:
        eprint("[bench] temp vault, app dirs and hub data removed")
    return 0


def compact_summary(results: dict) -> dict:
    scenes = results.get("scenes", {})
    cli = results.get("cli", {})
    hub = results.get("hub_sync", {})
    summary = {
        "bin": results["meta"].get("bin"),
        "vault": {
            k: results["vault"][k]
            for k in ("notes", "bytes", "min_bytes", "avg_bytes", "max_bytes")
        },
        "scenes": {},
        "cli": {
            name: {
                "median_ms": entry.get("wall_ms_median"),
                "max_rss_kb": entry.get("max_rss_kb"),
            }
            for name, entry in cli.items()
        },
    }
    if isinstance(scenes, dict) and not scenes.get("skipped"):
        for key in ("home", "search"):
            summary["scenes"][key] = [
                {
                    "wall_ms": r["wall_ms"],
                    "first_frame_ms": r.get("first_frame_ms"),
                    "max_rss_kb": r["max_rss_kb"],
                }
                for r in scenes[key]
            ]
        summary["scenes"]["home_empty"] = {
            "wall_ms": scenes["home_empty"]["wall_ms"],
            "first_frame_ms": scenes["home_empty"].get("first_frame_ms"),
        }
        summary["scenes"]["derived"] = scenes["derived"]
    else:
        summary["scenes"] = scenes
    if isinstance(hub, dict):
        if hub.get("skipped"):
            summary["hub_sync"] = hub
        else:
            summary["hub_sync"] = {
                key: {
                    k: hub[key].get(k)
                    for k in ("wall_ms", "duration_ms", "uploaded", "downloaded", "skipped", "max_rss_kb")
                }
                for key in ("first_push", "incremental_noop", "first_pull", "incremental_push", "incremental_pull")
            }
            summary["hub_sync"]["hub_end"] = hub.get("hub_end")
    return summary


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
