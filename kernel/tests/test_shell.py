"""用假的 ninja、signtool 和编译树测试 shell 脚本，不需要 Chromium 源码。"""

import hashlib
import os
import plistlib
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile
import time
import unittest
import zipfile
from pathlib import Path

from bottreas_kernel import KERNEL_DIR

SCRIPTS = KERNEL_DIR / "scripts"
VERSION = (KERNEL_DIR / "VERSION").read_text().strip()


@unittest.skipIf(os.name == "nt", "由原生 Python 启动时拿不到 Git Bash 的路径环境")
class ShellTest(unittest.TestCase):
    def setUp(self):
        self.dir = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        self.work = self.dir / "含 空格" / "work"
        self.out = self.work / "src/out/Release"
        self.out.mkdir(parents=True)
        (self.dir / "temp").mkdir()
        self.output = self.dir / "output"

    def run_script(self, script, *args, cwd=None, **env):
        self.output.write_text("")
        # macOS 上用系统自带的 bash 3.2，与托管机一致。
        return subprocess.run(
            ["/bin/bash", SCRIPTS / script, *map(str, args)], capture_output=True, text=True,
            timeout=60, cwd=cwd, env=os.environ | {
                "PLATFORM": "macos-arm64", "BOTTREAS_WORK": str(self.work),
                "RUNNER_TEMP": str(self.dir / "temp"), "GITHUB_OUTPUT": str(self.output),
                "GITHUB_STEP_SUMMARY": str(self.dir / "summary"),
                "MACOS_IDENTITY": "", "SIGNTOOL_ARGS": "",
            } | env)


class BuildTest(ShellTest):
    def ninja(self, body):
        path = self.work / "src/third_party/ninja/ninja"
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(f"#!/bin/bash\n{body}\n")
        path.chmod(0o755)

    def build(self, seconds):
        # 让截止时间落在 seconds 秒之后。
        return self.run_script("build.sh", "build", BUILD_UNTIL_MINUTE="0", MIN_BUDGET_SECONDS="1",
                               JOB_START=str(int(time.time()) + seconds))

    def test_finished(self):
        self.ninja(f'echo "$PWD $*" > "{self.dir}/args"')
        result = self.build(30)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.output.read_text(), "status=finished\n")
        args = (self.dir / "args").read_text()
        self.assertTrue(args.startswith(f"{self.work}/src -C out/Release -j "), args)
        self.assertTrue(args.endswith(" chrome chrome/installer/mac\n"), args)

    def test_stopped_when_time_is_up(self):
        # 停的必须是 ninja 自己，不能只停掉外层 shell。
        self.ninja(f'trap \'echo stopped > "{self.dir}/trap"; exit 130\' TERM\n'
                   "for i in $(seq 200); do sleep 0.1; done")
        started = time.monotonic()
        result = self.build(3)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.output.read_text(), "status=running\n")
        self.assertTrue((self.dir / "trap").exists())
        self.assertLess(time.monotonic() - started, 15)

    def test_failure(self):
        self.ninja('echo "foo.cc:1: error: bad"; exit 3')
        result = self.build(30)
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(self.output.read_text(), "")
        self.assertIn("foo.cc:1: error: bad", (self.dir / "summary").read_text())

    def test_no_time_left(self):
        self.ninja("exit 1")
        self.assertEqual(self.build(-10).returncode, 0)
        self.assertEqual(self.output.read_text(), "status=running\n")

    def test_prepare_only_runs_on_github_hosted(self):
        # 换掉会删东西的命令：就算检查失效，测试也不能动到本机。
        stubs = self.dir / "stubs"
        stubs.mkdir()
        for name in ("rm", "sudo", "xcrun", "xcode-select", "xcodebuild", "mdutil"):
            (stubs / name).write_text(f'#!/bin/bash\necho {name} >> "{self.dir}/called"\n')
            (stubs / name).chmod(0o755)
        path = f"{stubs}{os.pathsep}{os.environ['PATH']}"
        for actions, environment in (("", ""), ("true", ""), ("true", "self-hosted")):
            with self.subTest(actions=actions, environment=environment):
                result = self.run_script("build.sh", "prepare", PATH=path,
                                         GITHUB_ACTIONS=actions, RUNNER_ENVIRONMENT=environment)
                self.assertNotEqual(result.returncode, 0)
                self.assertIn("托管机", result.stderr + result.stdout)
                self.assertFalse((self.dir / "called").exists())

    @unittest.skipUnless(shutil.which("zstd"), "需要 zstd")
    def test_save_and_restore(self):
        (self.out / "a.o").write_bytes(os.urandom(5000))
        (self.out / "tool").write_text("x")
        (self.out / "tool").chmod(0o755)
        (self.out / "link").symlink_to("a.o")
        os.utime(self.out / "a.o", (1_700_000_000, 1_700_000_000))
        content = (self.out / "a.o").read_bytes()
        result = self.run_script("build.sh", "save")
        self.assertEqual(result.returncode, 0, result.stderr)
        shutil.rmtree(self.work, ignore_errors=True)

        result = self.run_script("build.sh", "restore")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual((self.out / "a.o").read_bytes(), content)
        # ninja 靠修改时间判断要不要重编。
        self.assertEqual((self.out / "a.o").stat().st_mtime, 1_700_000_000)
        self.assertEqual((self.out / "tool").stat().st_mode & 0o777, 0o755)
        self.assertEqual(os.readlink(self.out / "link"), "a.o")

    @unittest.skipUnless(shutil.which("zstd"), "需要 zstd")
    def test_restore_rejects_a_damaged_tree(self):
        self.run_script("build.sh", "save")
        part = next((self.dir / "temp/kernel-state").glob("*.part-*"))
        part.write_bytes(part.read_bytes()[:-1] + b"!")
        self.assertNotEqual(self.run_script("build.sh", "restore").returncode, 0)

    @unittest.skipUnless(shutil.which("zstd"), "需要 zstd")
    def test_check_state(self):
        state, output = self.dir / "temp/kernel-state", self.dir / "output"

        def check():
            output.write_text("")
            result = self.run_script("build.sh", "check-state", GITHUB_OUTPUT=str(output))
            self.assertEqual(result.returncode, 0, result.stderr)
            return output.read_text().strip()

        self.run_script("build.sh", "save")
        self.assertEqual(check(), "state=complete")
        self.assertTrue(state.exists())
        next(state.glob("*.part-*")).unlink()
        self.assertEqual(check(), "state=incomplete")
        self.assertFalse(state.exists())
        # 下载步骤什么都没有写出来。
        self.assertEqual(check(), "state=incomplete")


class StyleTest(unittest.TestCase):
    def test_variables_before_chinese_text_have_braces(self):
        # bash 3.2 会把紧跟着的中文字节当成变量名的一部分。
        for path in SCRIPTS.glob("*.sh"):
            for number, line in enumerate(path.read_text("utf-8").splitlines(), 1):
                self.assertIsNone(re.search(r"\$[A-Za-z_][A-Za-z0-9_]*[^\x00-\x7f]", line),
                                  f"{path.name}:{number}")


def pack(root, output):
    with tarfile.open(output, "w:gz") as archive:
        archive.add(root, ".")


class SignTest(ShellTest):
    def check_hash(self, package):
        digest = hashlib.sha256(package.read_bytes()).hexdigest()
        self.assertEqual(Path(f"{package}.sha256").read_text().split()[0], digest)

    @unittest.skipUnless(sys.platform == "darwin", "需要 codesign")
    def test_macos_without_identity(self):
        app = self.dir / "in/Bottreas.app/Contents"
        (app / "MacOS").mkdir(parents=True)
        shutil.copy("/usr/bin/true", app / "MacOS/Bottreas")
        (app / "Info.plist").write_bytes(plistlib.dumps({
            "CFBundleExecutable": "Bottreas", "CFBundleIdentifier": "com.bottreas.browser.kernel",
            "CFBundleShortVersionString": VERSION, "CFBundlePackageType": "APPL"}))
        pack(self.dir / "in", self.dir / "unsigned.tar.gz")
        result = self.run_script("sign-macos.sh", self.dir / "unsigned.tar.gz", self.dir / "dist", 1)
        self.assertEqual(result.returncode, 0, result.stderr)
        package = self.dir / f"dist/bottreas-kernel-{VERSION}-1-macos-arm64-unsigned.zip"
        self.check_hash(package)
        subprocess.run(["ditto", "-x", "-k", package, self.dir / "x"], check=True)
        subprocess.run(["codesign", "--verify", "--strict", self.dir / "x/Bottreas.app"], check=True)

    def windows_input(self):
        root = self.dir / "in/bottreas-kernel"
        (root / VERSION).mkdir(parents=True)
        (root / "chrome.exe").write_text("exe")
        (root / VERSION / "chrome.dll").write_text("dll")
        (root / VERSION / "d3dcompiler_47.dll").write_text("SIGNED")
        pack(self.dir / "in", self.dir / "unsigned.tar.gz")

    def test_windows(self):
        self.windows_input()
        tool = self.dir / "signtool"
        tool.write_text(
            '#!/bin/bash\nif [[ $1 == verify ]]; then grep -q SIGNED "${@: -1}"; exit; fi\n'
            f'printf "%s\\n" "$@" > "{self.dir}/sign-args"\n'
            'for f in "$@"; do if [[ -f $f ]]; then echo SIGNED >> "$f"; fi; done\n')
        tool.chmod(0o755)
        result = self.run_script("sign-windows.sh", self.dir / "unsigned.tar.gz", self.dir / "dist", 1,
                                 SIGNTOOL=str(tool), SIGNTOOL_ARGS="/sha1\nAB CD\n")
        self.assertEqual(result.returncode, 0, result.stderr)
        package = self.dir / f"dist/bottreas-kernel-{VERSION}-1-windows-x64.zip"
        self.check_hash(package)
        with zipfile.ZipFile(package) as archive:
            self.assertIn(b"SIGNED", archive.read("bottreas-kernel/chrome.exe"))
            self.assertEqual(archive.read(f"bottreas-kernel/{VERSION}/d3dcompiler_47.dll"), b"SIGNED")
        self.assertEqual((self.dir / "sign-args").read_text().splitlines()[-4:],
                         ["/sha1", "AB CD", f"{VERSION}/chrome.dll", "chrome.exe"])

    def test_windows_without_certificate(self):
        self.windows_input()
        result = self.run_script("sign-windows.sh", self.dir / "unsigned.tar.gz", self.dir / "dist", 1)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.check_hash(self.dir / f"dist/bottreas-kernel-{VERSION}-1-windows-x64-unsigned.zip")

    def test_linux(self):
        # 用假的 chrome 走一遍取出产物和打包。
        files = ["chrome.stripped", "chrome_crashpad_handler.stripped", "libvulkan.so.1.stripped",
                 "resources.pak", "chrome_100_percent.pak", "chrome_200_percent.pak", "icudtl.dat",
                 "MEIPreload/manifest.json", "MEIPreload/preloaded_data.pb", "locales/zh-CN.pak",
                 "v8_context_snapshot.bin", "chrome_sandbox.stripped"]
        for name in files:
            (self.out / name).parent.mkdir(exist_ok=True)
            (self.out / name).write_text(f"#!/bin/bash\necho Bottreas {VERSION} unknown\n")
        result = self.run_script("build.sh", "package", PLATFORM="linux-x64")
        self.assertEqual(result.returncode, 0, result.stderr)
        unsigned = self.dir / "temp/kernel-unsigned/unsigned.tar.gz"
        for release, suffix in (("false", "-unsigned"), ("true", "")):
            with self.subTest(release=release):
                result = self.run_script("package-linux.sh", unsigned, self.dir / "dist", 1, RELEASE=release)
                self.assertEqual(result.returncode, 0, result.stderr)
                package = self.dir / f"dist/bottreas-kernel-{VERSION}-1-linux-x64{suffix}.zip"
                self.check_hash(package)
        with zipfile.ZipFile(package) as archive:
            modes = {info.filename: info.external_attr >> 16 & 0o777
                     for info in archive.infolist() if not info.is_dir()}
        self.assertEqual(modes["bottreas-kernel/chrome"], 0o755)
        self.assertEqual(modes["bottreas-kernel/chrome_crashpad_handler"], 0o755)
        self.assertEqual(modes["bottreas-kernel/libvulkan.so.1"], 0o644)
        self.assertIn("bottreas-kernel/locales/zh-CN.pak", modes)
        self.assertIn("bottreas-kernel/v8_context_snapshot.bin", modes)
        self.assertNotIn("bottreas-kernel/chrome_sandbox", modes)

        (self.out / "icudtl.dat").unlink()
        self.assertNotEqual(self.run_script("build.sh", "package", PLATFORM="linux-x64").returncode, 0)

    def test_package_with_a_drive_letter_in_the_path(self):
        # Windows 上的 RUNNER_TEMP 是 D:\\a\\_temp，GNU tar 会把 D 当成远程主机。
        (self.dir / "bin").mkdir()
        # macOS 的 tar 没有这条规则，用假的 tar 照着 GNU tar 拒绝。
        (self.dir / "bin/tar").write_text(
            '#!/bin/bash\nfor a in "$@"; do if [[ ${a%%/*} == *:* ]]; then echo "Cannot connect to ${a%%:*}" >&2; exit 2; fi; done\n'
            f'exec "{shutil.which("tar")}" "$@"\n')
        for name in ("Bottreas.app", "Bottreas Packaging"):
            (self.out / name).mkdir()
            (self.out / name / "x").write_text("x")
        (self.dir / "bin/ditto").write_text('#!/bin/bash\ncp -R "$1" "$2"\n')
        for tool in ("tar", "ditto"):
            (self.dir / "bin" / tool).chmod(0o755)
        result = self.run_script("build.sh", "package", cwd=self.dir, RUNNER_TEMP="D:temp",
                                 PATH=f"{self.dir}/bin:{os.environ['PATH']}")
        self.assertEqual(result.returncode, 0, result.stderr)
        with tarfile.open(self.dir / "D:temp/kernel-unsigned/unsigned.tar.gz") as archive:
            self.assertIn("./Bottreas.app/x", archive.getnames())

    def test_assemble(self):
        # 核心用仓库里现在的图标编译：认得出来，不用改；Chromium 原图标在另一个目录。
        from bottreas_kernel import shell
        from bottreas_kernel.pak import Pak
        theme = KERNEL_DIR / "branding/theme"
        upstream = self.dir / "upstream/chrome/app/theme"
        for name in shell.theme_files(theme):
            (upstream / name).parent.mkdir(parents=True, exist_ok=True)
            (upstream / name).write_bytes(b"chromium " + name.encode())
        core = self.dir / "core/bottreas-kernel"
        core.mkdir(parents=True)
        resources = {i: b"chromium " + name.encode() for i, name in enumerate((*shell.REQUIRED, *shell.LINUX_REQUIRED), 10)}
        (core / "resources.pak").write_bytes(Pak(1, resources).serialize())
        (core / "chrome").write_text(f"#!/bin/bash\necho Bottreas {VERSION}\n")
        (core / "chrome").chmod(0o755)
        pack(self.dir / "core", self.dir / "unsigned.tar.gz")
        with zipfile.ZipFile(self.dir / "kernel-unsigned-linux-x64.zip", "w") as artifact:
            artifact.write(self.dir / "unsigned.tar.gz", "unsigned.tar.gz")
        result = self.run_script("assemble.sh", self.dir / "kernel-unsigned-linux-x64.zip", "linux-x64",
                                 self.dir / "dist", 3, UPSTREAM_ICONS=str(self.dir / "upstream"))
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn(f"换了 {len(shell.REQUIRED) + len(shell.LINUX_REQUIRED)} 张图片", result.stdout)
        package = self.dir / f"dist/bottreas-kernel-{VERSION}-3-linux-x64-unsigned.zip"
        self.check_hash(package)
        with zipfile.ZipFile(package) as archive:
            pak = Pak.parse(archive.read("bottreas-kernel/resources.pak"))
        self.assertEqual(pak.resources[10], (theme / shell.REQUIRED[0]).read_bytes())

    def test_linux_rejects_wrong_version(self):
        root = self.dir / "in/bottreas-kernel"
        root.mkdir(parents=True)
        (root / "chrome").write_text("#!/bin/bash\necho Bottreas 1.2.3.4\n")
        (root / "chrome").chmod(0o755)
        pack(self.dir / "in", self.dir / "unsigned.tar.gz")
        result = self.run_script("package-linux.sh", self.dir / "unsigned.tar.gz", self.dir / "dist", 1)
        self.assertNotEqual(result.returncode, 0)
        self.assertFalse((self.dir / "dist").exists())

    def test_required_signing(self):
        self.windows_input()
        result = self.run_script("sign-windows.sh", self.dir / "unsigned.tar.gz", self.dir / "dist", 1,
                                 REQUIRE_SIGNING="true")
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(list((self.dir / "dist").iterdir()), [])


if __name__ == "__main__":
    unittest.main()
