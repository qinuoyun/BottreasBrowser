import base64
import json
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

from cryptography.hazmat.primitives import serialization
from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey

from bottreas_kernel import manifest

WHEN = "2026-12-14T00:00:00Z"


class ManifestTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.dir = Path(tmp.name)
        self.key = Ed25519PrivateKey.generate()
        self.public = manifest.public_bytes(self.key)
        self.package = self.dir / "bottreas-kernel-160.0.8195.20-1-macos-arm64.zip"
        self.package.write_bytes(b"kernel")
        self.kernel = manifest.entry(
            self.package, "160.0.8195.20", 1, "macos-arm64", "https://example.com/k/")

    def payload(self, sequence=3, **changes):
        return manifest.create([self.kernel | changes], sequence, WHEN)

    def test_round_trip(self):
        envelope = manifest.sign(self.payload(), [self.key])
        result = manifest.verify(envelope, [self.public], min_sequence=3)
        self.assertEqual(result["kernels"], [self.kernel])
        self.assertEqual(self.kernel["url"], f"https://example.com/k/{self.package.name}")
        manifest.verify_file(result["kernels"][0], self.package)

    def test_tampering(self):
        envelope = json.loads(manifest.sign(self.payload(), [self.key]))
        changed = base64.b64decode(envelope["payload"]).replace(b"example.com", b"evil.com")
        envelope["payload"] = base64.b64encode(changed).decode()
        with self.assertRaisesRegex(ValueError, "签名无效"):
            manifest.verify(json.dumps(envelope).encode(), [self.public])

    def test_untrusted_or_missing_signature(self):
        other = manifest.public_bytes(Ed25519PrivateKey.generate())
        envelope = manifest.sign(self.payload(), [self.key])
        for keys in ([other], []):
            with self.assertRaisesRegex(ValueError, "签名无效"):
                manifest.verify(envelope, keys)
        unsigned = json.loads(envelope) | {"signatures": []}
        with self.assertRaisesRegex(ValueError, "签名无效"):
            manifest.verify(json.dumps(unsigned).encode(), [self.public])

    def test_signature_without_context_is_rejected(self):
        payload = self.payload()
        envelope = json.loads(manifest.sign(payload, [self.key]))
        envelope["signatures"][0]["signature"] = base64.b64encode(self.key.sign(payload)).decode()
        with self.assertRaisesRegex(ValueError, "签名无效"):
            manifest.verify(json.dumps(envelope).encode(), [self.public])

    def test_key_rotation(self):
        new = Ed25519PrivateKey.generate()
        envelope = manifest.sign(self.payload(), [self.key, new])
        for key in (self.public, manifest.public_bytes(new)):
            manifest.verify(envelope, [key])

    def test_rollback(self):
        envelope = manifest.sign(self.payload(sequence=3), [self.key])
        with self.assertRaisesRegex(ValueError, "旧"):
            manifest.verify(envelope, [self.public], min_sequence=4)

    def test_rejects_bad_values(self):
        for changes in (
            {"url": "http://example.com/k.zip"}, {"url": "https://u:p@example.com/k.zip"},
            {"url": "https:///k.zip"}, {"url": "https://example.com/a b"},
            {"executable": "../x"}, {"executable": "/bin/sh"}, {"executable": "a\\..\\b"},
            {"executable": "a//b"}, {"sha256": "A" * 64}, {"sha256": "0" * 63},
            {"size": 0}, {"size": True}, {"size": "1"}, {"build": 0}, {"platform": "linux"},
            {"version": "160"}, {"version": None}, {"extra": 1},
        ):
            with self.subTest(changes), self.assertRaises(ValueError):
                self.payload(**changes)
        with self.assertRaisesRegex(ValueError, "重复"):
            manifest.create([self.kernel, self.kernel], 1, WHEN)
        with self.assertRaises(ValueError):
            manifest.create([self.kernel], 1, "today")

    def test_duplicate_json_keys(self):
        with self.assertRaisesRegex(ValueError, "重复"):
            manifest.verify(b'{"payload":"","payload":"","signatures":[]}', [self.public])

    def test_wrong_package(self):
        self.package.write_bytes(b"other!")
        with self.assertRaisesRegex(ValueError, "不符"):
            manifest.verify_file(self.kernel, self.package)
        with self.assertRaisesRegex(ValueError, "包名"):
            manifest.entry(self.package, "160.0.8195.20", 2, "macos-arm64", "https://e.com")

    def test_openssl_agrees(self):
        # 用另一套实现验签，确认文档写的签名方式就是实际做法。
        openssl = shutil.which("openssl")
        text = openssl and subprocess.run([openssl, "version"], capture_output=True, text=True).stdout
        if not text or not text.startswith("OpenSSL 3") and not text.startswith("OpenSSL 4"):
            self.skipTest("需要 OpenSSL 3 以上")
        envelope = json.loads(manifest.sign(self.payload(), [self.key]))
        (self.dir / "message").write_bytes(
            b"bottreas-kernel-manifest-v1\n" + base64.b64decode(envelope["payload"]))
        (self.dir / "sig").write_bytes(base64.b64decode(envelope["signatures"][0]["signature"]))
        (self.dir / "pub.pem").write_bytes(self.key.public_key().public_bytes(
            serialization.Encoding.PEM, serialization.PublicFormat.SubjectPublicKeyInfo))
        subprocess.run(
            [openssl, "pkeyutl", "-verify", "-pubin", "-inkey", "pub.pem", "-rawin",
             "-in", "message", "-sigfile", "sig"], cwd=self.dir, check=True, capture_output=True)
