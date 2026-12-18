#!/usr/bin/env python3
"""Mock OpenAI-compatible SSE server covering reasoning, usage and max_tokens cases.

Usage: python3 tests/mock_sse_ai.py [port]   (default 3437, or MOCK_SSE_AI_PORT)
Endpoints:
  GET  /v1/models                lists two models
  POST /v1/chat/completions      streams SSE according to the current mode
  GET  /__mock/requests          recorded request bodies + headers
  POST /__mock/reset             clears requests and resets the mode
  POST /__mock/mode?m=...        mode: normal | reasoning | length

Modes:
  normal     content deltas, finish_reason=stop, usage chunk
  reasoning  reasoning_content deltas, then content deltas, finish_reason=stop, usage chunk
  length     no content at all, finish_reason=length, usage chunk
"""
import json
import os
import sys
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import parse_qs, urlparse

LOCK = threading.Lock()
STATE = {"requests": [], "mode": "normal"}

REASONING = "先看用户意图，再组织回答。"
ANSWER = "这是带推理的回复。"
USAGE = {"prompt_tokens": 11, "completion_tokens": 7, "total_tokens": 18}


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
            self._json(200, {"object": "list", "data": [
                {"id": "mock-model", "object": "model"},
                {"id": "mock-reasoner", "object": "model"},
            ]})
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
                STATE["mode"] = "normal"
            self._json(200, {"ok": True})
            return
        if path == "/__mock/mode":
            with LOCK:
                if "m" in q:
                    STATE["mode"] = q["m"][0]
                mode = STATE["mode"]
            self._json(200, {"ok": True, "mode": mode})
            return
        if path == "/v1/chat/completions":
            try:
                payload = json.loads(raw.decode("utf-8"))
            except Exception:
                payload = {}
            auth = self.headers.get("Authorization", "")
            with LOCK:
                STATE["requests"].append({"authorization": auth, "body": payload})
                mode = STATE["mode"]
            if not auth.startswith("Bearer ") or auth.strip() == "Bearer":
                self._json(401, {"error": {"message": "missing api key"}})
                return
            body = bytearray()
            if mode == "reasoning":
                for i in range(0, len(REASONING), 4):
                    ev = {"choices": [{"index": 0, "delta": {"content": None,
                                                             "reasoning_content": REASONING[i:i + 4]}}]}
                    body += ("data: " + json.dumps(ev, ensure_ascii=False) + "\n\n").encode("utf-8")
                for i in range(0, len(ANSWER), 4):
                    ev = {"choices": [{"index": 0, "delta": {"content": ANSWER[i:i + 4]}}]}
                    body += ("data: " + json.dumps(ev, ensure_ascii=False) + "\n\n").encode("utf-8")
                finish = "stop"
            elif mode == "length":
                finish = "length"
            else:
                for i in range(0, len(ANSWER), 4):
                    ev = {"choices": [{"index": 0, "delta": {"content": ANSWER[i:i + 4]}}]}
                    body += ("data: " + json.dumps(ev, ensure_ascii=False) + "\n\n").encode("utf-8")
                finish = "stop"
            body += ("data: " + json.dumps(
                {"choices": [{"index": 0, "delta": {}, "finish_reason": finish}]},
                ensure_ascii=False) + "\n\n").encode("utf-8")
            body += ("data: " + json.dumps(
                {"choices": [], "usage": USAGE}, ensure_ascii=False) + "\n\n").encode("utf-8")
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
    port = int(sys.argv[1]) if len(sys.argv) > 1 else int(os.environ.get("MOCK_SSE_AI_PORT", "3437"))
    ThreadingHTTPServer.allow_reuse_address = True
    srv = ThreadingHTTPServer(("127.0.0.1", port), Handler)
    srv.serve_forever()


if __name__ == "__main__":
    main()
