#!/usr/bin/env python3
"""Unit and integration tests for scripts/deploy/assets-mirror.py.

Runs entirely against 127.0.0.1: a local mock S3 server (tests/mock_s3.py) plus
pure-function tests. No real R2/S3 endpoint or credentials are involved.

    python3 scripts/deploy/test_assets_mirror.py
    python3 -m unittest scripts.deploy.test_assets_mirror   # from the repo root
"""

import contextlib
import importlib.util
import io
import json
import os
import socket
import sys
import tempfile
import threading
import unittest
from http.server import ThreadingHTTPServer
from pathlib import Path
from unittest import mock

HERE = Path(__file__).resolve()
REPO = HERE.parents[2]


def _load(name, path):
    spec = importlib.util.spec_from_file_location(name, str(path))
    module = importlib.util.module_from_spec(spec)
    sys.modules[name] = module
    spec.loader.exec_module(module)
    return module


mirror = _load("assets_mirror_under_test", REPO / "scripts/deploy/assets-mirror.py")
mock_s3 = _load("runenote_mock_s3", REPO / "tests/mock_s3.py")


# --------------------------------------------------------------------------- mock server


class MockS3Server:
    def __init__(self):
        self.httpd = ThreadingHTTPServer(("127.0.0.1", 0), mock_s3.Handler)
        self.thread = threading.Thread(target=self.httpd.serve_forever, daemon=True)
        self.thread.start()
        self.base = "http://127.0.0.1:%d" % self.httpd.server_address[1]

    def stop(self):
        self.httpd.shutdown()
        self.httpd.server_close()
        self.thread.join(timeout=5)

    def reset(self):
        with mock_s3.LOCK:
            mock_s3.OBJECTS.clear()
            mock_s3.FAIL.clear()
            for key in mock_s3.STATS:
                mock_s3.STATS[key] = 0

    def stats(self):
        with mock_s3.LOCK:
            return dict(mock_s3.STATS)

    def objects(self):
        with mock_s3.LOCK:
            return {key: bytes(obj["data"]) for key, obj in mock_s3.OBJECTS.items()}

    def put(self, key, data):
        with mock_s3.LOCK:
            mock_s3.OBJECTS[key] = {"data": data, "mtime": 0}

    def queue_failure(self, status=503):
        with mock_s3.LOCK:
            mock_s3.FAIL.append(status)


# --------------------------------------------------------------------------- pure functions


class SigV4Tests(unittest.TestCase):
    def test_sigv4_matches_aws_documented_get_object_vector(self):
        # https://docs.aws.amazon.com/AmazonS3/latest/API/sig-v4-header-based-auth.html
        signed = mirror.sign_v4(
            method="GET",
            uri="/test.txt",
            query="",
            headers={
                "host": "examplebucket.s3.amazonaws.com",
                "range": "bytes=0-9",
                "x-amz-content-sha256": mirror.sha256_bytes(b""),
                "x-amz-date": "20130524T000000Z",
            },
            payload=b"",
            access_key="AKIAIOSFODNN7EXAMPLE",
            secret_key="wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY",
            region="us-east-1",
            service="s3",
            amz_date="20130524T000000Z",
        )
        self.assertEqual(
            signed.signature, "f0e8bdb87c964420e857bd35b5d6ed310bd44f0170aba48dd91039c6036bdb41"
        )
        self.assertEqual(signed.signed_headers, "host;range;x-amz-content-sha256;x-amz-date")
        self.assertIn("range:bytes=0-9", signed.canonical_request)
        self.assertTrue(signed.authorization.startswith("AWS4-HMAC-SHA256 Credential=AKIAIOSFODNN7EXAMPLE/20130524/us-east-1/s3/aws4_request"))

    def test_uri_encode(self):
        self.assertEqual(
            mirror.uri_encode("assets/a b/中文.png"), "assets%2Fa%20b%2F%E4%B8%AD%E6%96%87.png"
        )
        self.assertEqual(mirror.uri_encode("assets/a b", encode_slash=False), "assets/a%20b")
        self.assertEqual(mirror.uri_encode("a+b&c=d"), "a%2Bb%26c%3Dd")
        self.assertEqual(mirror.uri_encode("~-_."), "~-_.")

    def test_canonical_query_sorts_and_encodes(self):
        self.assertEqual(
            mirror.canonical_query([("prefix", "assets/a b"), ("list-type", "2")]),
            "list-type=2&prefix=assets%2Fa%20b",
        )
        self.assertEqual(mirror.canonical_query([]), "")

    def test_normalize_prefix(self):
        cases = {
            "": "",
            "/": "",
            "runenote": "runenote/",
            "runenote/": "runenote/",
            "/runenote//": "runenote/",
            "a/b": "a/b/",
            " /a//b/ ": "a/b/",
        }
        for raw, expected in cases.items():
            self.assertEqual(mirror.normalize_prefix(raw), expected, raw)

    def test_s3_key_never_duplicates_assets(self):
        self.assertEqual(mirror.s3_key("", "assets/a.png"), "assets/a.png")
        self.assertEqual(mirror.s3_key("runenote/", "assets/a.png"), "runenote/assets/a.png")
        self.assertEqual(mirror.s3_key("/runenote//", "assets/a.png"), "runenote/assets/a.png")

    def test_asset_whitelist(self):
        good = ["assets/x.png", "assets/sub/x.JPG", "assets/a.b.webp", "assets/图 片.jpeg"]
        bad = [
            "",
            "assets/",
            "assets/x.txt",
            "assets/x.svg",
            "assets/.hidden/x.png",
            "assets/x/.y.png",
            "assets/../x.png",
            "assets/./x.png",
            "assets//x.png",
            "assets\\x.png",
            "assets/x.conflict-1.png",
            "notes/x.png",
            "/assets/x.png",
            "assets/x.png\x00",
        ]
        for rel in good:
            self.assertTrue(mirror.is_asset_rel(rel), rel)
        for rel in bad:
            self.assertFalse(mirror.is_asset_rel(rel), rel)


class SettingsTests(unittest.TestCase):
    def test_cli_then_env_then_config(self):
        args = mirror.parse_args(["push", "--bucket", "cli-bucket"])
        config = {"sync": {"endpoint": "http://config", "bucket": "cfg", "region": "cfg-region",
                           "access_key": "cfg-ak", "prefix": "cfg/"}}
        env = {"RUNENOTE_S3_ENDPOINT": "http://env", "RUNENOTE_S3_ACCESS_KEY": "env-ak"}
        settings = mirror.resolve_settings(args, config, env)
        self.assertEqual(settings.endpoint, "http://env")
        self.assertEqual(settings.bucket, "cli-bucket")
        self.assertEqual(settings.access_key, "env-ak")
        self.assertEqual(settings.region, "cfg-region")
        self.assertEqual(settings.prefix, "cfg/")

    def test_prefix_env_and_empty_cli(self):
        args = mirror.parse_args(["push", "--prefix", ""])
        settings = mirror.resolve_settings(args, {"sync": {"prefix": "cfg/"}}, {"RUNENOTE_S3_PREFIX": "env/"})
        self.assertEqual(settings.prefix, "")
        args = mirror.parse_args(["push"])
        settings = mirror.resolve_settings(args, {"sync": {"prefix": "cfg/"}}, {"RUNENOTE_S3_PREFIX": "env/"})
        self.assertEqual(settings.prefix, "env/")

    def test_bad_endpoint_rejected(self):
        args = mirror.parse_args(["push", "--endpoint", "ftp://example"])
        with self.assertRaises(mirror.MirrorError):
            mirror.resolve_settings(args, {}, {})


# --------------------------------------------------------------------------- integration


class MirrorTestCase(unittest.TestCase):
    def setUp(self):
        self.s3 = MockS3Server()
        self.addCleanup(self.s3.stop)
        self.s3.reset()
        self.tmpdir = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmpdir.cleanup)
        self.tmp = Path(self.tmpdir.name)
        self.manifest = self.tmp / "app" / "manifest.json"
        self.config = self.write_config()

    def write_config(self, name="config.json", **sync):
        values = {
            "endpoint": self.s3.base,
            "bucket": "test-bucket",
            "prefix": "runenote/",
            "region": "auto",
            "access_key": "test-access",
            "secret_key": "test-secret",
        }
        values.update(sync)
        path = self.tmp / name
        path.write_text(json.dumps({"sync": values}), encoding="utf-8")
        return path

    def make_vault(self, name="vault"):
        vault = self.tmp / name
        (vault / "assets").mkdir(parents=True)
        return vault

    def write_asset(self, vault, rel, data):
        path = vault / rel
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(data)
        return path

    def run_cli(self, *argv):
        out, err = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            code = mirror.main(list(argv))
        return code, out.getvalue(), err.getvalue()

    def push(self, vault, *extra, config=None, manifest=None):
        return self.run_cli(
            "push",
            "--vault", str(vault),
            "--config", str(config or self.config),
            "--manifest", str(manifest or self.manifest),
            *extra,
        )

    def pull(self, vault, *extra, config=None, manifest=None):
        return self.run_cli(
            "pull",
            "--vault", str(vault),
            "--config", str(config or self.config),
            "--manifest", str(manifest or self.manifest),
            *extra,
        )


class PushPullTests(MirrorTestCase):
    def test_push_pull_roundtrip(self):
        vault = self.make_vault()
        self.write_asset(vault, "assets/pasted-1.png", b"\x89PNG-one")
        self.write_asset(vault, "assets/sub/photo.JPG", b"jpeg-two")

        code, out, err = self.push(vault)
        self.assertEqual(code, 0, out + err)
        objects = self.s3.objects()
        self.assertEqual(
            set(objects), {"runenote/assets/pasted-1.png", "runenote/assets/sub/photo.JPG"}
        )
        self.assertEqual(objects["runenote/assets/pasted-1.png"], b"\x89PNG-one")

        vault2 = self.make_vault("vault2")
        manifest2 = self.tmp / "app2" / "manifest.json"
        code, out, err = self.pull(vault2, manifest=manifest2)
        self.assertEqual(code, 0, out + err)
        self.assertEqual((vault2 / "assets/pasted-1.png").read_bytes(), b"\x89PNG-one")
        self.assertEqual((vault2 / "assets/sub/photo.JPG").read_bytes(), b"jpeg-two")

    def test_dry_run_makes_no_writes(self):
        vault = self.make_vault()
        self.write_asset(vault, "assets/a.png", b"aaa")
        self.write_asset(vault, "assets/b.png", b"bbb")

        code, out, err = self.push(vault, "--dry-run")
        self.assertEqual(code, 0, out + err)
        self.assertIn("dry-run: no remote writes", out)
        self.assertIn("push", out)
        self.assertEqual(self.s3.stats().get("put", 0), 0)
        self.assertEqual(self.s3.objects(), {})

        # Seed the remote with a real push, then dry-run pull into an empty vault.
        self.assertEqual(self.push(vault)[0], 0)
        puts_before = self.s3.stats().get("put", 0)
        vault2 = self.make_vault("vault2")
        code, out, err = self.pull(vault2, "--dry-run")
        self.assertEqual(code, 0, out + err)
        self.assertIn("pull", out)
        self.assertEqual(self.s3.stats().get("put", 0), puts_before)
        self.assertEqual(list((vault2 / "assets").rglob("*")), [])

    def test_push_skips_matching_content(self):
        vault = self.make_vault()
        self.write_asset(vault, "assets/a.png", b"same-content")
        self.assertEqual(self.push(vault)[0], 0)
        puts = self.s3.stats()["put"]

        # Second run: the manifest proves sha256, no GET and no PUT.
        code, out, err = self.push(vault)
        self.assertEqual(code, 0, out + err)
        self.assertIn("manifest", out)
        self.assertEqual(self.s3.stats()["put"], puts)

        # Third run without a manifest: read-only GET comparison still skips.
        self.manifest.unlink()
        code, out, err = self.push(vault)
        self.assertEqual(code, 0, out + err)
        self.assertIn("size+sha256 match", out)
        self.assertEqual(self.s3.stats()["put"], puts)

    def test_push_reuploads_when_same_size_content_changed(self):
        vault = self.make_vault()
        path = self.write_asset(vault, "assets/a.png", b"AAAA")
        self.assertEqual(self.push(vault)[0], 0)
        self.assertEqual(self.s3.objects()["runenote/assets/a.png"], b"AAAA")

        path.write_bytes(b"BBBB")
        code, out, err = self.push(vault)
        self.assertEqual(code, 0, out + err)
        self.assertEqual(self.s3.objects()["runenote/assets/a.png"], b"BBBB")
        self.assertEqual(self.s3.stats()["put"], 2)

    def test_push_does_not_delete_remote_extras(self):
        vault = self.make_vault()
        self.write_asset(vault, "assets/a.png", b"aaa")
        self.assertEqual(self.push(vault)[0], 0)
        self.s3.put("runenote/assets/extra.png", b"extra")
        self.assertEqual(self.push(vault)[0], 0)
        self.assertIn("runenote/assets/extra.png", self.s3.objects())

    def test_pull_conflict_keeps_local_unless_forced(self):
        self.s3.put("runenote/assets/x.png", b"remote")
        vault = self.make_vault()
        local = self.write_asset(vault, "assets/x.png", b"local")

        code, out, err = self.pull(vault)
        self.assertEqual(code, 0, out + err)
        self.assertIn("conflict", out)
        self.assertEqual(local.read_bytes(), b"local")

        code, out, err = self.pull(vault, "--force")
        self.assertEqual(code, 0, out + err)
        self.assertEqual(local.read_bytes(), b"remote")

    def test_pull_same_size_different_content_is_conflict(self):
        self.s3.put("runenote/assets/x.png", b"AAAA")
        vault = self.make_vault()
        local = self.write_asset(vault, "assets/x.png", b"BBBB")
        code, out, err = self.pull(vault)
        self.assertEqual(code, 0, out + err)
        self.assertIn("content differs", out)
        self.assertEqual(local.read_bytes(), b"BBBB")

    def test_pull_same_content_skips(self):
        self.s3.put("runenote/assets/x.png", b"same")
        vault = self.make_vault()
        self.write_asset(vault, "assets/x.png", b"same")
        code, out, err = self.pull(vault)
        self.assertEqual(code, 0, out + err)
        self.assertIn("size+sha256 match", out)
        self.assertIn("pull=0", out)

    def test_pull_ignores_non_asset_and_oversized_remote(self):
        self.s3.put("runenote/assets/evil.txt", b"x")
        self.s3.put("runenote/notes.md", b"y")
        self.s3.put("runenote/assets/good.png", b"z")
        self.s3.put("runenote/assets/huge.png", b"x" * (mirror.MAX_ASSET_BYTES + 1))
        vault = self.make_vault()
        code, out, err = self.pull(vault)
        self.assertEqual(code, 0, out + err)
        self.assertEqual((vault / "assets/good.png").read_bytes(), b"z")
        self.assertFalse((vault / "assets/evil.txt").exists())
        self.assertFalse((vault / "assets/huge.png").exists())


class ScanAndWhitelistTests(MirrorTestCase):
    def test_push_only_mirrors_whitelisted_images(self):
        vault = self.make_vault()
        self.write_asset(vault, "assets/ok.png", b"1")
        self.write_asset(vault, "assets/sub/ok2.JPG", b"2")
        self.write_asset(vault, "assets/no.txt", b"3")
        self.write_asset(vault, "assets/x.svg", b"4")
        self.write_asset(vault, "assets/.hidden/h.png", b"5")
        self.write_asset(vault, "assets/x.conflict-1.png", b"6")
        self.write_asset(vault, "assets/.dot.png", b"7")
        code, out, err = self.push(vault)
        self.assertEqual(code, 0, out + err)
        self.assertEqual(
            set(self.s3.objects()), {"runenote/assets/ok.png", "runenote/assets/sub/ok2.JPG"}
        )

    def test_oversized_file_is_skipped(self):
        vault = self.make_vault()
        big = vault / "assets/big.png"
        with open(big, "wb") as handle:
            handle.truncate(mirror.MAX_ASSET_BYTES + 1)
        code, out, err = self.push(vault)
        self.assertEqual(code, 0, out + err)
        self.assertIn("over 8 MiB", out)
        self.assertEqual(self.s3.objects(), {})

    def test_symlinked_file_is_not_followed(self):
        vault = self.make_vault()
        outside = self.tmp / "outside.png"
        outside.write_bytes(b"secret")
        os.symlink(outside, vault / "assets/link.png")
        code, out, err = self.push(vault)
        self.assertEqual(code, 0, out + err)
        self.assertIn("symlink", out)
        self.assertEqual(self.s3.objects(), {})


class PrefixTests(MirrorTestCase):
    def test_empty_and_messy_prefixes(self):
        vault = self.make_vault()
        self.write_asset(vault, "assets/a.png", b"aaa")

        config = self.write_config("empty.json", prefix="")
        self.assertEqual(self.push(vault, config=config, manifest=self.tmp / "m1.json")[0], 0)
        self.assertIn("assets/a.png", self.s3.objects())

        config = self.write_config("messy.json", prefix="/runenote//")
        self.assertEqual(self.push(vault, config=config, manifest=self.tmp / "m2.json")[0], 0)
        self.assertIn("runenote/assets/a.png", self.s3.objects())


class ErrorAndConfigTests(MirrorTestCase):
    def test_http_failure_exits_nonzero_and_summarizes(self):
        vault = self.make_vault()
        self.write_asset(vault, "assets/a.png", b"aaa")
        self.s3.queue_failure(503)
        code, out, err = self.push(vault)
        self.assertEqual(code, 1)
        self.assertIn("HTTP 503", out)
        self.assertIn("failed=1", out)

    def test_secret_is_never_printed(self):
        secret = "super-secret-value"
        config = self.write_config(secret_key=secret)
        vault = self.make_vault()
        self.write_asset(vault, "assets/a.png", b"aaa")
        self.s3.queue_failure(500)
        code, out, err = self.push(vault, config=config)
        self.assertEqual(code, 1)
        self.assertNotIn(secret, out + err)

    def test_manifest_default_location_is_app_dir_not_vault(self):
        app = self.tmp / "appdir"
        vault = self.make_vault()
        self.write_asset(vault, "assets/a.png", b"aaa")
        with mock.patch.dict(os.environ, {"RUNENOTE_APP_DIR": str(app)}):
            code, out, err = self.run_cli(
                "push", "--vault", str(vault), "--config", str(self.config)
            )
        self.assertEqual(code, 0, out + err)
        self.assertTrue((app / "plugin-data/assets-mirror/manifest.json").is_file())
        self.assertEqual(list(vault.rglob("manifest.json")), [])

    def test_manifest_inside_vault_is_rejected(self):
        vault = self.make_vault()
        self.write_asset(vault, "assets/a.png", b"aaa")
        code, out, err = self.push(vault, manifest=vault / "manifest.json")
        self.assertEqual(code, 1)
        self.assertIn("must not live inside the vault", err)
        self.assertFalse((vault / "manifest.json").exists())

    def test_dry_run_without_credentials_lists_local_assets(self):
        config = self.write_config("empty.json", endpoint="", bucket="", access_key="", secret_key="")
        vault = self.make_vault()
        self.write_asset(vault, "assets/a.png", b"aaa")
        code, out, err = self.push(vault, "--dry-run", config=config)
        self.assertEqual(code, 0, out + err)
        self.assertIn("assets/a.png", out)
        self.assertIn("remote skipped", out)

    def test_real_run_without_credentials_fails(self):
        config = self.write_config("empty.json", endpoint="", bucket="", access_key="", secret_key="")
        vault = self.make_vault()
        self.write_asset(vault, "assets/a.png", b"aaa")
        code, out, err = self.push(vault, config=config)
        self.assertEqual(code, 1)
        self.assertIn("missing remote settings", err)

    def test_dry_run_falls_back_when_endpoint_unreachable(self):
        sock = socket.socket()
        sock.bind(("127.0.0.1", 0))
        port = sock.getsockname()[1]
        sock.close()
        config = self.write_config("offline.json", endpoint="http://127.0.0.1:%d" % port)
        vault = self.make_vault()
        self.write_asset(vault, "assets/a.png", b"aaa")
        code, out, err = self.push(vault, "--dry-run", config=config)
        self.assertEqual(code, 0, out + err)
        self.assertIn("listing local assets only", err)
        self.assertIn("assets/a.png", out)

    def test_invalid_config_json(self):
        bad = self.tmp / "bad.json"
        bad.write_text("{not json", encoding="utf-8")
        vault = self.make_vault()
        code, out, err = self.run_cli("push", "--vault", str(vault), "--config", str(bad))
        self.assertEqual(code, 1)
        self.assertIn("invalid JSON", err)

    def test_missing_explicit_config(self):
        vault = self.make_vault()
        code, out, err = self.run_cli(
            "push", "--vault", str(vault), "--config", str(self.tmp / "nope.json")
        )
        self.assertEqual(code, 1)
        self.assertIn("config not found", err)


class ClientTests(MirrorTestCase):
    def client(self):
        return mirror.S3Client(self.s3.base, "test-bucket", "access", "secret", region="auto")

    def test_list_objects_paginates(self):
        for index in range(5):
            self.s3.put("runenote/assets/p%d.png" % index, b"x")
        objects = self.client().list_objects("runenote/assets/", page_size=2)
        self.assertEqual(sorted(objects), ["runenote/assets/p%d.png" % i for i in range(5)])

    def test_head_object(self):
        self.s3.put("runenote/assets/x.png", b"abc")
        client = self.client()
        self.assertIsNotNone(client.head_object("runenote/assets/x.png"))
        self.assertIsNone(client.head_object("runenote/assets/missing.png"))

    def test_get_missing_object_returns_none(self):
        self.assertIsNone(self.client().get_object("runenote/assets/missing.png"))


if __name__ == "__main__":
    unittest.main(verbosity=2)
