"""用 kernel/branding/theme 里的图标替换 chrome/app/theme/chromium 下的同名文件。

图标是二进制文件，不适合做成补丁。
"""

import shutil
from pathlib import Path

THEME = "chrome/app/theme/chromium"
# 缺了这些，用户就会看到 Chromium 的图标。
REQUIRED = {
    "macos-arm64": ("mac/app.icns", "mac/Assets.car"),
    "windows-x64": ("win/chromium.ico",),
}
COMMON = ("product_logo_16.png", "product_logo_48.png", "product_logo_128.png")


def missing(theme: Path, platform: str) -> list[str]:
    return [name for name in (*REQUIRED[platform], *COMMON) if not (theme / name).is_file()]


def overlay(theme: Path, src: Path) -> list[str]:
    """只允许替换已有文件：多出来的文件不会被编译，多半是放错了位置。"""
    files = sorted(
        path.relative_to(theme).as_posix()
        for path in theme.rglob("*") if path.is_file() and not path.name.startswith(".")
    )
    unknown = [name for name in files if not (src / THEME / name).is_file()]
    if unknown:
        raise ValueError(f"源码里没有对应的图标文件：{unknown}")
    for name in files:
        shutil.copyfile(theme / name, src / THEME / name)
    return files
