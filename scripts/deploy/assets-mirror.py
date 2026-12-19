#!/usr/bin/env python3
"""Mirror a RuneNote vault's image attachments to/from S3-compatible storage.

This is the "dumb" mirror described in docs/ASSETS-REMOTE.md: only files under
<vault>/assets/** with a whitelisted image extension are copied, always to the
same relative object key. Markdown is never rewritten and remote deletions are
never propagated.

    assets-mirror.py push [options]   local assets -> s3://<bucket>/<prefix>/assets/...
    assets-mirror.py pull [options]   s3://<bucket>/<prefix>/assets/... -> local assets

Options (CLI wins over RUNENOTE_S3_* env vars, which win over config.json):
    --vault DIR        vault root (default: RUNENOTE_VAULT or config vault_path)
    --config PATH      config.json (default: <app_dir>/config.json)
    --endpoint URL     S3/R2 endpoint, e.g. https://<account>.r2.cloudflarestorage.com
    --bucket NAME      bucket
    --prefix PREFIX    key prefix (default: sync.prefix; normalized to end with "/")
    --region REGION    SigV4 region (default: sync.region or "auto")
    --access-key K     access key id
    --secret-key S     secret access key (prefer config.json or env over argv)
    --dry-run          plan only: never PUT/write (remote reads are allowed)
    --manifest PATH    manifest file (default: <app_dir>/plugin-data/assets-mirror/manifest.json)
    --force            pull only: overwrite a local file whose content differs
    --timeout SECONDS  HTTP timeout (default 30)

Config fields read from <config.json>: sync.endpoint, sync.bucket, sync.prefix,
sync.region, sync.access_key, sync.secret_key (and vault_path for the vault).
Env overrides: RUNENOTE_S3_ENDPOINT, RUNENOTE_S3_BUCKET, RUNENOTE_S3_PREFIX,
RUNENOTE_S3_REGION, RUNENOTE_S3_ACCESS_KEY, RUNENOTE_S3_SECRET_KEY.

Dry-run semantics: with usable remote settings it performs the same read-only
checks as a real run (ListObjectsV2, HEAD, GET) and reports push/pull/skip/
conflict decisions without writing anything. Without credentials, or when the
endpoint is unreachable, it lists local assets and marks them skipped instead
(exit 0). A real run without remote settings fails (exit 1).

push uploads when the object is missing, its size differs, or its sha256 cannot
be confirmed equal (manifest hit or a read-only GET). pull downloads when the
local file is missing; when a local file exists it is kept unless the content
matches, and a differing file is reported as a conflict (exit stays 0) unless
--force is given. The manifest is a rebuildable cache under app_dir and is never
written into the vault.

Exit status: 0 when no operation failed (conflicts and skips are not failures),
1 on configuration/HTTP/IO errors or when any individual operation failed.
"""

from __future__ import annotations

import argparse
import hashlib
import hmac
import http.client
import json
import os
import stat
import sys
import tempfile
import time
import xml.etree.ElementTree as ET
from dataclasses import dataclass
from datetime import datetime, timezone
from pathlib import Path
from urllib.parse import quote, urlsplit

PROG = "assets-mirror"
MAX_ASSET_BYTES = 8 * 1024 * 1024
ASSET_EXTS = ("png", "jpg", "jpeg", "gif", "webp")
CONTENT_TYPES = {
    "png": "image/png",
    "jpg": "image/jpeg",
    "jpeg": "image/jpeg",
    "gif": "image/gif",
    "webp": "image/webp",
}
SERVICE = "s3"
MANIFEST_VERSION = 1


# --------------------------------------------------------------------------- errors


class MirrorError(Exception):
    """A configuration, HTTP or filesystem problem the CLI reports and exits 1 for."""


class OfflineError(MirrorError):
    """The endpoint could not be reached (connection/DNS/timeout)."""


class S3Error(MirrorError):
    def __init__(self, method, key, status, code="", message=""):
        self.method = method
        self.key = key
        self.status = status
        self.code = code
        self.message = message
        text = "%s %s -> HTTP %s" % (method, key or "/", status)
        if code:
            text += " %s" % code
        if message:
            text += ": %s" % message
        super().__init__(text)


# --------------------------------------------------------------------------- paths / app dir


def app_dir():
    """Same resolution as src/state.rs `app_dir()`."""
    override = os.environ.get("RUNENOTE_APP_DIR", "").strip()
    if override:
        return Path(override).expanduser()
    home = os.environ.get("HOME") or os.environ.get("USERPROFILE") or "."
    if sys.platform == "darwin":
        return Path(home) / "Library/Application Support/RuneNote"
    if os.name == "nt":
        base = os.environ.get("APPDATA") or str(Path(home) / "AppData/Roaming")
        return Path(base) / "RuneNote"
    return Path(home) / ".config/runenote"


def default_config_path():
    return app_dir() / "config.json"


def default_manifest_path():
    return app_dir() / "plugin-data/assets-mirror/manifest.json"


def is_within(child, parent):
    child = Path(child)
    parent = Path(parent)
    return child == parent or parent in child.parents


# --------------------------------------------------------------------------- naming / whitelist


def normalize_prefix(prefix):
    """Drop empty segments and end a non-empty prefix with exactly one "/"."""
    parts = [p for p in str(prefix or "").strip().split("/") if p]
    return "/".join(parts) + "/" if parts else ""


def s3_key(prefix, rel):
    """Full object key for a vault-relative path ("assets/..." stays singular)."""
    return normalize_prefix(prefix) + rel


def asset_extension(rel):
    name = rel.rsplit("/", 1)[-1]
    if "." not in name:
        return ""
    return name.rsplit(".", 1)[-1].lower()


def asset_content_type(rel):
    return CONTENT_TYPES.get(asset_extension(rel), "application/octet-stream")


def is_asset_rel(rel):
    """Mirror src/sync.rs `is_asset_rel`: safe, whitelisted image under assets/."""
    if not rel or "\\" in rel or "\x00" in rel:
        return False
    if not rel.startswith("assets/"):
        return False
    rest = rel[len("assets/"):]
    if not rest:
        return False
    for comp in rel.split("/"):
        if comp in ("", ".", "..") or comp.startswith("."):
            return False
    name = rest.rsplit("/", 1)[-1]
    if ".conflict-" in name:
        return False
    return asset_extension(rel) in ASSET_EXTS


# --------------------------------------------------------------------------- hashing


def sha256_bytes(data):
    return hashlib.sha256(data).hexdigest()


def sha256_file(path):
    """Return (hex digest, byte count) while streaming, so files never have to fit twice."""
    digest = hashlib.sha256()
    size = 0
    with open(path, "rb") as handle:
        while True:
            chunk = handle.read(1024 * 1024)
            if not chunk:
                break
            digest.update(chunk)
            size += len(chunk)
    return digest.hexdigest(), size


# --------------------------------------------------------------------------- asset scan


@dataclass
class Asset:
    rel: str
    path: Path
    size: int
    sha256: str


def scan_local_assets(vault):
    """Return (assets, rejected) for <vault>/assets/**.

    Hidden directories, symlinks and non-regular files are never followed or
    mirrored; anything outside the sync whitelist or over 8 MiB is rejected.
    """
    vault = Path(vault)
    root = vault / "assets"
    assets = []
    rejected = []
    if not root.is_dir():
        return assets, rejected
    for dirpath, dirnames, filenames in os.walk(root, followlinks=False):
        dirnames[:] = sorted(
            name
            for name in dirnames
            if not name.startswith(".") and not os.path.islink(os.path.join(dirpath, name))
        )
        for name in sorted(filenames):
            full = Path(dirpath) / name
            try:
                rel = full.relative_to(vault).as_posix()
            except ValueError:
                rejected.append((full.as_posix(), "outside the vault"))
                continue
            if not is_asset_rel(rel):
                rejected.append((rel, "not a whitelisted asset"))
                continue
            try:
                info = os.lstat(full)
            except OSError as exc:
                rejected.append((rel, "cannot stat: %s" % exc))
                continue
            if stat.S_ISLNK(info.st_mode):
                rejected.append((rel, "symlink"))
                continue
            if not stat.S_ISREG(info.st_mode):
                rejected.append((rel, "not a regular file"))
                continue
            if info.st_size > MAX_ASSET_BYTES:
                rejected.append((rel, "over 8 MiB"))
                continue
            try:
                digest, size = sha256_file(full)
            except OSError as exc:
                rejected.append((rel, "cannot read: %s" % exc))
                continue
            if size > MAX_ASSET_BYTES:
                rejected.append((rel, "over 8 MiB"))
                continue
            assets.append(Asset(rel=rel, path=full, size=size, sha256=digest))
    return assets, rejected


# --------------------------------------------------------------------------- SigV4


def uri_encode(text, encode_slash=True):
    """AWS URI encoding: unreserved characters stay, everything else is %XX.

    Python's `quote` keeps exactly the RFC 3986 unreserved set (A-Z a-z 0-9
    - _ . ~), so it matches src/sync.rs `uri_encode`.
    """
    return quote(str(text), safe="" if encode_slash else "/")


def canonical_query(pairs):
    encoded = sorted((uri_encode(k), uri_encode(v)) for k, v in pairs)
    return "&".join("%s=%s" % (k, v) for k, v in encoded)


def hmac_sha256(key, data):
    return hmac.new(key, data, hashlib.sha256).digest()


@dataclass
class Signed:
    headers: dict
    authorization: str
    canonical_request: str
    string_to_sign: str
    signature: str
    signed_headers: str
    payload_hash: str


def sign_v4(method, uri, query, headers, payload, access_key, secret_key, region, service, amz_date):
    """AWS Signature Version 4 for one request.

    `headers` must already contain every header that should be signed (host,
    x-amz-content-sha256, x-amz-date and optionally content-type).
    """
    payload_hash = sha256_bytes(payload)
    hdrs = {str(k).lower(): str(v) for k, v in headers.items()}
    names = sorted(hdrs)
    canonical_headers = "".join("%s:%s\n" % (n, " ".join(hdrs[n].split())) for n in names)
    signed_headers = ";".join(names)
    canonical_request = "\n".join(
        [method, uri, query, canonical_headers + "\n" + signed_headers, payload_hash]
    )
    date = amz_date[:8]
    scope = "%s/%s/%s/aws4_request" % (date, region, service)
    string_to_sign = "\n".join(
        ["AWS4-HMAC-SHA256", amz_date, scope, sha256_bytes(canonical_request.encode("utf-8"))]
    )
    k_date = hmac_sha256(("AWS4" + secret_key).encode("utf-8"), date.encode("utf-8"))
    k_region = hmac_sha256(k_date, region.encode("utf-8"))
    k_service = hmac_sha256(k_region, service.encode("utf-8"))
    k_signing = hmac_sha256(k_service, b"aws4_request")
    signature = hmac_sha256(k_signing, string_to_sign.encode("utf-8")).hex()
    authorization = (
        "AWS4-HMAC-SHA256 Credential=%s/%s, SignedHeaders=%s, Signature=%s"
        % (access_key, scope, signed_headers, signature)
    )
    return Signed(
        headers=hdrs,
        authorization=authorization,
        canonical_request=canonical_request,
        string_to_sign=string_to_sign,
        signature=signature,
        signed_headers=signed_headers,
        payload_hash=payload_hash,
    )


# --------------------------------------------------------------------------- S3 client


@dataclass
class Response:
    status: int
    headers: dict
    body: bytes


def parse_error_body(body):
    text = body.decode("utf-8", "replace") if isinstance(body, bytes) else str(body)
    code = ""
    message = ""
    start = text.find("<Code>")
    if start >= 0:
        end = text.find("</Code>", start)
        if end >= 0:
            code = text[start + len("<Code>"):end].strip()
    start = text.find("<Message>")
    if start >= 0:
        end = text.find("</Message>", start)
        if end >= 0:
            message = text[start + len("<Message>"):end].strip()
    return code, message


def local_name(tag):
    return tag.rsplit("}", 1)[-1]


class S3Client:
    """Minimal path-style S3 client over http.client with self-made SigV4."""

    def __init__(self, endpoint, bucket, access_key, secret_key, region="auto", timeout=30.0, clock=None):
        parts = urlsplit(endpoint)
        if parts.scheme not in ("http", "https") or not parts.netloc:
            raise MirrorError("endpoint must be an http(s) URL: %r" % endpoint)
        if not bucket or "/" in bucket:
            raise MirrorError("bucket must be a non-empty name without '/': %r" % bucket)
        self.endpoint = endpoint.rstrip("/")
        self.scheme = parts.scheme
        self.netloc = parts.netloc
        self.host = parts.hostname or ""
        self.port = parts.port
        self.base_path = parts.path.rstrip("/")
        self.bucket = bucket
        self.access_key = access_key
        self.secret_key = secret_key
        self.region = region or "auto"
        self.timeout = timeout
        self.clock = clock or (lambda: datetime.now(timezone.utc).strftime("%Y%m%dT%H%M%SZ"))

    # -- URLs

    def _bucket_path(self):
        return self.base_path + "/" + uri_encode(self.bucket)

    def object_path(self, key):
        path = self._bucket_path()
        if key:
            path += "/" + "/".join(uri_encode(seg) for seg in key.split("/"))
        return path

    # -- signing

    def sign(self, method, path, query, headers, payload, amz_date=None):
        amz_date = amz_date or self.clock()
        hdrs = {str(k).lower(): str(v) for k, v in headers.items()}
        hdrs["host"] = self.netloc
        hdrs["x-amz-content-sha256"] = sha256_bytes(payload)
        hdrs["x-amz-date"] = amz_date
        return sign_v4(
            method=method,
            uri=path,
            query=canonical_query(query or []),
            headers=hdrs,
            payload=payload,
            access_key=self.access_key,
            secret_key=self.secret_key,
            region=self.region,
            service=SERVICE,
            amz_date=amz_date,
        )

    # -- wire

    def request(self, method, key, query=None, body=b"", extra_headers=None, amz_date=None):
        path = self.object_path(key)
        query = list(query or [])
        signed = self.sign(method, path, query, extra_headers or {}, body, amz_date)
        headers = {}
        for name, value in signed.headers.items():
            headers["Host" if name == "host" else name] = value
        headers["Authorization"] = signed.authorization
        target = path
        if query:
            target += "?" + canonical_query(query)
        conn_cls = http.client.HTTPSConnection if self.scheme == "https" else http.client.HTTPConnection
        conn = conn_cls(self.host, self.port, timeout=self.timeout)
        try:
            conn.request(method, target, body=body if method in ("PUT", "POST") else None, headers=headers)
            raw = conn.getresponse()
            data = raw.read()
            return Response(status=raw.status, headers=dict(raw.getheaders()), body=data)
        except OSError as exc:
            raise OfflineError("cannot reach %s: %s" % (self.netloc, exc))
        finally:
            conn.close()

    @staticmethod
    def ensure(response, method, key, allow_404=False):
        if allow_404 and response.status == 404:
            return None
        if 200 <= response.status < 300:
            return response
        code, message = parse_error_body(response.body)
        raise S3Error(method, key, response.status, code, message)

    # -- operations

    def put_object(self, key, data, content_type="application/octet-stream"):
        resp = self.request("PUT", key, body=data, extra_headers={"content-type": content_type})
        return self.ensure(resp, "PUT", key)

    def get_object(self, key):
        resp = self.request("GET", key)
        if resp.status == 404:
            return None
        self.ensure(resp, "GET", key)
        return resp.body

    def head_object(self, key):
        """Content-Length of the object, or None when it does not exist."""
        resp = self.request("HEAD", key)
        if resp.status == 404:
            return None
        self.ensure(resp, "HEAD", key)
        for name, value in resp.headers.items():
            if name.lower() == "content-length":
                try:
                    return int(value)
                except ValueError:
                    return 0
        return 0

    def list_objects(self, prefix, page_size=1000):
        """All objects under prefix as {key: size or None} (paged ListObjectsV2)."""
        objects = {}
        token = None
        for _ in range(10000):
            pairs = [("list-type", "2"), ("max-keys", str(page_size))]
            if prefix:
                pairs.append(("prefix", prefix))
            if token:
                pairs.append(("continuation-token", token))
            resp = self.request("GET", "", query=pairs)
            self.ensure(resp, "GET", prefix or "/")
            page, truncated, next_token = parse_list_objects(resp.body)
            objects.update(page)
            if not truncated:
                break
            if not next_token:
                raise MirrorError("ListObjectsV2 said truncated but gave no continuation token")
            token = next_token
        return objects


def parse_list_objects(body):
    try:
        root = ET.fromstring(body)
    except ET.ParseError as exc:
        raise MirrorError("cannot parse ListObjectsV2 response: %s" % exc)
    objects = {}
    truncated = False
    token = None
    for element in root.iter():
        name = local_name(element.tag)
        if name == "Contents":
            key = None
            size = None
            for child in element:
                child_name = local_name(child.tag)
                if child_name == "Key":
                    key = child.text or ""
                elif child_name == "Size":
                    try:
                        size = int((child.text or "").strip())
                    except ValueError:
                        size = None
            if key is not None:
                objects[key] = size
        elif name == "IsTruncated":
            truncated = (element.text or "").strip().lower() == "true"
        elif name == "NextContinuationToken":
            token = element.text
    return objects, truncated, token


# --------------------------------------------------------------------------- settings


@dataclass
class Settings:
    endpoint: str
    bucket: str
    prefix: str
    region: str
    access_key: str
    secret_key: str

    def remote_ready(self):
        return bool(self.endpoint and self.bucket and self.access_key and self.secret_key)


def load_config(path):
    try:
        text = Path(path).read_text(encoding="utf-8")
    except FileNotFoundError:
        return {}
    except OSError as exc:
        raise MirrorError("cannot read config %s: %s" % (path, exc))
    try:
        obj = json.loads(text)
    except ValueError as exc:
        raise MirrorError("invalid JSON in config %s: %s" % (path, exc))
    if not isinstance(obj, dict):
        raise MirrorError("config %s must be a JSON object" % path)
    return obj


def resolve_config_path(args):
    if args.config:
        path = Path(args.config).expanduser()
        if not path.is_file():
            raise MirrorError("config not found: %s" % path)
        return path
    return default_config_path()


def resolve_vault(args, config):
    raw = args.vault or os.environ.get("RUNENOTE_VAULT") or config.get("vault_path") or ""
    if not str(raw).strip():
        raise MirrorError("no vault: pass --vault or set vault_path in config.json")
    path = Path(str(raw)).expanduser()
    if not path.is_dir():
        raise MirrorError("vault is not a directory: %s" % path)
    return path.resolve()


def _first(*values):
    for value in values:
        if value is not None and str(value).strip() != "":
            return str(value).strip()
    return ""


def resolve_settings(args, config, env=None):
    env = os.environ if env is None else env
    sync = config.get("sync") if isinstance(config.get("sync"), dict) else {}
    endpoint = _first(args.endpoint, env.get("RUNENOTE_S3_ENDPOINT"), sync.get("endpoint")).rstrip("/")
    bucket = _first(args.bucket, env.get("RUNENOTE_S3_BUCKET"), sync.get("bucket"))
    region = _first(args.region, env.get("RUNENOTE_S3_REGION"), sync.get("region")) or "auto"
    access_key = _first(args.access_key, env.get("RUNENOTE_S3_ACCESS_KEY"), sync.get("access_key"))
    secret_key = _first(args.secret_key, env.get("RUNENOTE_S3_SECRET_KEY"), sync.get("secret_key"))
    if args.prefix is not None:
        raw_prefix = args.prefix
    elif "RUNENOTE_S3_PREFIX" in env:
        raw_prefix = env.get("RUNENOTE_S3_PREFIX")
    else:
        raw_prefix = sync.get("prefix", "")
    prefix = normalize_prefix(raw_prefix)
    if endpoint:
        parts = urlsplit(endpoint)
        if parts.scheme not in ("http", "https") or not parts.netloc:
            raise MirrorError("endpoint must be an http(s) URL: %r" % endpoint)
    if bucket and "/" in bucket:
        raise MirrorError("bucket must not contain '/': %r" % bucket)
    return Settings(
        endpoint=endpoint,
        bucket=bucket,
        prefix=prefix,
        region=region,
        access_key=access_key,
        secret_key=secret_key,
    )


def resolve_manifest_path(args, vault):
    path = Path(args.manifest).expanduser() if args.manifest else default_manifest_path()
    path = Path(os.path.abspath(str(path)))
    if is_within(path, vault):
        raise MirrorError("manifest must not live inside the vault (it is a rebuildable cache): %s" % path)
    return path


# --------------------------------------------------------------------------- manifest


class Manifest:
    """Rebuildable key -> {size, sha256, ...} cache; never a source of truth."""

    def __init__(self, path):
        self.path = Path(path)
        self.objects = {}
        self.dirty = False
        self._load()

    def _load(self):
        try:
            text = self.path.read_text(encoding="utf-8")
        except FileNotFoundError:
            return
        except OSError as exc:
            raise MirrorError("cannot read manifest %s: %s" % (self.path, exc))
        try:
            obj = json.loads(text)
        except ValueError:
            print("%s: warning: ignoring corrupt manifest %s (it will be rebuilt)" % (PROG, self.path), file=sys.stderr)
            return
        objects = obj.get("objects") if isinstance(obj, dict) else None
        if isinstance(objects, dict):
            for key, value in objects.items():
                if isinstance(key, str) and isinstance(value, dict):
                    self.objects[key] = value

    def record(self, key, size, sha256, direction):
        self.objects[key] = {
            "size": size,
            "sha256": sha256,
            "direction": direction,
            "mtime": int(time.time()),
        }
        self.dirty = True

    def save(self):
        if not self.dirty:
            return
        self.path.parent.mkdir(parents=True, exist_ok=True)
        payload = {
            "version": MANIFEST_VERSION,
            "updated": datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
            "objects": dict(sorted(self.objects.items())),
        }
        fd, tmp = tempfile.mkstemp(prefix=".manifest-", dir=str(self.path.parent))
        try:
            with os.fdopen(fd, "w", encoding="utf-8") as handle:
                json.dump(payload, handle, ensure_ascii=False, indent=2, sort_keys=True)
                handle.write("\n")
                handle.flush()
                os.fsync(handle.fileno())
            os.replace(tmp, self.path)
        except BaseException:
            try:
                os.unlink(tmp)
            except OSError:
                pass
            raise
        self.dirty = False


# --------------------------------------------------------------------------- reporting


@dataclass
class Summary:
    scanned: int = 0
    push: int = 0
    skip: int = 0
    pull: int = 0
    conflict: int = 0
    failed: int = 0

    def line(self, dry_run=False):
        text = (
            "summary: scanned=%d push=%d skip=%d pull=%d conflict=%d failed=%d"
            % (self.scanned, self.push, self.skip, self.pull, self.conflict, self.failed)
        )
        return text + (" (dry-run)" if dry_run else "")


def report(action, rel, detail=""):
    line = "%-8s %s" % (action, rel)
    if detail:
        line += "  (%s)" % detail
    print(line)


def human_size(size):
    if size < 1024:
        return "%d B" % size
    value = float(size)
    for unit in ("KiB", "MiB", "GiB"):
        value /= 1024.0
        if value < 1024 or unit == "GiB":
            return "%.1f %s" % (value, unit)
    return "%d B" % size


# --------------------------------------------------------------------------- commands


def run_local_only(mode, vault, summary):
    assets, rejected = scan_local_assets(vault)
    note = "remote skipped: no endpoint/bucket/credentials" if mode == "push" else "remote listing skipped: no endpoint/bucket/credentials"
    for rel, reason in rejected:
        report("skip", rel, reason)
        summary.skip += 1
    for asset in assets:
        report("skip", asset.rel, "%s; %s" % (human_size(asset.size), note))
        summary.scanned += 1
        summary.skip += 1
    if not assets and not rejected:
        print("note: no local assets under %s" % (Path(vault) / "assets"))


def read_asset(asset):
    try:
        with open(asset.path, "rb") as handle:
            data = handle.read(MAX_ASSET_BYTES + 1)
    except OSError as exc:
        raise MirrorError("cannot read %s: %s" % (asset.rel, exc))
    if len(data) > MAX_ASSET_BYTES:
        raise MirrorError("%s is over 8 MiB" % asset.rel)
    if len(data) != asset.size or sha256_bytes(data) != asset.sha256:
        raise MirrorError("%s changed during the run; re-run to mirror the new content" % asset.rel)
    return data


def run_push(args, client, vault, settings, manifest, summary):
    assets, rejected = scan_local_assets(vault)
    for rel, reason in rejected:
        report("skip", rel, reason)
        summary.skip += 1
    remote = client.list_objects(settings.prefix + "assets/") if assets else {}
    for asset in assets:
        summary.scanned += 1
        key = s3_key(settings.prefix, asset.rel)
        remote_size = remote.get(key)
        if remote_size is None:
            action, reason = "push", "missing remote"
        elif remote_size != asset.size:
            action, reason = "push", "remote size %d != %d" % (remote_size, asset.size)
        else:
            cached = manifest.objects.get(key) or {}
            if cached.get("sha256") == asset.sha256 and cached.get("size") == asset.size:
                action, reason = "skip", "size+sha256 match (manifest)"
            else:
                try:
                    data = client.get_object(key)
                except S3Error as exc:
                    report("fail", asset.rel, str(exc))
                    summary.failed += 1
                    continue
                if data is not None and sha256_bytes(data) == asset.sha256:
                    action, reason = "skip", "size+sha256 match"
                    manifest.record(key, asset.size, asset.sha256, "verify")
                else:
                    action, reason = "push", "sha256 differs"
        if action == "skip":
            report("skip", asset.rel, reason)
            summary.skip += 1
            continue
        if args.dry_run:
            report("push", asset.rel, "%s; %s [dry-run]" % (human_size(asset.size), reason))
            summary.push += 1
            continue
        try:
            data = read_asset(asset)
            client.put_object(key, data, asset_content_type(asset.rel))
        except MirrorError as exc:
            report("fail", asset.rel, str(exc))
            summary.failed += 1
            continue
        manifest.record(key, asset.size, asset.sha256, "push")
        report("push", asset.rel, human_size(asset.size))
        summary.push += 1


def pull_target(vault, rel):
    root = (Path(vault) / "assets").resolve()
    target = Path(vault) / rel
    if target.is_symlink():
        raise MirrorError("local path is a symlink; refusing to write through it")
    parent = target.parent.resolve()
    if parent != root and root not in parent.parents:
        raise MirrorError("path escapes vault/assets")
    if target.exists() and target.is_dir():
        raise MirrorError("local path is a directory")
    return target


def write_atomic(target, data, root):
    target.parent.mkdir(parents=True, exist_ok=True)
    parent = target.parent.resolve()
    if parent != root and root not in parent.parents:
        raise MirrorError("refusing to write through a symlinked directory outside vault/assets")
    fd, tmp = tempfile.mkstemp(prefix=".assets-mirror-", dir=str(target.parent))
    try:
        with os.fdopen(fd, "wb") as handle:
            handle.write(data)
            handle.flush()
            os.fsync(handle.fileno())
        os.chmod(tmp, 0o644)
        os.replace(tmp, target)
    except BaseException:
        try:
            os.unlink(tmp)
        except OSError:
            pass
        raise


def run_pull(args, client, vault, settings, manifest, summary):
    asset_root = (Path(vault) / "assets").resolve()
    remote = client.list_objects(settings.prefix + "assets/")
    for key in sorted(remote):
        rel = key[len(settings.prefix):]
        if not is_asset_rel(rel):
            report("skip", rel or key, "not a whitelisted asset")
            summary.skip += 1
            continue
        size = remote[key]
        if size is not None and size > MAX_ASSET_BYTES:
            report("skip", rel, "remote size %d is over 8 MiB" % size)
            summary.skip += 1
            continue
        summary.scanned += 1
        try:
            target = pull_target(vault, rel)
        except MirrorError as exc:
            report("skip", rel, str(exc))
            summary.skip += 1
            continue
        data = None
        action = "pull"
        reason = "missing locally"
        if target.exists():
            local_size = target.stat().st_size
            if size is not None and local_size != size:
                action, reason = "conflict", "local size %d != remote %d" % (local_size, size)
            else:
                try:
                    data = client.get_object(key)
                except S3Error as exc:
                    report("fail", rel, str(exc))
                    summary.failed += 1
                    continue
                if data is None:
                    action, reason = "skip", "remote disappeared"
                else:
                    try:
                        local_sha, _ = sha256_file(target)
                    except OSError as exc:
                        report("fail", rel, "cannot read local file: %s" % exc)
                        summary.failed += 1
                        continue
                    if sha256_bytes(data) == local_sha:
                        action, reason = "skip", "size+sha256 match"
                    else:
                        action, reason = "conflict", "content differs"
        if action == "conflict" and args.force:
            action, reason = "pull", "forced overwrite"
        if action == "skip":
            report("skip", rel, reason)
            summary.skip += 1
            continue
        if action == "conflict":
            report("conflict", rel, "%s (use --force to overwrite)" % reason)
            summary.conflict += 1
            continue
        if args.dry_run:
            report("pull", rel, "%s; %s [dry-run]" % (human_size(size) if size is not None else "?", reason))
            summary.pull += 1
            continue
        if data is None:
            try:
                data = client.get_object(key)
            except S3Error as exc:
                report("fail", rel, str(exc))
                summary.failed += 1
                continue
            if data is None:
                report("skip", rel, "remote disappeared")
                summary.skip += 1
                continue
        if len(data) > MAX_ASSET_BYTES:
            report("fail", rel, "remote object is over 8 MiB")
            summary.failed += 1
            continue
        try:
            write_atomic(target, data, asset_root)
        except (OSError, MirrorError) as exc:
            report("fail", rel, "cannot write: %s" % exc)
            summary.failed += 1
            continue
        manifest.record(key, len(data), sha256_bytes(data), "pull")
        report("pull", rel, human_size(len(data)))
        summary.pull += 1


# --------------------------------------------------------------------------- CLI


def parse_args(argv):
    parser = argparse.ArgumentParser(
        prog=PROG,
        description="Mirror <vault>/assets/** images to/from S3 or Cloudflare R2 (stdlib only).",
    )
    parser.add_argument("mode", choices=("push", "pull"), help="push = upload local assets, pull = download remote assets")
    parser.add_argument("--vault", metavar="DIR")
    parser.add_argument("--config", metavar="PATH")
    parser.add_argument("--endpoint", metavar="URL")
    parser.add_argument("--bucket", metavar="NAME")
    parser.add_argument("--prefix", metavar="PREFIX")
    parser.add_argument("--region", metavar="REGION")
    parser.add_argument("--access-key", metavar="K")
    parser.add_argument("--secret-key", metavar="S")
    parser.add_argument("--dry-run", action="store_true", help="plan only; never write locally or remotely")
    parser.add_argument("--manifest", metavar="PATH")
    parser.add_argument("--force", action="store_true", help="pull: overwrite a local file whose content differs")
    parser.add_argument("--timeout", type=float, default=30.0, metavar="SECONDS")
    args = parser.parse_args(argv)
    if args.force and args.mode != "pull":
        parser.error("--force is only valid with pull")
    return args


def run(args):
    config_path = resolve_config_path(args)
    config = load_config(config_path)
    vault = resolve_vault(args, config)
    settings = resolve_settings(args, config)
    manifest_path = resolve_manifest_path(args, vault)
    manifest = Manifest(manifest_path)
    summary = Summary()

    client = None
    if settings.remote_ready():
        client = S3Client(
            settings.endpoint,
            settings.bucket,
            settings.access_key,
            settings.secret_key,
            region=settings.region,
            timeout=args.timeout,
        )
    elif not args.dry_run:
        raise MirrorError(
            "missing remote settings (endpoint/bucket/access_key/secret_key); "
            "set sync.* in config.json or RUNENOTE_S3_*, or use --dry-run"
        )

    if args.dry_run:
        print("dry-run: no remote writes")

    try:
        if client is None:
            run_local_only(args.mode, vault, summary)
        elif args.mode == "push":
            run_push(args, client, vault, settings, manifest, summary)
        else:
            run_pull(args, client, vault, settings, manifest, summary)
    except OfflineError as exc:
        if not args.dry_run:
            raise
        print("note: %s; listing local assets only" % exc, file=sys.stderr)
        run_local_only(args.mode, vault, summary)

    if not args.dry_run:
        try:
            manifest.save()
        except OSError as exc:
            raise MirrorError("cannot write manifest %s: %s" % (manifest.path, exc))
    print(summary.line(args.dry_run))
    return 0 if summary.failed == 0 else 1


def main(argv=None):
    args = parse_args(sys.argv[1:] if argv is None else list(argv))
    try:
        return run(args)
    except MirrorError as exc:
        print("%s: error: %s" % (PROG, exc), file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
