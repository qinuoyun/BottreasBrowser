import tempfile
import unittest
from pathlib import Path

from bottreas_kernel import KERNEL_DIR, PLATFORMS, gnargs

ARGS = KERNEL_DIR / "args"


class GnArgsTest(unittest.TestCase):
    def test_real_files_render(self):
        for platform in PLATFORMS:
            text = gnargs.render(ARGS, platform)
            self.assertIn("proprietary_codecs = true\n", text)
            self.assertIn('ffmpeg_branding = "Chrome"\n', text)
            self.assertNotIn("google_api_key", text)

    def test_key_is_escaped(self):
        text = gnargs.render(ARGS, "macos-arm64", api_key='a"$b\\')
        self.assertIn('google_api_key = "a\\"\\$b\\\\"\n', text)
        with self.assertRaises(ValueError):
            gnargs.render(ARGS, "macos-arm64", api_key="a\nis_debug = true")

    def test_overrides_win_but_cannot_break_the_rules(self):
        text = gnargs.render(ARGS, "macos-arm64", overrides="chrome_pgo_phase = 0\nsymbol_level = 1")
        self.assertIn("chrome_pgo_phase = 0\n", text)
        self.assertIn("\nsymbol_level = 1\n", text)
        self.assertNotIn("\nsymbol_level = 0\n", text)
        for bad in ("proprietary_codecs = false", "is_chrome_branded = true",
                    "use_seccomp_sandbox = false", 'target_cpu = "x64"',
                    "is_debug = true", 'import("//x.gni")'):
            with self.subTest(bad), self.assertRaises(ValueError):
                gnargs.render(ARGS, "macos-arm64", overrides=bad)

    def test_duplicates_between_files(self):
        with tempfile.TemporaryDirectory() as tmp:
            (Path(tmp) / "common.gn").write_text("a = true\n")
            (Path(tmp) / "macos-arm64.gn").write_text("a = false\n")
            with self.assertRaisesRegex(ValueError, "重复"):
                gnargs.render(Path(tmp), "macos-arm64")
