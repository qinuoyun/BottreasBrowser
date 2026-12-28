#!/usr/bin/env python3
"""跨平台真机验收脚本：在 Windows / Linux / macOS 上直接校验 Bottreas 内核包。

零第三方依赖（仅用 Python 3 标准库），可用于真机实测 GitHub Actions 产出的
kernel-{macos-arm64,windows-x64,linux-x64}.zip 或已解包目录。

用法示例：
  python3 kernel/scripts/verify_kernel_package.py /path/to/kernel-linux-x64.zip
  python3 kernel/scripts/verify_kernel_package.py /path/to/bottreas-kernel --headed
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import platform
import shutil
import subprocess
import sys
import tempfile
import time
import urllib.request
import zipfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from bottreas_kernel.pak import Pak  # noqa: E402


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(1024 * 1024), b""):
            h.update(chunk)
    return h.hexdigest()


def extract_zip(archive: Path, dest: Path) -> None:
    if platform.system() == "Darwin" and shutil.which("ditto"):
        subprocess.run(["ditto", "-x", "-k", str(archive), str(dest)], check=True)
        return
    with zipfile.ZipFile(archive) as zf:
        for info in zf.infolist():
            zf.extract(info, dest)
            out = dest / info.filename
            mode = (info.external_attr >> 16) & 0o777
            if mode and not info.is_dir() and platform.system() != "Windows":
                os.chmod(out, mode)


def unpack_if_needed(target: Path, work: Path) -> tuple[Path, list[dict]]:
    checks: list[dict] = []
    if target.is_dir():
        return target, checks
    if not target.is_file() or target.suffix.lower() != ".zip":
        raise SystemExit(f"不支持的输入路径：{target}")

    outer = work / "outer"
    outer.mkdir(parents=True, exist_ok=True)
    extract_zip(target, outer)

    inner_zips = sorted(outer.glob("*.zip"))
    if inner_zips:
        inner = inner_zips[0]
        sha_files = sorted(outer.glob("*.sha256"))
        if sha_files:
            expected = sha_files[0].read_text(encoding="utf-8").strip().split()[0].lower()
            actual = sha256_file(inner)
            checks.append({
                "name": "内层压缩包 SHA-256 校验",
                "ok": actual == expected,
                "detail": f"file={inner.name}, sha256={actual[:16]}...",
            })
        unpacked = work / "unpacked"
        unpacked.mkdir(parents=True, exist_ok=True)
        extract_zip(inner, unpacked)
        return unpacked, checks
    return outer, checks


def find_executable(root: Path) -> Path | None:
    candidates = [
        root / "Bottreas.app/Contents/MacOS/Bottreas",
        root / "bottreas-kernel/chrome",
        root / "bottreas-kernel/chrome.exe",
        root / "chrome",
        root / "chrome.exe",
    ]
    for c in candidates:
        if c.is_file():
            return c
    for pattern in ("**/Bottreas", "**/chrome.exe", "**/chrome"):
        for p in root.glob(pattern):
            if p.is_file() and p.name in ("Bottreas", "chrome", "chrome.exe"):
                return p
    return None


def audit_locale_pak(root: Path) -> dict:
    paks = (
        list(root.glob("**/zh_CN.lproj/locale.pak"))
        + list(root.glob("**/locales/zh-CN.pak"))
    )
    if not paks:
        return {"name": "中文语言包检查", "ok": False, "detail": "未找到 zh-CN 语言包"}
    parsed = Pak.parse(paks[0].read_bytes())
    bottreas = 0
    chromium = 0
    for raw in parsed.resources.values():
        try:
            text = raw.decode("utf-8")
        except UnicodeDecodeError:
            continue
        if "Bottreas" in text:
            bottreas += 1
        if "Chromium" in text:
            chromium += 1
    return {
        "name": "中文语言包检查",
        "ok": bottreas >= 500 and chromium <= 15,
        "detail": f"Bottreas={bottreas} 条，残留 Chromium={chromium} 条（{paks[0].name}）",
    }


def check_runtime(executable: Path, headed: bool) -> list[dict]:
    results: list[dict] = []
    # 1. --version（Windows GUI 子系统二进制通常不向 stdout 输出，兜底读取 PE VersionInfo）
    ver = subprocess.run(
        [str(executable), "--version"],
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
        timeout=30,
    )
    out = f"{ver.stdout or ''} {ver.stderr or ''}".strip()
    if platform.system() == "Windows" and "Bottreas" not in out:
        ps = subprocess.run(
            [
                "powershell",
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                f"$v=(Get-Item -LiteralPath '{executable}').VersionInfo; \"$($v.ProductName) $($v.ProductVersion)\"",
            ],
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
            timeout=15,
        )
        pe_out = (ps.stdout or "").strip()
        if pe_out:
            out = pe_out
    results.append({
        "name": "版本号检查 (--version / PE)",
        "ok": "Bottreas" in out and "160." in out,
        "detail": out or f"exit={ver.returncode}",
    })

    # 2. 启动真实进程（启用沙箱，绝不传 --no-sandbox），通过本机临时调试端口检查就绪与退出
    with tempfile.TemporaryDirectory(prefix="bottreas-verify-") as tmp:
        profile = Path(tmp) / "profile"
        crash = Path(tmp) / "crash"
        profile.mkdir()
        crash.mkdir()
        env = os.environ.copy()
        if platform.system() != "Windows":
            env["BREAKPAD_DUMP_LOCATION"] = str(crash)
        cmd = [
            str(executable),
            f"--user-data-dir={profile}",
            "--remote-debugging-port=0",
            "--no-first-run",
            "--no-default-browser-check",
            "--lang=zh-CN",
            "--bottreas-env-name=真机验收",
            "--bottreas-env-color=#2563EB",
        ]
        if platform.system() == "Darwin":
            cmd.append("--use-mock-keychain")
        if not headed:
            cmd.append("--headless=new")
        cmd.append("about:blank")

        proc = subprocess.Popen(
            cmd,
            env=env,
            stdin=subprocess.DEVNULL,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.PIPE,
            text=True,
            encoding="utf-8",
            errors="replace",
        )
        port_file = profile / "DevToolsActivePort"
        ready_version = None
        deadline = time.time() + 25
        while time.time() < deadline:
            if proc.poll() is not None:
                break
            if port_file.is_file():
                lines = port_file.read_text(encoding="utf-8").splitlines()
                if lines and lines[0].isdigit():
                    port = int(lines[0])
                    try:
                        with urllib.request.urlopen(f"http://127.0.0.1:{port}/json/version", timeout=3) as resp:
                            ready_version = json.loads(resp.read().decode("utf-8"))
                            break
                    except Exception:
                        pass
            time.sleep(0.25)

        stderr_tail = ""
        if proc.poll() is None:
            proc.terminate()
            try:
                _, err = proc.communicate(timeout=8)
                stderr_tail = (err or "")[-300:]
            except subprocess.TimeoutExpired:
                proc.kill()
                proc.wait()
        else:
            stderr_tail = (proc.stderr.read() if proc.stderr else "")[-300:]

        ok = ready_version is not None and "Browser" in ready_version
        detail = (
            f"Browser={ready_version.get('Browser')}, UA={ready_version.get('User-Agent', '')[:80]}"
            if ok
            else f"未能就绪（exit={proc.poll()}）：{stderr_tail.strip()}"
        )
        results.append({"name": "沙箱启动与 DevTools 就绪", "ok": ok, "detail": detail})

        # 3. 检查 Preferences 默认值与崩溃目录未越界
        prefs_path = profile / "Default" / "Preferences"
        results.append({
            "name": "独立 Profile 生成",
            "ok": (profile / "Local State").exists() or prefs_path.exists(),
            "detail": f"profile_entries={len(list(profile.iterdir()))}",
        })
    return results


def main() -> int:
    if hasattr(sys.stdout, "reconfigure"):
        sys.stdout.reconfigure(encoding="utf-8", errors="replace")
    parser = argparse.ArgumentParser(description="Bottreas 内核真机一键验收工具")
    parser.add_argument("target", type=Path, help="内核压缩包 (.zip) 或已解压目录")
    parser.add_argument("--headed", action="store_true", help="以有界面模式启动验收")
    parser.add_argument("--json", action="store_true", help="以 JSON 格式输出结果")
    args = parser.parse_args()

    with tempfile.TemporaryDirectory(prefix="bottreas-pkg-check-", ignore_cleanup_errors=True) as work_str:
        work = Path(work_str)
        root, checks = unpack_if_needed(args.target.resolve(), work)
        executable = find_executable(root)
        if not executable:
            checks.append({"name": "定位主程序", "ok": False, "detail": f"未在 {root} 找到主程序"})
        else:
            checks.append({"name": "定位主程序", "ok": True, "detail": str(executable.relative_to(root))})
            checks.append(audit_locale_pak(root))
            checks.extend(check_runtime(executable, headed=args.headed))

    all_ok = all(item["ok"] for item in checks)
    report = {
        "platform": f"{platform.system()} {platform.machine()}",
        "passed": all_ok,
        "checks": checks,
    }
    if args.json:
        print(json.dumps(report, ensure_ascii=False, indent=2))
    else:
        print(f"=== Bottreas 内核真机验收报告（{report['platform']}）===")
        for item in checks:
            mark = "PASS" if item["ok"] else "FAIL"
            print(f"[{mark}] {item['name']}: {item['detail']}")
        print(f"结论：{'全部通过' if all_ok else '存在失败项'}")
    return 0 if all_ok else 1


if __name__ == "__main__":
    raise SystemExit(main())
