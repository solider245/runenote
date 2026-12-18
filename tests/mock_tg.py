#!/usr/bin/env python3
"""Mock Telegram Bot API for RuneNote tests.

Usage: python3 tests/mock_tg.py [port]   (default 9002 or MOCK_TG_PORT)
Routes:
  POST /bot<token>/sendMessage  -> records {token, chat_id, text}; returns {"ok": true, ...}
  GET  /__mock/messages         -> {"messages": [...]}
  POST /__mock/reset            -> clears messages
"""
import json
import os
import sys
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import urlparse

LOCK = threading.Lock()
MESSAGES = []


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
        if urlparse(self.path).path == "/__mock/messages":
            with LOCK:
                self._json(200, {"messages": list(MESSAGES)})
            return
        self._json(404, {"ok": False, "description": "not found"})

    def do_POST(self):
        n = int(self.headers.get("Content-Length", "0") or 0)
        raw = self.rfile.read(n) if n else b""
        path = urlparse(self.path).path
        if path == "/__mock/reset":
            with LOCK:
                MESSAGES.clear()
            self._json(200, {"ok": True})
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
