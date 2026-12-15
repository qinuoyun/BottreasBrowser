import json
import unittest

from bottreas_kernel import KERNEL_DIR
from bottreas_kernel.version import Version, latest


class VersionTest(unittest.TestCase):
    def test_parse_and_order(self):
        self.assertEqual(str(Version.parse("160.0.8195.20\n")), "160.0.8195.20")
        self.assertLess(Version.parse("160.0.8195.9"), Version.parse("160.0.8195.20"))
        self.assertEqual(Version.parse("160.0.8195.20").major, 160)

    def test_rejects_anything_else(self):
        for text in ("", "160", "160.0.8195", "160.0.8195.20.1", "v160.0.1.2",
                     "160.0.1.02", "160.0.1.2; rm", "160.0.1.2\n1.1.1.1"):
            with self.subTest(text), self.assertRaises(ValueError):
                Version.parse(text)

    def test_latest_is_the_highest_not_the_first(self):
        urls = []

        def get(url):
            urls.append(url)
            return json.dumps({"versions": [
                {"version": "160.0.8195.9"}, {"version": "160.0.8195.20"},
                {"version": "156.0.8078.149"}]}).encode()

        self.assertEqual(str(latest("windows-x64", get)), "160.0.8195.20")
        self.assertIn("/win64/channels/extended/", urls[0])

    def test_latest_with_no_versions_fails(self):
        with self.assertRaises(ValueError):
            latest("macos-arm64", lambda url: b"{}")

    def test_version_file(self):
        Version.parse((KERNEL_DIR / "VERSION").read_text())
