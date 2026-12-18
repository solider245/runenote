#!/usr/bin/env python3
"""Mock OpenAI-compatible SSE server for RuneNote tests.

Usage: python3 tests/mock_sse.py [port]   (default 3435, or MOCK_SSE_PORT)
Endpoints:
  POST /v1/chat/completions   streams SSE deltas then [DONE]
  GET  /v1/models             lists one model
  GET  /__mock/requests       returns recorded request bodies + headers
  POST /__mock/reset          clears recorded requests and reply
  POST /__mock/reply?text=... sets the reply text; &delay=seconds delays streaming
"""
import json
import os
import sys
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import parse_qs, urlparse

LOCK = threading.Lock()
STATE = {"requests": [], "reply": "这是模拟的流式回复。", "delay": 0.0}
DEFAULT_REPLY = "这是模拟的流式回复。"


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
        path = urlparse(self.path).path
        if path == "/v1/models":
            self._json(200, {"object": "list", "data": [{"id": "mock-model", "object": "model"}]})
            return
        if path == "/__mock/requests":
            with LOCK:
                self._json(200, {"requests": list(STATE["requests"])})
            return
        self._json(404, {"error": "not found"})

    def do_POST(self):
        length = int(self.headers.get("Content-Length", "0") or 0)
        raw = self.rfile.read(length) if length else b""
        parsed = urlparse(self.path)
        path = parsed.path
        q = parse_qs(parsed.query)
        if path == "/__mock/reset":
            with LOCK:
                STATE["requests"].clear()
                STATE["reply"] = DEFAULT_REPLY
                STATE["delay"] = 0.0
            self._json(200, {"ok": True})
            return
        if path == "/__mock/reply":
            with LOCK:
                if "text" in q:
                    STATE["reply"] = q["text"][0]
                if "delay" in q:
                    try:
                        STATE["delay"] = float(q["delay"][0])
                    except ValueError:
                        pass
            self._json(200, {"ok": True})
            return
        if path == "/v1/chat/completions":
            try:
                payload = json.loads(raw.decode("utf-8"))
            except Exception:
                payload = {}
            auth = self.headers.get("Authorization", "")
            with LOCK:
                STATE["requests"].append({"authorization": auth, "body": payload})
                reply = STATE["reply"]
                delay = STATE["delay"]
            if not auth.startswith("Bearer ") or auth.strip() == "Bearer":
                self._json(401, {"error": {"message": "missing api key"}})
                return
            chunks = [reply[i:i + 4] for i in range(0, len(reply), 4)] or [""]
            if delay > 0:
                self.send_response(200)
                self.send_header("Content-Type", "text/event-stream; charset=utf-8")
                self.send_header("Cache-Control", "no-cache")
                self.send_header("Connection", "close")
                self.end_headers()
                try:
                    for c in chunks:
                        time.sleep(delay)
                        ev = {"id": "chatcmpl-mock", "object": "chat.completion.chunk",
                              "choices": [{"index": 0, "delta": {"content": c}}]}
                        self.wfile.write(("data: " + json.dumps(ev, ensure_ascii=False) + "\n\n").encode("utf-8"))
                        self.wfile.flush()
                    self.wfile.write(b"data: [DONE]\n\n")
                    self.wfile.flush()
                except (BrokenPipeError, ConnectionResetError):
                    pass
                self.close_connection = True
                return
            body = bytearray()
            for c in chunks:
                ev = {"id": "chatcmpl-mock", "object": "chat.completion.chunk",
                      "model": payload.get("model", "mock-model"),
                      "choices": [{"index": 0, "delta": {"content": c}, "finish_reason": None}]}
                body += ("data: " + json.dumps(ev, ensure_ascii=False) + "\n\n").encode("utf-8")
            body += b"data: [DONE]\n\n"
            self.send_response(200)
            self.send_header("Content-Type", "text/event-stream; charset=utf-8")
            self.send_header("Cache-Control", "no-cache")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(bytes(body))
            self.wfile.flush()
            return
        self._json(404, {"error": "not found"})


def main():
    port = int(sys.argv[1]) if len(sys.argv) > 1 else int(os.environ.get("MOCK_SSE_PORT", "3435"))
    ThreadingHTTPServer.allow_reuse_address = True
    srv = ThreadingHTTPServer(("127.0.0.1", port), Handler)
    srv.serve_forever()


if __name__ == "__main__":
    main()
