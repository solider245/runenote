#!/usr/bin/env python3
"""edgeever-publish：把 RuneNote 笔记通过 EdgeEver MCP 写入笔记本（publish 插件）。

stdin 读取一段 JSON：
  {
    "action": "publish",
    "note": {"path", "title", "content", "frontmatter"},
    "config": {"notebook": "03"},
    "dry_run": true | false
  }

stdout 最后一行只输出单行结果 JSON；日志写 stderr；token 永不打印。
dry_run 为 true 时只返回预览，不联网、不写入。
真实模式按 EdgeEver MCP（JSON-RPC over HTTP，参考 skills/edgeever-notes/edgeever_put.py）
把 Markdown 写入目标 notebook；按标题幂等：同标题笔记已存在则跳过，不重复创建。
"""

import json
import os
import sys
import urllib.error
import urllib.request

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

_TOKEN = None  # 仅在真实发布时填充，不外泄


def log(msg):
    """写 stderr 日志，core 会脱敏/截断保存；绝不在 stderr 里打印 token。"""
    print(msg, file=sys.stderr)


def fail(error, code=1):
    """出错时向 stdout 输出单行错误 JSON 并退出非零码。"""
    print(json.dumps({"ok": False, "error": error}, ensure_ascii=False))
    log("error: " + error)
    sys.exit(code)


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
                        return value
        except OSError:
            continue
    return ""


def rpc(payload, timeout):
    headers = {
        "Authorization": "Bearer " + _TOKEN,
        "Content-Type": "application/json",
        "Accept": "application/json, text/event-stream",
        "User-Agent": "runenote-edgeever-publish/1.0",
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
        last = {}
        for line in text.splitlines():
            if line.startswith("data:"):
                try:
                    last = json.loads(line[5:].strip())
                except Exception:
                    pass
        return last
    try:
        return json.loads(text)
    except Exception as e:
        raise RuntimeError(f"解析 MCP 响应失败: {e}")


def call(tool, args, timeout):
    res = rpc(
        {"jsonrpc": "2.0", "id": 1, "method": "tools/call",
         "params": {"name": tool, "arguments": args}},
        timeout,
    )
    out = res.get("result", res)
    if isinstance(out, dict) and out.get("isError"):
        raise RuntimeError(json.dumps(out, ensure_ascii=False)[:400])
    return out.get("structuredContent") or out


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
        notebooks = call("list_notebooks", {}, timeout).get("notebooks", [])
    except Exception as e:
        raise RuntimeError(f"列出 EdgeEver 笔记本失败，无法解析 notebook {arg!r}: {e}")
    for nb in notebooks:
        if nb.get("name") == name or nb.get("id") == arg:
            return nb.get("id") or nb.get("name"), nb.get("name") or name
    raise RuntimeError(f"EdgeEver 中未找到笔记本: {arg}（已按 {name!r} 查找 list_notebooks 列表）")


def main():
    try:
        raw = sys.stdin.read()
        req = json.loads(raw)
    except Exception as e:
        fail(f"无法解析 stdin JSON: {e}", code=2)

    note = req.get("note") or {}
    config = req.get("config") or {}
    dry_run = bool(req.get("dry_run"))
    title = note.get("title") or "(无标题)"
    path = note.get("path") or ""
    notebook_arg = str(config.get("notebook", "03"))
    content = note.get("content") or ""

    if dry_run:
        detail = {
            "action": "publish",
            "note": {"path": path, "title": title},
            "notebook": notebook_arg,
            "dry_run": True,
            "content_chars": len(content),
        }
        print(json.dumps({
            "ok": True,
            "message": f"dry-run: 将发布 {title} 到 notebook {notebook_arg}",
            "detail": detail,
        }, ensure_ascii=False))
        return

    # 真实发布：需要 token 与网络
    global _TOKEN
    _TOKEN = load_token()
    if not _TOKEN:
        fail(f"缺少 EdgeEver token：请设置环境变量 {TOKEN_ENV}，或写入 {TOKEN_FILES[0]}")
    source = "环境变量" if os.environ.get(TOKEN_ENV) else TOKEN_FILES[0]
    log(f"EdgeEver token 已加载（来源：{source}）")

    try:
        nb_id, nb_name = resolve_notebook(notebook_arg, TIMEOUT_SECS)
    except Exception as e:
        fail(str(e))

    # 按标题幂等：若同标题笔记已存在，跳过创建（不重复写入）
    try:
        existing = {
            str(m.get("title") or "").strip()
            for m in call("list_memos", {"notebookId": nb_id, "limit": 200}, TIMEOUT_SECS).get("memos", [])
        }
    except Exception as e:
        fail(f"检查已有笔记失败，为避免重复写入已中止: {e}")

    frontmatter = note.get("frontmatter") or {}
    tags = [str(t) for t in frontmatter.get("tags", [])] if isinstance(frontmatter, dict) else []

    if title.strip() in existing:
        print(json.dumps({
            "ok": True,
            "message": f"已存在同标题笔记，未重复写入：{title}",
            "url": "",
            "detail": {"notebook": nb_id, "notebook_name": nb_name, "title": title, "skipped": True},
        }, ensure_ascii=False))
        return

    try:
        result = call("create_memo", {
            "notebookId": nb_id,
            "title": title,
            "contentMarkdown": content,
            "tags": tags,
        }, TIMEOUT_SECS)
    except Exception as e:
        fail(f"创建 EdgeEver 笔记失败: {e}")

    print(json.dumps({
        "ok": True,
        "message": f"已写入 EdgeEver {nb_name or nb_id}",
        "url": "",
        "detail": {"notebook": nb_id, "notebook_name": nb_name, "title": title, "result": result},
    }, ensure_ascii=False))


if __name__ == "__main__":
    try:
        main()
    except SystemExit:
        raise
    except Exception as e:  # 未预期的异常也要以单行 JSON 返回，不留半行 stdout
        fail(f"未处理的异常: {type(e).__name__}: {e}")
