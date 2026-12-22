"""用 kernel/branding/theme 里的图标替换 chrome/app/theme 下相同路径的文件。

图标是二进制文件，不适合做成补丁。
"""

import shutil
from pathlib import Path

THEME = "chrome/app/theme"
# 缺了这些，用户就会看到 Chromium 的图标。
REQUIRED = {
    "macos-arm64": ("chromium/mac/app.icns", "chromium/mac/Assets.car"),
    "windows-x64": (
        "chromium/win/chromium.ico",
        "chromium/win/tiles/Logo.png",
        "chromium/win/tiles/SmallLogo.png",
    ),
    "linux-x64": (
        *(f"chromium/linux/product_logo_{size}.png" for size in (24, 48, 64, 128, 256)),
        "default_100_percent/chromium/linux/product_logo_16.png",
    ),
}
COMMON = (
    "chromium/product_logo.svg",
    *(f"chromium/product_logo_{size}.png" for size in (16, 24, 48, 64, 128, 256)),
    *(
        f"default_{scale}_percent/chromium/product_logo_{name}.png"
        for scale in (100, 200)
        for name in ("16", "32", "name_22", "name_22_white")
    ),
)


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
