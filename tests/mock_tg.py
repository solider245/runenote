#!/usr/bin/env python3
"""Mock Telegram Bot API for RuneNote tests.

Usage: python3 tests/mock_tg.py [port]   (default 9002 or MOCK_TG_PORT)
Routes:
  POST /bot<token>/sendMessage  -> records {token, chat_id, text}; returns {"ok": true, ...}
  GET  /bot<token>/getMe        -> {"ok": true, "result": {"username": "runenote_test_bot", ...}}
  GET  /__mock/messages         -> {"messages": [...]}
  POST /__mock/reset            -> clears messages and queued failures
  POST /__mock/fail?count=N&status=500 -> next N sendMessage calls answer with `status`
"""
import json
import os
import sys
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import parse_qs, urlparse

LOCK = threading.Lock()
MESSAGES = []
FAIL = []
BOT_NAME = "runenote_test_bot"


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, fmt, *args):
        return

    def _json(self, code, obj):
        body = json.dumps(obj, ensure_ascii=False).encode("utf-8")
        self.send_response(code)
        self.send_header("Content-Type", "application/json; charset=utf-8")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):
        parsed = urlparse(self.path)
        path = parsed.path
        if path == "/__mock/messages":
            with LOCK:
                self._json(200, {"messages": list(MESSAGES)})
            return
        if path.startswith("/bot") and path.endswith("/getMe"):
            token = path[len("/bot"):-len("/getMe")]
            if not token:
                self._json(200, {"ok": False, "description": "empty token"})
                return
            self._json(200, {
                "ok": True,
                "result": {
                    "id": 1,
                    "is_bot": True,
                    "first_name": "RuneNote Test",
                    "username": BOT_NAME,
                },
            })
            return
        self._json(404, {"ok": False, "description": "not found"})

    def do_POST(self):
        n = int(self.headers.get("Content-Length", "0") or 0)
        raw = self.rfile.read(n) if n else b""
        parsed = urlparse(self.path)
        path = parsed.path
        q = parse_qs(parsed.query, keep_blank_values=True)
        if path == "/__mock/reset":
            with LOCK:
                MESSAGES.clear()
                FAIL.clear()
            self._json(200, {"ok": True})
            return
        if path == "/__mock/fail":
            count = int(q.get("count", ["1"])[0] or "1")
            status = int(q.get("status", ["500"])[0] or "500")
            with LOCK:
                FAIL.extend([status] * max(0, count))
            self._json(200, {"ok": True, "queued": count, "status": status})
            return
        if path.startswith("/bot") and path.endswith("/sendMessage"):
            token = path[len("/bot"):-len("/sendMessage")]
            try:
                payload = json.loads(raw.decode("utf-8")) if raw else {}
            except Exception:
                payload = {}
            if not token:
                self._json(200, {"ok": False, "description": "empty token"})
                return
            with LOCK:
                if FAIL:
                    status = FAIL.pop(0)
                    self._json(status, {"ok": False, "description": "injected failure"})
                    return
                MESSAGES.append({"token": token, "chat_id": payload.get("chat_id"), "text": payload.get("text")})
                mid = len(MESSAGES)
            self._json(200, {"ok": True, "result": {"message_id": mid}})
            return
        self._json(404, {"ok": False, "description": "not found"})


def main():
    port = int(sys.argv[1]) if len(sys.argv) > 1 else int(os.environ.get("MOCK_TG_PORT", "9002"))
    ThreadingHTTPServer.allow_reuse_address = True
    srv = ThreadingHTTPServer(("127.0.0.1", port), Handler)
    srv.serve_forever()


if __name__ == "__main__":
    main()
