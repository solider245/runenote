#!/usr/bin/env python3
"""In-memory S3-compatible mock (ListObjectsV2 / PUT / GET / HEAD) for RuneNote tests.

Usage: python3 tests/mock_s3.py [port]   (default 9001 or MOCK_S3_PORT)
S3 routes (path-style):
  GET  /<bucket>?list-type=2&prefix=...&max-keys=...&continuation-token=...
  PUT  /<bucket>/<key>
  GET  /<bucket>/<key>
  HEAD /<bucket>/<key>
Control routes (not signed):
  POST /__mock/reset
  GET  /__mock/objects                      -> {"objects": [{key, size, sha256, mtime, text}]}
  POST /__mock/objects/put?key=...&mtime=.. -> raw body stored as object
  POST /__mock/objects/delete?key=...
  POST /__mock/objects/mtime?key=...&mtime=..
  POST /__mock/fail?count=N&status=503      -> next N signed S3 requests answer with `status`
"""
import hashlib
import json
import os
import sys
import threading
import time
from datetime import datetime, timezone
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import parse_qs, unquote, urlparse

LOCK = threading.Lock()
OBJECTS = {}  # key -> {"data": bytes, "mtime": int}
FAIL = []  # queued HTTP statuses injected into the next signed requests
STATS = {"list": 0, "put": 0, "get": 0, "delete": 0}



def xml_escape(s):
    return s.replace("&", "&amp;").replace("<", "&lt;").replace(">", "&gt;").replace('"', "&quot;")


def rfc3339(ts):
    return datetime.fromtimestamp(int(ts), tz=timezone.utc).strftime("%Y-%m-%dT%H:%M:%S.000Z")


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, fmt, *args):
        return

    def _send(self, code, body=b"", ctype="application/octet-stream", extra=None):
        self.send_response(code)
        self.send_header("Content-Type", ctype)
        self.send_header("Content-Length", str(len(body)))
        if extra:
            for k, v in extra.items():
                self.send_header(k, v)
        self.end_headers()
        if self.command != "HEAD":
            self.wfile.write(body)

    def _json(self, code, obj):
        self._send(code, json.dumps(obj, ensure_ascii=False).encode("utf-8"), "application/json; charset=utf-8")

    def _signed(self):
        auth = self.headers.get("Authorization", "")
        return ("AWS4-HMAC-SHA256" in auth and self.headers.get("x-amz-date") and self.headers.get("x-amz-content-sha256"))

    def _inject_fail(self):
        """Answer with a queued 5xx when a test asked for one (retry coverage)."""
        if not FAIL:
            return False
        code = FAIL.pop(0)
        self._send(code, b"<Error><Code>InternalError</Code></Error>", "application/xml")
        return True

    def _bump(self, route):
        with LOCK:
            STATS[route] = STATS.get(route, 0) + 1

    def _split(self):
        parsed = urlparse(self.path)
        parts = parsed.path.lstrip("/").split("/", 1)
        bucket = unquote(parts[0]) if parts and parts[0] else ""
        key = unquote(parts[1]) if len(parts) > 1 else ""
        return bucket, key, parse_qs(parsed.query, keep_blank_values=True)

    def _read_body(self):
        n = int(self.headers.get("Content-Length", "0") or 0)
        return self.rfile.read(n) if n else b""

    def do_HEAD(self):
        bucket, key, _ = self._split()
        if key and key in OBJECTS:
            o = OBJECTS[key]
            self._send(200, b"", "application/octet-stream", {"Last-Modified": rfc3339(o["mtime"])})
        else:
            self._send(404)

    def do_GET(self):
        path = urlparse(self.path).path
        if path == "/__mock/stats":
            with LOCK:
                self._json(200, dict(STATS))
            return
        if path == "/__mock/objects":
            items = []
            for k, o in sorted(OBJECTS.items()):
                items.append({
                    "key": k,
                    "size": len(o["data"]),
                    "sha256": hashlib.sha256(o["data"]).hexdigest(),
                    "mtime": o["mtime"],
                    "text": o["data"].decode("utf-8", "replace"),
                })
            self._json(200, {"objects": items})
            return
        bucket, key, q = self._split()
        if not key:
            if not self._signed():
                self._send(403, b"<Error><Code>AccessDenied</Code><Message>missing signature</Message></Error>", "application/xml")
                return
            self._bump("list")
            prefix = q.get("prefix", [""])[0]
            max_keys_raw = q.get("max-keys", ["1000"])[0]
            try:
                max_keys = int(max_keys_raw or "1000")
            except ValueError:
                max_keys = 1000
            token = q.get("continuation-token", [""])[0]
            names = sorted(k for k in OBJECTS if k.startswith(prefix))
            start = int(token) if token.isdigit() else 0
            page = names[start:start + max_keys]
            truncated = start + max_keys < len(names)
            xml = ['<?xml version="1.0" encoding="UTF-8"?>',
                   '<ListBucketResult xmlns="http://s3.amazonaws.com/doc/2006-03-01/">',
                   f'<Name>{xml_escape(bucket)}</Name>',
                   f'<Prefix>{xml_escape(prefix)}</Prefix>',
                   f'<KeyCount>{len(page)}</KeyCount>',
                   f'<MaxKeys>{max_keys}</MaxKeys>',
                   f'<IsTruncated>{"true" if truncated else "false"}</IsTruncated>']
            if truncated:
                xml.append(f'<NextContinuationToken>{start + max_keys}</NextContinuationToken>')
            for k in page:
                o = OBJECTS[k]
                etag = hashlib.md5(o["data"]).hexdigest()
                xml.append(
                    f'<Contents><Key>{xml_escape(k)}</Key>'
                    f'<LastModified>{rfc3339(o["mtime"])}</LastModified>'
                    f'<ETag>"{etag}"</ETag><Size>{len(o["data"])}</Size>'
                    f'<StorageClass>STANDARD</StorageClass></Contents>'
                )
            xml.append('</ListBucketResult>')
            self._send(200, "".join(xml).encode("utf-8"), "application/xml")
            return
        if not self._signed():
            self._send(403, b"<Error><Code>AccessDenied</Code></Error>", "application/xml")
            return
        if self._inject_fail():
            return
        self._bump("get")
        obj = OBJECTS.get(key)
        if obj is None:
            self._send(404, b"<Error><Code>NoSuchKey</Code></Error>", "application/xml")
            return
        self._send(200, obj["data"], "application/octet-stream",
                   {"Last-Modified": rfc3339(obj["mtime"]),
                    "ETag": '"' + hashlib.md5(obj["data"]).hexdigest() + '"'})

    def do_PUT(self):
        bucket, key, _ = self._split()
        body = self._read_body()
        if not key:
            self._json(400, {"error": "key required"})
            return
        if not self._signed():
            self._send(403, b"<Error><Code>AccessDenied</Code></Error>", "application/xml")
            return
        if self._inject_fail():
            return
        self._bump("put")
        OBJECTS[key] = {"data": body, "mtime": int(time.time())}
        self._send(200, b"", "application/octet-stream", {"ETag": '"' + hashlib.md5(body).hexdigest() + '"'})

    def do_DELETE(self):
        bucket, key, _ = self._split()
        if not key:
            self._json(400, {"error": "key required"})
            return
        if not self._signed():
            self._send(403, b"<Error><Code>AccessDenied</Code></Error>", "application/xml")
            return
        if self._inject_fail():
            return
        self._bump("delete")
        OBJECTS.pop(key, None)
        self._send(204, b"")

    def do_POST(self):
        body = self._read_body()
        parsed = urlparse(self.path)
        path = parsed.path
        q = parse_qs(parsed.query, keep_blank_values=True)
        if path == "/__mock/reset":
            OBJECTS.clear()
            FAIL.clear()
            for k in STATS:
                STATS[k] = 0
            self._json(200, {"ok": True})
            return
        if path == "/__mock/fail":
            count = int(q.get("count", ["1"])[0] or "1")
            status = int(q.get("status", ["503"])[0] or "503")
            FAIL.extend([status] * max(0, count))
            self._json(200, {"ok": True, "queued": count, "status": status})
            return
        if path == "/__mock/objects/put":
            k = q.get("key", [""])[0]
            if not k:
                self._json(400, {"error": "key required"})
                return
            mtime = int(q.get("mtime", [str(int(time.time()))])[0])
            OBJECTS[k] = {"data": body, "mtime": mtime}
            self._json(200, {"ok": True, "key": k, "mtime": mtime, "sha256": hashlib.sha256(body).hexdigest()})
            return
        if path == "/__mock/objects/delete":
            k = q.get("key", [""])[0]
            OBJECTS.pop(k, None)
            self._json(200, {"ok": True})
            return
        if path == "/__mock/objects/mtime":
            k = q.get("key", [""])[0]
            if k in OBJECTS:
                OBJECTS[k]["mtime"] = int(q.get("mtime", [str(int(time.time()))])[0])
                self._json(200, {"ok": True})
            else:
                self._json(404, {"error": "no such key"})
            return
        self._json(404, {"error": "not found"})


def main():
    port = int(sys.argv[1]) if len(sys.argv) > 1 else int(os.environ.get("MOCK_S3_PORT", "9001"))
    ThreadingHTTPServer.allow_reuse_address = True
    srv = ThreadingHTTPServer(("127.0.0.1", port), Handler)
    srv.serve_forever()


if __name__ == "__main__":
    main()
