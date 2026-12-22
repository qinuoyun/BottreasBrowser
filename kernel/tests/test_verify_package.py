import tempfile
import unittest
from pathlib import Path
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
import verify_kernel_package as vkp  # noqa: E402
from bottreas_kernel.pak import Pak  # noqa: E402


class VerifyKernelPackageTests(unittest.TestCase):
    def test_find_executable_all_platforms(self) -> None:
        for rel in (
            "Bottreas.app/Contents/MacOS/Bottreas",
            "bottreas-kernel/chrome",
            "bottreas-kernel/chrome.exe",
        ):
            with tempfile.TemporaryDirectory() as tmp:
                exe = Path(tmp) / rel
                exe.parent.mkdir(parents=True, exist_ok=True)
                exe.write_bytes(b"bin")
                self.assertEqual(vkp.find_executable(Path(tmp)), exe)

    def test_audit_locale_pak(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            pak_path = root / "bottreas-kernel/locales/zh-CN.pak"
            pak_path.parent.mkdir(parents=True, exist_ok=True)
            resources = {i: f"Bottreas 功能 {i}".encode() for i in range(1, 520)}
            resources[999] = "版权所有 The Chromium Authors".encode()
            pak_path.write_bytes(Pak(encoding=1, resources=resources, aliases=[]).serialize())
            result = vkp.audit_locale_pak(root)
            self.assertTrue(result["ok"], result)


if __name__ == "__main__":
    unittest.main()
