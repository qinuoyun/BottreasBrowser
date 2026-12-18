import unittest
from pathlib import Path
import tempfile

from bottreas_kernel import shell
from bottreas_kernel.pak import Pak


def sample() -> Pak:
    return Pak(1, {4: b"four", 2: b"", 9: b"nine!"}, [(5, 2)])


class PakTest(unittest.TestCase):
    def test_round_trip(self):
        data = sample().serialize()
        self.assertEqual(Pak.parse(data), Pak(1, {2: b"", 4: b"four", 9: b"nine!"}, [(5, 2)]))
        self.assertEqual(Pak.parse(data).serialize(), data)

    def test_replace_keeps_aliases(self):
        pak = Pak.parse(sample().serialize())
        pak.resources[4] = b"a much longer value"
        again = Pak.parse(pak.serialize())
        self.assertEqual(again.resources, {2: b"", 4: b"a much longer value", 9: b"nine!"})
        self.assertEqual(again.aliases, [(5, 2)])

    def test_rejects_bad_files(self):
        data = sample().serialize()
        with self.assertRaisesRegex(ValueError, "第 4 版"):
            Pak.parse(b"\x04" + data[1:])
        with self.assertRaisesRegex(ValueError, "结束位置"):
            Pak.parse(data + b"x")
        with self.assertRaisesRegex(ValueError, "太短"):
            Pak.parse(b"\x05")


ALL = (*shell.REQUIRED, *shell.LINUX_REQUIRED)


class ShellTest(unittest.TestCase):
    def setUp(self):
        self.dir = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.theme = self.dir / "theme"
        for name in (*ALL, *shell.MAC_BUNDLE):
            path = self.theme / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(f"new {name}".encode())
        # 内容相同的两张新图片可以共用同一张旧图片。
        same = self.theme / "chromium/product_logo_16.png"
        same.write_bytes((self.theme / "default_100_percent/chromium/product_logo_16.png").read_bytes())
        self.known = {name: {f"old {name}".encode()} for name in ALL}
        self.known["chromium/product_logo_16.png"] = {b"old default_100_percent/chromium/product_logo_16.png"}

    def core(self, platform):
        root = self.dir / platform
        paks = root / ("Bottreas.app/Contents/Frameworks/F.framework/Resources"
                       if platform == "macos-arm64" else "bottreas-kernel")
        paks.mkdir(parents=True)
        resources = {i: f"old {name}".encode() for i, name in enumerate(ALL, 10)}
        resources[1] = b"something else"
        (paks / "resources.pak").write_bytes(Pak(1, resources, [(3, 0)]).serialize())
        (paks / "locales").mkdir()
        (paks / "locales/zh-CN.pak").write_bytes(b"not parsed")
        if platform == "macos-arm64":
            (root / "Bottreas.app/Contents/Resources").mkdir()
            for name in shell.MAC_BUNDLE:
                (root / "Bottreas.app/Contents/Resources" / Path(name).name).write_bytes(b"old")
        return root, paks / "resources.pak"

    def test_linux(self):
        root, pak = self.core("linux-x64")
        changes = shell.apply(root, "linux-x64", self.theme, self.known)
        # 两张新图片共用一张旧图片，核心里只有 len(REQUIRED) - 1 张对得上。
        self.assertEqual(changes, [f"bottreas-kernel/resources.pak：换了 {len(ALL) - 1} 张图片"])
        resources = Pak.parse(pak.read_bytes()).resources
        self.assertEqual(resources[1], b"something else")
        self.assertEqual(resources[10], b"new default_100_percent/chromium/product_logo_16.png")
        # 已经换过的核心再套一次，不改动，也不报错。
        self.assertIn("换了 0 张图片", shell.apply(root, "linux-x64", self.theme, self.known)[0])

    def test_macos_bundle(self):
        root, _ = self.core("macos-arm64")
        changes = shell.apply(root, "macos-arm64", self.theme, self.known)
        self.assertEqual(changes[-1], "Bottreas.app/Contents/Resources/Assets.car：已替换")
        self.assertEqual((root / "Bottreas.app/Contents/Resources/app.icns").read_bytes(),
                         b"new chromium/mac/app.icns")

    def test_windows_warns_about_exe_icon(self):
        root, _ = self.core("windows-x64")
        self.assertIn("chrome.exe", shell.apply(root, "windows-x64", self.theme, self.known)[-1])

    def test_unknown_core(self):
        root, _ = self.core("linux-x64")
        self.known["chromium/product_logo_24.png"] = {b"another"}
        with self.assertRaisesRegex(ValueError, "product_logo_24"):
            shell.apply(root, "linux-x64", self.theme, self.known)

    def test_conflicting_history(self):
        root, _ = self.core("linux-x64")
        self.known["chromium/product_logo_24.png"].add(b"old chromium/product_logo_64.png")
        with self.assertRaisesRegex(ValueError, "无法判断"):
            shell.apply(root, "linux-x64", self.theme, self.known)


if __name__ == "__main__":
    unittest.main()
