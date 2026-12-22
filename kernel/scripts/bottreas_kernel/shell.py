"""把外壳（图标等不需要重新编译的部分）套到编译好的内核上。

编译出的核心可能带着 Chromium 原来的图标，也可能带着仓库里某一版 Bottreas 图标。
.pak 里的图片按内容认：凡是和这些已知图片中某一张完全相同的资源，换成 theme/ 里同一路径的新文件。
"""

import hashlib
import shutil
from pathlib import Path

from bottreas_kernel.pak import Pak

PAKS = ("chrome_100_percent.pak", "chrome_200_percent.pak", "resources.pak")
# 每个平台的界面都会用到这些图片，没换到说明核心和已知图片对不上。
REQUIRED = (
    *(f"default_{scale}_percent/chromium/product_logo_{name}.png"
      for scale in (100, 200) for name in ("16", "32", "name_22", "name_22_white")),
    *(f"chromium/product_logo_{size}.png" for size in (16, 24, 64, 128, 256)),
)
# Linux 的 16 像素图标用 linux/ 下的文件，200% 资源包里不用通用的那张。
LINUX_REQUIRED = ("default_100_percent/chromium/linux/product_logo_16.png",)
LINUX_UNUSED = ("default_200_percent/chromium/product_logo_16.png",)
MAC_BUNDLE = ("chromium/mac/app.icns", "chromium/mac/Assets.car")


def digest(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def theme_files(theme: Path) -> dict[str, bytes]:
    return {
        path.relative_to(theme).as_posix(): path.read_bytes()
        for path in sorted(theme.rglob("*.png")) if path.is_file()
    }


def replacements(theme: dict[str, bytes], known: dict[str, set[bytes]]) -> dict[str, tuple[set[str], bytes]]:
    """已知图片的摘要 → (用过这张图片的路径, 新图片)。known 是 路径 → 这个路径出现过的全部内容。"""
    found: dict[str, tuple[set[str], bytes]] = {}
    for path, new in theme.items():
        for old in known.get(path, set()) | {new}:
            paths, current = found.setdefault(digest(old), (set(), new))
            if current != new:
                raise ValueError(f"{sorted(paths)} 和 {path} 曾有相同的图片，现在却不同，无法判断换成哪一张")
            paths.add(path)
    return found


def apply(root: Path, platform: str, theme: Path, known: dict[str, set[bytes]]) -> list[str]:
    """返回改动的说明，逐行给人看。"""
    table = replacements(theme_files(theme), known)
    changes, used = [], set()
    paks = sorted(path for name in PAKS for path in root.rglob(name) if "locales" not in path.parts)
    if not paks:
        raise ValueError(f"{root} 里没有找到 {', '.join(PAKS)}")
    for pak_path in paks:
        pak = Pak.parse(pak_path.read_bytes())
        count = 0
        for number, data in pak.resources.items():
            hit = table.get(digest(data))
            if hit is None:
                continue
            used |= hit[0]
            if data != hit[1]:
                pak.resources[number] = hit[1]
                count += 1
        if count:
            pak_path.write_bytes(pak.serialize())
        changes.append(f"{pak_path.relative_to(root).as_posix()}：换了 {count} 张图片")
    missing = [path for path in REQUIRED + LINUX_REQUIRED * (platform == "linux-x64")
               if path not in used and path not in LINUX_UNUSED * (platform == "linux-x64")]
    if missing:
        raise ValueError(f"核心里找不到这些图片，可能是用别的图标编译的：{missing}")
    if platform == "macos-arm64":
        apps = sorted(root.glob("*.app"))
        if len(apps) != 1:
            raise ValueError(f"{root} 里应当正好有一个 .app")
        for name in MAC_BUNDLE:
            target = apps[0] / "Contents/Resources" / Path(name).name
            if not target.is_file():
                raise ValueError(f"{target} 不存在")
            shutil.copyfile(theme / name, target)
            changes.append(f"{target.relative_to(root).as_posix()}：已替换")
    if platform == "windows-x64":
        # chrome.exe 的程序图标在 PE 资源里，还不能在这里换，只能随核心编译。
        changes.append("::warning::chrome.exe 的程序图标没有换，仍是编译核心时用的图标")
    return changes
