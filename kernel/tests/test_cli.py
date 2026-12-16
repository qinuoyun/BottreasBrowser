import os
import re
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

from bottreas_kernel import KERNEL_DIR, PLATFORMS, branding

VERSION = (KERNEL_DIR / "VERSION").read_text().strip()


def run(*args, **env):
    return subprocess.run(
        [sys.executable, str(KERNEL_DIR / "scripts/kernel.py"), *map(str, args)],
        capture_output=True, text=True, encoding="utf-8", env=os.environ | env)


class CliTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.dir = Path(tmp.name)

    def test_manifest_flow(self):
        made = run("keygen", self.dir / "key.pem")
        public = re.search(r"[0-9a-f]{64}", made.stdout)[0]
        if os.name == "posix":
            self.assertEqual((self.dir / "key.pem").stat().st_mode & 0o777, 0o600)
        self.assertNotEqual(run("keygen", self.dir / "key.pem").returncode, 0)
        for platform in PLATFORMS:
            name = run("package-name", "--platform", platform, "--build", 2).stdout.strip()
            self.assertEqual(name, f"bottreas-kernel-{VERSION}-2-{platform}.zip")
            (self.dir / name).write_bytes(platform.encode())
        out = self.dir / "manifest.json"
        created = run("manifest-create", "--packages", self.dir, "--build", 2, "--sequence", 7,
                      "--base-url", "https://example.com", "--key", self.dir / "key.pem", "--output", out)
        self.assertEqual(created.returncode, 0, created.stderr)
        verify = ["manifest-verify", out, "--public-key", public, "--packages", self.dir]
        self.assertEqual(run(*verify).returncode, 0)
        self.assertNotEqual(run(*verify, "--min-sequence", 8).returncode, 0)
        (self.dir / name).write_bytes(b"changed")
        self.assertIn("不符", run(*verify).stderr)

    def test_package_name_needs_no_third_party_module(self):
        # 打包任务的机器上没有安装 requirements.txt。
        (self.dir / "cryptography.py").write_text("raise ImportError('没有安装')\n", "utf-8")
        result = run("package-name", "--platform", "linux-x64", "--build", 1, PYTHONPATH=str(self.dir))
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_private_key_stays_out_of_the_repository(self):
        target = KERNEL_DIR / "never.pem"
        self.assertIn("仓库", run("keygen", target).stderr)
        self.assertFalse(target.exists())

    def test_render_args(self):
        out = self.dir / "out/args.gn"
        result = run("render-args", "--platform", "macos-arm64", "--output", out,
                     GOOGLE_API_KEY="secret", GN_ARGS_EXTRA="symbol_level = 1;chrome_pgo_phase = 0")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertNotIn("secret", result.stdout + result.stderr)
        self.assertIn("chrome_pgo_phase = 0\n", out.read_text())

    def test_branding(self):
        theme, src = self.dir / "theme", self.dir / "src"
        (theme / "chromium/mac").mkdir(parents=True)
        (src / branding.THEME / "chromium/mac").mkdir(parents=True)
        (theme / "chromium/mac/app.icns").write_bytes(b"new")
        (theme / ".DS_Store").write_bytes(b"")
        (src / branding.THEME / "chromium/mac/app.icns").write_bytes(b"old")
        self.assertIn("chromium/mac/Assets.car", branding.missing(theme, "macos-arm64"))
        self.assertEqual(branding.overlay(theme, src), ["chromium/mac/app.icns"])
        self.assertEqual((src / branding.THEME / "chromium/mac/app.icns").read_bytes(), b"new")
        (theme / "icon.png").write_bytes(b"")
        with self.assertRaisesRegex(ValueError, "icon.png"):
            branding.overlay(theme, src)
