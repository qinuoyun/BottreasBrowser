import base64
import json
import os
import subprocess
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

    def resumable(self):
        """一棵打过旧补丁的源码，a.txt 和 b.txt 各由一个补丁修改。"""
        def git(*args):
            subprocess.run(["git", "-c", "user.name=t", "-c", "user.email=t@example.com",
                            "-c", "core.autocrlf=false", *args], cwd=self.src, check=True, capture_output=True)
        (self.src / "b.txt").write_text("one\n", newline="\n")
        (self.src / "c.txt").write_text("one\n", newline="\n")
        git("init", "--quiet")
        git("add", ".")
        git("commit", "--quiet", "-m", "x")
        git("tag", "v1")
        self.write("0001-a.patch")
        self.write("0002-b.patch", file="b.txt")
        patches.apply(self.src, patches.load(self.dir))
        for name in "abc":
            os.utime(self.src / f"{name}.txt", (1_700_000_000, 1_700_000_000))

    def test_update_rewrites_only_changed_files(self):
        self.resumable()
        # 早期的编译树没有记录文件名。
        state = self.src / patches.STATE
        state.write_text(json.dumps([record[:2] for record in json.loads(state.read_text())]))
        self.write("0001-a.patch", head=HEAD.format(files="a.txt").replace("目的: ", "目的: 改了说明 "))
        self.write("0002-b.patch", new="other", file="b.txt")
        self.write("0003-c.patch", file="c.txt")
        (self.dir / "0004-d.patch").write_text(HEAD.format(files="new.txt") + NEW, "utf-8", newline="\n")
        loaded = patches.load(self.dir)
        self.assertEqual(patches.update(self.src, loaded, "v1"), ["b.txt", "c.txt", "new.txt"])
        self.assertEqual((self.src / "a.txt").stat().st_mtime, 1_700_000_000)
        self.assertEqual((self.src / "b.txt").read_text(), "other\n")
        self.assertEqual((self.src / "c.txt").read_text(), "two\n")
        self.assertGreater((self.src / "c.txt").stat().st_mtime, 1_700_000_000)
        self.assertEqual(patches.update(self.src, loaded, "v1"), [])
        self.assertEqual(patches.apply(self.src, loaded), [])

    def test_update_refuses_what_it_cannot_do(self):
        self.resumable()
        with self.assertRaisesRegex(ValueError, "取不到 v2"):
            patches.update(self.src, patches.load(self.dir), "v2")
        (self.dir / "0002-b.patch").unlink()
        with self.assertRaisesRegex(ValueError, "b.txt"):
            patches.update(self.src, patches.load(self.dir), "v1")
        self.assertEqual((self.src / "b.txt").read_text(), "two\n")
        (self.src / patches.STATE).unlink()
        with self.assertRaisesRegex(ValueError, "没有打过补丁"):
            patches.update(self.src, patches.load(self.dir), "v1")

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
