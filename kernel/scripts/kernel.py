#!/usr/bin/env python3
"""Bottreas 内核工具。运行 kernel.py --help 查看全部命令。"""

import argparse
import os
import subprocess
import sys
import tempfile
from datetime import UTC, datetime
from pathlib import Path

from bottreas_kernel import KERNEL_DIR, PLATFORMS, branding, gnargs, patches, shell, source, strings, version
from bottreas_kernel.version import API_PLATFORMS, Version, latest


def current() -> Version:
    return Version.parse((KERNEL_DIR / "VERSION").read_text("utf-8"))


def check_upstream(args: argparse.Namespace) -> None:
    ours = current()
    newest = {platform: latest(platform) for platform in API_PLATFORMS}
    for platform, version in newest.items():
        print(f"{platform}: {version}（当前基线 {ours}）")
    # 两个平台偶尔会错开几天。只在两边都有的版本上升级，基线始终是同一个标签。
    common = min(newest.values())
    _output("current", ours)
    _output("latest", common)
    _output("outdated", str(common > ours).lower())


def render_args(args: argparse.Namespace) -> None:
    text = gnargs.render(
        KERNEL_DIR / "args", args.platform,
        os.environ.get("GOOGLE_API_KEY", ""),
        os.environ.get("GN_ARGS_EXTRA", "").replace(";", "\n"),
    )
    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.output.write_text(text, "utf-8")


def apply_patches(args: argparse.Namespace) -> None:
    for patch in patches.apply(args.src, patches.load(KERNEL_DIR / "patches")):
        print(f"已应用 {patch.path.name}：{patch.title}")


def update_patches(args: argparse.Namespace) -> None:
    changed = patches.update(args.src, patches.load(KERNEL_DIR / "patches"), f"refs/tags/{current()}")
    for name in changed:
        print(f"更新 {name}")
    if not changed:
        print("补丁没有变化")


def verify_patches(args: argparse.Namespace) -> None:
    version = args.version or current()
    loaded = patches.load(KERNEL_DIR / "patches")
    with tempfile.TemporaryDirectory() as tmp:
        source.fetch(version, patches.needed_files(loaded), Path(tmp))
        patches.apply(Path(tmp), loaded)
    print(f"{len(loaded)} 个补丁都能应用到 {version} 的源码")


def rebrand(args: argparse.Namespace) -> None:
    report = strings.rebrand(args.src)
    print(f"改名 {report.messages} 条文字，{len(report.translations)} 种语言的译文")
    print(f"简体中文：{report.translations.get('zh-CN', 0)} 条，"
          f"没有译文的 {report.missing.get('zh-CN', 0)} 条")
    if report.messages and not report.translations.get("zh-CN"):
        raise ValueError("译文一条都没有对上，grit 的 id 算法可能变了")


def apply_branding(args: argparse.Namespace) -> None:
    theme = KERNEL_DIR / "branding" / "theme"
    lacking = branding.missing(theme, args.platform)
    if lacking:
        message = f"还没有 Bottreas 图标，界面会显示 Chromium 的图标：{'、'.join(lacking)}"
        if args.require:
            raise ValueError(message)
        print(f"::warning::{message}")
    for name in branding.overlay(theme, args.src):
        print(f"替换 {name}")


def known_icons(version: Version, theme: Path, upstream: Path, download: bool = True) -> dict[str, set[bytes]]:
    """每个图标路径出现过的全部内容：Chromium 原来的，加上仓库历史里的每一版。"""
    names = sorted(shell.theme_files(theme))
    if download:
        source.fetch(version, [f"{branding.THEME}/{name}" for name in names], upstream)
    known = {name: {(upstream / branding.THEME / name).read_bytes()} for name in names}
    try:
        top = Path(subprocess.run(["git", "-C", str(theme), "rev-parse", "--show-toplevel"],
                                  capture_output=True, text=True, check=True).stdout.strip())
    except (OSError, subprocess.CalledProcessError):
        print("::warning::不在 git 仓库里，只认 Chromium 原来的图标")
        return known
    prefix = theme.resolve().relative_to(top.resolve()).as_posix()
    commits = subprocess.run(["git", "-C", str(top), "rev-list", "HEAD", "--", prefix],
                             capture_output=True, text=True, check=True).stdout.split()
    for commit in commits:
        for name in names:
            shown = subprocess.run(["git", "-C", str(top), "show", f"{commit}:{prefix}/{name}"],
                                   capture_output=True)
            if shown.returncode == 0:
                known[name].add(shown.stdout)
    return known


def apply_shell(args: argparse.Namespace) -> None:
    theme = KERNEL_DIR / "branding" / "theme"
    with tempfile.TemporaryDirectory() as tmp:
        if args.upstream:
            known = known_icons(current(), theme, args.upstream, download=False)
        else:
            known = known_icons(current(), theme, Path(tmp))
    for line in shell.apply(args.root, args.platform, theme, known):
        print(line)


def package_name(args: argparse.Namespace) -> None:
    print(version.package_name(str(current()), args.build, args.platform))


def keygen(args: argparse.Namespace) -> None:
    from cryptography.hazmat.primitives import serialization
    from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey

    from bottreas_kernel import manifest

    if args.output.resolve().is_relative_to(KERNEL_DIR.parent):
        raise ValueError("私钥不能放在仓库目录里")
    key = Ed25519PrivateKey.generate()
    pem = key.private_bytes(
        serialization.Encoding.PEM, serialization.PrivateFormat.PKCS8,
        serialization.NoEncryption(),
    )
    # 已有文件不覆盖：丢了旧私钥，已发布的主控就收不到更新了。
    with os.fdopen(os.open(args.output, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600), "wb") as file:
        file.write(pem)
    public = manifest.public_bytes(key)
    print(f"公钥（内置到主控）：{public.hex()}\nkey_id：{manifest.key_id(public)}")


def manifest_create(args: argparse.Namespace) -> None:
    from bottreas_kernel import manifest

    version = str(args.version or current())
    kernels = [
        manifest.entry(
            args.packages / manifest.package_name(version, args.build, platform),
            version, args.build, platform, args.base_url,
        )
        for platform in args.platform or PLATFORMS
    ]
    when = datetime.now(UTC).strftime("%Y-%m-%dT%H:%M:%SZ")
    keys = [manifest.load_private(path.read_bytes()) for path in args.key]
    envelope = manifest.sign(manifest.create(kernels, args.sequence, when), keys)
    manifest.verify(envelope, [manifest.public_bytes(key) for key in keys])
    args.output.write_bytes(envelope)
    print(f"已写入 {args.output}")


def manifest_verify(args: argparse.Namespace) -> None:
    from bottreas_kernel import manifest

    result = manifest.verify(
        args.manifest.read_bytes(), [bytes.fromhex(key) for key in args.public_key],
        args.min_sequence,
    )
    print(f"签名有效，序号 {result['sequence']}")
    for kernel in result["kernels"]:
        line = f"{kernel['platform']} {kernel['version']}-{kernel['build']}"
        if args.packages:
            manifest.verify_file(kernel, args.packages / kernel["url"].rsplit("/", 1)[1])
            line += "：文件一致"
        print(line)


def _output(name: str, value: object) -> None:
    """GitHub Actions 的步骤输出。"""
    if path := os.environ.get("GITHUB_OUTPUT"):
        with open(path, "a", encoding="utf-8") as file:
            file.write(f"{name}={value}\n")


def parser() -> argparse.ArgumentParser:
    root = argparse.ArgumentParser(description="Bottreas 内核工具")
    commands = root.add_subparsers(required=True, metavar="命令")

    def add(name: str, run, text: str) -> argparse.ArgumentParser:
        command = commands.add_parser(name, help=text, description=text)
        command.set_defaults(run=run)
        return command

    add("check-upstream", check_upstream, "比较基线与最新的 Extended Stable")
    command = add("render-args", render_args, "生成 args.gn")
    command.add_argument("--platform", choices=PLATFORMS, required=True)
    command.add_argument("--output", type=Path, required=True)
    command = add("apply-patches", apply_patches, "对源码应用全部补丁")
    command.add_argument("src", type=Path)
    command = add("update-patches", update_patches, "把打过旧补丁的编译树更新到现在的补丁")
    command.add_argument("src", type=Path)
    command = add("verify-patches", verify_patches, "下载涉及的源文件，检查补丁能否应用")
    command.add_argument("--version", type=Version.parse)
    command = add("rebrand-strings", rebrand, "改界面文字里的产品名")
    command.add_argument("src", type=Path)
    command = add("apply-branding", apply_branding, "替换图标")
    command.add_argument("src", type=Path)
    command.add_argument("--platform", choices=PLATFORMS, required=True)
    command.add_argument("--require", action="store_true", help="缺图标时失败，用于正式发布")
    command = add("apply-shell", apply_shell, "把图标等外壳套到编译好的内核上，不用重新编译")
    command.add_argument("root", type=Path, help="解开的 unsigned.tar.gz 所在目录")
    command.add_argument("--upstream", type=Path, help="已下载的 Chromium 原图标（源码根目录的布局），不再下载")
    command.add_argument("--platform", choices=PLATFORMS, required=True)
    command = add("package-name", package_name, "内核包的文件名")
    command.add_argument("--platform", choices=PLATFORMS, required=True)
    command.add_argument("--build", type=int, required=True)
    command = add("keygen", keygen, "生成清单签名密钥，私钥必须存到仓库外")
    command.add_argument("output", type=Path)
    command = add("manifest-create", manifest_create, "生成并签名清单")
    command.add_argument("--packages", type=Path, required=True, help="内核包所在目录")
    command.add_argument("--version", type=Version.parse)
    command.add_argument("--build", type=int, required=True)
    command.add_argument("--platform", choices=PLATFORMS, action="append")
    command.add_argument("--base-url", required=True)
    command.add_argument("--sequence", type=int, required=True)
    command.add_argument("--key", type=Path, action="append", required=True)
    command.add_argument("--output", type=Path, required=True)
    command = add("manifest-verify", manifest_verify, "校验清单")
    command.add_argument("manifest", type=Path)
    command.add_argument("--public-key", action="append", required=True, help="十六进制公钥")
    command.add_argument("--min-sequence", type=int, default=1)
    command.add_argument("--packages", type=Path, help="同时核对这个目录里的内核包")
    return root


if __name__ == "__main__":
    # Windows 上重定向输出时默认不是 UTF-8。
    for stream in (sys.stdout, sys.stderr):
        stream.reconfigure(encoding="utf-8")
    arguments = parser().parse_args()
    try:
        arguments.run(arguments)
    except (ValueError, OSError) as error:
        sys.exit(f"错误：{error}")
