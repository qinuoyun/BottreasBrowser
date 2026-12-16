import base64
import tempfile
import unittest
import urllib.error
from pathlib import Path

from bottreas_kernel import KERNEL_DIR, patches, source
from bottreas_kernel.version import Version

HEAD = "标题: 改一行\n目的: 测试\n影响文件:\n  {files}\n验证: 未编译\n\n"
DIFF = """diff --git a/{file} b/{file}
--- a/{file}
+++ b/{file}
@@ -1 +1 @@
-{old}
+{new}
"""
NEW = """diff --git a/new.txt b/new.txt
new file mode 100644
--- /dev/null
+++ b/new.txt
@@ -0,0 +1 @@
+one
"""


class PatchesTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.dir = Path(tmp.name) / "patches"
        self.src = Path(tmp.name) / "src"
        self.dir.mkdir()
        self.src.mkdir()
        (self.src / "a.txt").write_text("one\n", newline="\n")

    def write(self, name, old="one", new="two", file="a.txt", head=None):
        text = (head or HEAD.format(files=file)) + DIFF.format(file=file, old=old, new=new)
        # 仓库里的补丁固定用 LF，Windows 上也不能写成 CRLF。
        (self.dir / name).write_text(text, "utf-8", newline="\n")

    def test_applies_in_order_and_only_once(self):
        self.write("0001-a.patch")
        self.write("0002-b.patch", "two", "three")
        loaded = patches.load(self.dir)
        self.assertEqual(len(patches.apply(self.src, loaded)), 2)
        self.assertEqual((self.src / "a.txt").read_text(), "three\n")
        self.assertEqual(patches.apply(self.src, loaded), [])

    def test_failure_leaves_source_alone_and_can_continue(self):
        self.write("0001-a.patch")
        self.write("0002-b.patch", "wrong", "three")
        with self.assertRaisesRegex(ValueError, "0002-b.patch 无法应用"):
            patches.apply(self.src, patches.load(self.dir))
        self.assertEqual((self.src / "a.txt").read_text(), "two\n")
        self.write("0002-b.patch", "two", "three")
        self.assertEqual(len(patches.apply(self.src, patches.load(self.dir))), 1)
        self.assertEqual((self.src / "a.txt").read_text(), "three\n")

    def test_changed_after_apply(self):
        self.write("0001-a.patch")
        patches.apply(self.src, patches.load(self.dir))
        self.write("0001-a.patch", new="other")
        with self.assertRaisesRegex(ValueError, "改过"):
            patches.apply(self.src, patches.load(self.dir))

    def test_applies_inside_another_repository(self):
        # git apply 在外层仓库里会跳过补丁却返回成功。
        (self.src.parent / ".git").mkdir()
        self.write("0001-a.patch")
        patches.apply(self.src, patches.load(self.dir))
        self.assertEqual((self.src / "a.txt").read_text(), "two\n")

    def test_rejects_bad_sets(self):
        with self.assertRaises(ValueError):
            patches.load(self.dir)
        self.write("0002-b.patch")
        with self.assertRaisesRegex(ValueError, "连续"):
            patches.load(self.dir)

    def test_rejects_bad_headers(self):
        self.write("0001-a.patch", head="标题: x\n目的: y\n影响文件: a.txt\n\n")
        with self.assertRaisesRegex(ValueError, "验证"):
            patches.load(self.dir)
        self.write("0001-a.patch", head=HEAD.format(files="b.txt"))
        with self.assertRaisesRegex(ValueError, "不一致"):
            patches.load(self.dir)

    def test_needed_files_skip_created_ones(self):
        (self.dir / "0001-a.patch").write_text(HEAD.format(files="new.txt") + NEW, "utf-8", newline="\n")
        self.write("0002-b.patch", file="new.txt")
        self.write("0003-c.patch")
        self.assertEqual(patches.needed_files(patches.load(self.dir)), ["a.txt"])

    def test_real_patches_are_well_formed(self):
        for patch in patches.load(KERNEL_DIR / "patches"):
            self.assertIn("编译", patch.verified)


class SourceTest(unittest.TestCase):
    version = Version.parse("160.0.8195.20")

    def test_fetch(self):
        seen = []

        def get(url):
            seen.append(url)
            if len(seen) == 1:
                raise TimeoutError
            return base64.b64encode(b"hi\r\n")

        with tempfile.TemporaryDirectory() as tmp:
            source.fetch(self.version, ["x/y.txt"], Path(tmp), get, pause=0)
            self.assertEqual((Path(tmp) / "x/y.txt").read_bytes(), b"hi\r\n")
        self.assertEqual(len(seen), 2)
        self.assertIn("refs/tags/160.0.8195.20/x/y.txt", seen[0])

    def test_missing_file_and_traversal(self):
        def get(url):
            raise urllib.error.HTTPError(url, 404, "", None, None)

        with tempfile.TemporaryDirectory() as tmp:
            with self.assertRaisesRegex(ValueError, "没有这个文件"):
                source.fetch(self.version, ["x"], Path(tmp), get, pause=0)
            with self.assertRaisesRegex(ValueError, "越界"):
                source.fetch(self.version, ["../x"], Path(tmp), get, pause=0)
