#!/usr/bin/env python3
"""edgeever-publish：把 RuneNote 笔记通过 EdgeEver MCP 写入笔记本（publish 插件）。

协议（正常由 RuneNote 插件宿主调用）：
  stdin 一段 JSON：
    {
      "action": "publish",
      "note": {"path", "title", "content", "frontmatter"},
      "config": {"notebook": "03"},
      "dry_run": true | false
    }
  stdout 最后一行只输出单行结果 JSON；日志写 stderr；token 永不打印。

  dry_run 为 true 时只返回预览：不联网、不读取 token、不写入。
  真实模式按 EdgeEver MCP（JSON-RPC over HTTP）把 Markdown 写入目标 notebook；
  按标题幂等：同标题笔记已存在则跳过，不重复创建。

直接运行（调试用）：
  python3 main.py --help
  python3 main.py --version
  python3 main.py --dry-run < payload.json
"""

import json
import os
import sys
import urllib.error
import urllib.request

VERSION = "0.2.0"
BASE = "https://ever.565600.xyz/mcp"
TOKEN_ENV = "EDGEEVER_TOKEN"
TOKEN_FILES = [os.path.expanduser("~/.config/alma/secrets/edgeever.env")]
# 常用缩写 -> EdgeEver 笔记本全名（id 仍通过 list_notebooks 运行时解析，不在此处写死 nb_ id）
NOTEBOOK_ALIASES = {
    "00": "00-药引子",
    "01": "01-节点与链路",
    "02": "02-机队与资源",
    "03": "03-变更与事故",
    "04": "04-日报",
    "05": "05-模型与网关",
}
TIMEOUT_SECS = 30

HELP = """edgeever-publish __VERSION__：把 RuneNote 笔记发布到 EdgeEver（publish 插件）

用法（正常由 RuneNote 插件宿主调用，JSON 从 stdin 读入）：
  python3 main.py < payload.json
  python3 main.py --dry-run < payload.json   # 强制 dry-run，即使 payload 里 dry_run=false
  python3 main.py --help
  python3 main.py --version

输入 JSON：
  {"action":"publish",
   "note":{"path":"reports/x.md","title":"标题","content":"# Markdown","frontmatter":{}},
   "config":{"notebook":"03"},
   "dry_run":true}

输出：stdout 最后一行单行 JSON（{"ok":true,...} 或 {"ok":false,"error":"..."}）。
日志与 token 来源只写 stderr，token 值永不打印。

真实发布需要环境变量 __TOKEN_ENV__，或 __TOKEN_FILE__ 中的 KEY=VALUE 行。
dry-run 不需要 token，也不联网。
"""

_TOKEN = None  # 仅在真实发布时填充，永不打印/记录


def log(msg):
    """写 stderr 日志（宿主会脱敏/截断保存）；绝不在 stderr 里打印 token。"""
    print(msg, file=sys.stderr)


def fail(error, code=1):
    """出错时向 stdout 输出单行错误 JSON 并以非零码退出。"""
    message = str(error)
    print(json.dumps({"ok": False, "error": message}, ensure_ascii=False))
    log("error: " + message)
    sys.exit(code)


def as_dict(value):
    return value if isinstance(value, dict) else {}


def as_list(value):
    return value if isinstance(value, list) else []


def load_token():
    """按优先级读取 token：环境变量 > ~/.config/alma/secrets/edgeever.env。

    文件按宽松规则解析：跳过空行与注释，支持 `KEY=VALUE` / `export KEY=VALUE`，
    值可用单双引号包裹。只返回值，不打印。
    """
    tok = os.environ.get(TOKEN_ENV, "").strip()
    if tok:
        return tok
    for path in TOKEN_FILES:
        try:
            with open(path, "r", encoding="utf-8") as f:
                for line in f:
                    line = line.strip()
                    if not line or line.startswith("#") or line.startswith("//"):
                        continue
                    if line.startswith("export "):
                        line = line[len("export "):].strip()
                    if line.startswith(TOKEN_ENV + "="):
                        value = line.split("=", 1)[1].strip()
                        if len(value) >= 2 and value[0] == value[-1] and value[0] in ("'", '"'):
                            value = value[1:-1]
                        return value.strip()
        except OSError:
            continue
    return ""


def rpc(payload, timeout):
    if not _TOKEN:
        raise RuntimeError("内部错误：token 未加载")
    headers = {
        "Authorization": "Bearer " + _TOKEN,
        "Content-Type": "application/json",
        "Accept": "application/json, text/event-stream",
        "User-Agent": "runenote-edgeever-publish/" + VERSION,
    }
    req = urllib.request.Request(
        BASE, data=json.dumps(payload).encode("utf-8"), headers=headers, method="POST"
    )
    try:
        with urllib.request.urlopen(req, timeout=timeout) as r:
            raw = r.read().decode("utf-8", "replace")
            ctype = r.headers.get("Content-Type", "") or ""
    except urllib.error.HTTPError as e:
        body = e.read().decode("utf-8", "replace")[:500]
        raise RuntimeError(f"HTTP {e.code}: {body}")
    except (urllib.error.URLError, OSError) as e:
        raise RuntimeError(f"网络错误: {e}")

    text = raw.strip()
    if not text:
        return {}
    # EdgeEver MCP 可能返回 text/event-stream（`data: {json}` 行），也可能返回纯 JSON
    if text.startswith(("event:", "data:")) or "text/event-stream" in ctype:
        last = None
        for line in text.splitlines():
            if not line.startswith("data:"):
                continue
            chunk = line[5:].strip()
            if not chunk or chunk == "[DONE]":
                continue
            try:
                last = json.loads(chunk)
            except ValueError:
                continue
        if last is None:
            raise RuntimeError("MCP 返回了无法解析的 SSE 响应")
        return last
    try:
        return json.loads(text)
    except ValueError as e:
        raise RuntimeError(f"解析 MCP 响应失败: {e}")


def call(tool, args, timeout):
    res = rpc(
        {
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": {"name": tool, "arguments": args},
        },
        timeout,
    )
    if not isinstance(res, dict):
        raise RuntimeError("MCP 响应不是 JSON 对象")
    if res.get("error"):
        raise RuntimeError("MCP 错误: " + json.dumps(res["error"], ensure_ascii=False)[:400])
    out = res.get("result", res)
    if isinstance(out, dict) and out.get("isError"):
        raise RuntimeError(
            "MCP 工具错误: " + json.dumps(out, ensure_ascii=False)[:400]
        )
    if isinstance(out, dict):
        structured = out.get("structuredContent")
        if structured is not None:
            return structured
    return out


def resolve_notebook(arg, timeout):
    """把 notebook 参数解析为 (id, name)。

    - `nb_xxxx`：直接作为 id 使用；
    - `00`~`05`：按 NOTEBOOK_ALIASES 映射为笔记本全名，再用 list_notebooks 找 id；
    - 其余：作为笔记本全名直接用 list_notebooks 查找。

    不编造不存在的 API：若列表接口不可用且无法解析，则报错退出。
    """
    if not arg:
        raise RuntimeError("未指定 notebook")
    if arg.startswith("nb_"):
        return arg, arg
    name = NOTEBOOK_ALIASES.get(arg, arg)
    try:
        listing = call("list_notebooks", {}, timeout)
    except Exception as e:
        raise RuntimeError(f"列出 EdgeEver 笔记本失败，无法解析 notebook {arg!r}: {e}")
    for nb in as_list(as_dict(listing).get("notebooks")):
        if not isinstance(nb, dict):
            continue
        if nb.get("name") == name or nb.get("id") == arg:
            return nb.get("id") or nb.get("name"), nb.get("name") or name
    raise RuntimeError(
        f"EdgeEver 中未找到笔记本: {arg}（已按 {name!r} 查找 list_notebooks 列表）"
    )


def normalize_tags(frontmatter):
    """frontmatter.tags 兼容列表与字符串（`[a, b]` / `a, b`），去重保序。"""
    if not isinstance(frontmatter, dict):
        return []
    raw = frontmatter.get("tags", [])
    if isinstance(raw, str):
        text = raw.strip()
        if len(text) >= 2 and text[0] == "[" and text[-1] == "]":
            text = text[1:-1]
        items = text.split(",")
    elif isinstance(raw, list):
        items = raw
    else:
        items = []
    tags = []
    for item in items:
        tag = str(item).strip().strip("'\"")
        if tag and tag not in tags:
            tags.append(tag)
    return tags


def existing_titles(notebook_id, timeout):
    listing = call(
        "list_memos", {"notebookId": notebook_id, "limit": 200}, timeout
    )
    titles = set()
    for memo in as_list(as_dict(listing).get("memos")):
        if isinstance(memo, dict):
            title = str(memo.get("title") or "").strip()
            if title:
                titles.add(title)
    return titles


def main(argv):
    force_dry_run = False
    for arg in argv:
        if arg in ("-h", "--help"):
            print(
                HELP.replace("__VERSION__", VERSION)
                .replace("__TOKEN_ENV__", TOKEN_ENV)
                .replace("__TOKEN_FILE__", TOKEN_FILES[0])
            )
            return 0
        if arg == "--version":
            print(VERSION)
            return 0
        if arg == "--dry-run":
            force_dry_run = True
            continue
        fail(f"未知参数: {arg}（支持 --help / --version / --dry-run）", code=2)

    try:
        raw = sys.stdin.read()
    except Exception as e:
        fail(f"无法读取 stdin: {e}", code=2)
    if not raw.strip():
        fail("stdin 为空：需要一段 JSON 输入（见 --help）", code=2)
    try:
        req = json.loads(raw)
    except Exception as e:
        fail(f"无法解析 stdin JSON: {e}", code=2)
    if not isinstance(req, dict):
        fail("stdin JSON 必须是对象", code=2)

    action = req.get("action") or "publish"
    if action != "publish":
        fail(f"不支持的 action: {action!r}（只支持 publish）", code=2)
    note = req.get("note")
    if note is None:
        note = {}
    if not isinstance(note, dict):
        fail("note 必须是 JSON 对象", code=2)
    config = req.get("config")
    if config is None:
        config = {}
    if not isinstance(config, dict):
        fail("config 必须是 JSON 对象", code=2)

    dry_run = force_dry_run or bool(req.get("dry_run"))
    title = str(note.get("title") or "").strip() or "(无标题)"
    path = str(note.get("path") or "")
    content = note.get("content") or ""
    if not isinstance(content, str):
        fail("note.content 必须是字符串", code=2)
    notebook_raw = config.get("notebook", "03")
    if notebook_raw is None:
        notebook_raw = "03"
    if isinstance(notebook_raw, bool) or not isinstance(notebook_raw, (str, int)):
        fail("config.notebook 必须是字符串", code=2)
    notebook_arg = str(notebook_raw).strip()
    if not notebook_arg:
        fail("config.notebook 不能为空", code=2)

    if dry_run:
        print(
            json.dumps(
                {
                    "ok": True,
                    "message": f"dry-run: 将发布 {title} 到 notebook {notebook_arg}",
                    "detail": {
                        "action": "publish",
                        "note": {"path": path, "title": title},
                        "notebook": notebook_arg,
                        "dry_run": True,
                        "content_chars": len(content),
                    },
                },
                ensure_ascii=False,
            )
        )
        return 0

    # 真实发布：需要 token 与网络
    global _TOKEN
    _TOKEN = load_token()
    if not _TOKEN:
        fail(
            f"缺少 EdgeEver token：请设置环境变量 {TOKEN_ENV}，"
            f"或写入 {TOKEN_FILES[0]}"
        )
    source = "环境变量" if os.environ.get(TOKEN_ENV, "").strip() else TOKEN_FILES[0]
    log(f"EdgeEver token 已加载（来源：{source}）")

    try:
        nb_id, nb_name = resolve_notebook(notebook_arg, TIMEOUT_SECS)
    except Exception as e:
        fail(str(e))

    # 按标题幂等：若同标题笔记已存在，跳过创建（不重复写入）
    try:
        existing = existing_titles(nb_id, TIMEOUT_SECS)
    except Exception as e:
        fail(f"检查已有笔记失败，为避免重复写入已中止: {e}")

    tags = normalize_tags(note.get("frontmatter"))
    if title.strip() in existing:
        print(
            json.dumps(
                {
                    "ok": True,
                    "message": f"已存在同标题笔记，未重复写入：{title}",
                    "url": "",
                    "detail": {
                        "notebook": nb_id,
                        "notebook_name": nb_name,
                        "title": title,
                        "skipped": True,
                    },
                },
                ensure_ascii=False,
            )
        )
        return 0

    try:
        result = call(
            "create_memo",
            {
                "notebookId": nb_id,
                "title": title,
                "contentMarkdown": content,
                "tags": tags,
            },
            TIMEOUT_SECS,
        )
    except Exception as e:
        fail(f"创建 EdgeEver 笔记失败: {e}")

    print(
        json.dumps(
            {
                "ok": True,
                "message": f"已写入 EdgeEver {nb_name or nb_id}",
                "url": "",
                "detail": {
                    "notebook": nb_id,
                    "notebook_name": nb_name,
                    "title": title,
                    "skipped": False,
                    "result": result,
                },
            },
            ensure_ascii=False,
        )
    )
    return 0


if __name__ == "__main__":
    try:
        sys.exit(main(sys.argv[1:]))
    except SystemExit:
        raise
    except Exception as e:  # 未预期的异常也要以单行 JSON 返回，不留半行 stdout
        fail(f"未处理的异常: {type(e).__name__}: {e}")
