#!/usr/bin/env python3
"""用 kernel/branding/source/icon.png 生成 kernel/branding/theme 下的全部图标。

只在 macOS 上运行：需要 Pillow 和 Xcode 26 以上（actool 编译 Assets.car，iconutil 生成 app.icns）。
生成的文件提交到仓库，编译时不再运行本脚本。

  python3 kernel/scripts/make_icons.py --font <Roboto-Regular.ttf>

每个 PNG 的尺寸和透明边距照搬源码里原来的文件，所以先从 googlesource 下载那些文件来量。
"""

import argparse
import base64
import io
import json
import shutil
import struct
import subprocess
import sys
import tempfile
from pathlib import Path

from PIL import Image, ImageDraw, ImageFilter, ImageFont

sys.path.insert(0, str(Path(__file__).resolve().parent))
from bottreas_kernel import KERNEL_DIR, branding, source  # noqa: E402
from bottreas_kernel.version import Version  # noqa: E402

THEME = KERNEL_DIR / "branding" / "theme"
SOURCE = KERNEL_DIR / "branding" / "source" / "icon.png"
NAME = "Bottreas"
# 照原图标量出的边距放置的 PNG。
PLACED = [
    *(f"chromium/product_logo_{size}.png" for size in (16, 24, 48, 64, 128, 256)),
    *(f"chromium/linux/product_logo_{size}.png" for size in (24, 48, 64, 128, 256)),
    "chromium/win/tiles/Logo.png",
    "chromium/win/tiles/SmallLogo.png",
    *(f"default_{scale}_percent/chromium/product_logo_{size}.png" for scale in (100, 200) for size in (16, 32)),
    # Linux 的 16 像素图标用单独的文件。
    "default_100_percent/chromium/linux/product_logo_16.png",
]
WORDMARKS = [
    f"default_{scale}_percent/chromium/product_logo_name_22{suffix}.png"
    for scale in (100, 200) for suffix in ("", "_white")
]
# macOS 图标网格：1024 的画布里图案占中间 824。
MAC_ART = 824 / 1024


def load_source() -> Image.Image:
    image = Image.open(SOURCE).convert("RGBA")
    image = image.crop(image.getchannel("A").getbbox())
    side = max(image.size)
    square = Image.new("RGBA", (side, side))
    square.alpha_composite(image, ((side - image.width) // 2, (side - image.height) // 2))
    return square


def resize(image: Image.Image, side: int) -> Image.Image:
    return image.resize((side, side), Image.LANCZOS)


def place(art: Image.Image, size: tuple[int, int], box: tuple[int, int, int, int]) -> Image.Image:
    """把图案放进 box 里能容下的最大正方形，居中。"""
    canvas = Image.new("RGBA", size)
    side = min(box[2] - box[0], box[3] - box[1])
    x = box[0] + (box[2] - box[0] - side) // 2
    y = box[1] + (box[3] - box[1] - side) // 2
    canvas.alpha_composite(resize(art, side), (x, y))
    return canvas


def full_bleed(art: Image.Image, side: int) -> Image.Image:
    """透明圆角用相邻的背景色填满，交给 macOS 26 按系统形状裁切。"""
    image = resize(art, side)
    alpha = image.getchannel("A")
    radius = side // 16
    premultiplied = Image.new("RGBA", image.size)
    premultiplied.paste(image.convert("RGB"), mask=alpha)
    color = premultiplied.convert("RGB").filter(ImageFilter.GaussianBlur(radius))
    weight = alpha.filter(ImageFilter.GaussianBlur(radius))
    fill = Image.new("RGB", image.size)
    pc, pw = color.load(), weight.load()
    pf = fill.load()
    for y in range(side):
        for x in range(side):
            w = max(pw[x, y], 1) / 255
            r, g, b = pc[x, y]
            pf[x, y] = (min(255, round(r / w)), min(255, round(g / w)), min(255, round(b / w)))
    result = fill.convert("RGBA")
    result.alpha_composite(image)
    return result


def mac_icon(art: Image.Image, side: int) -> Image.Image:
    inner = round(side * MAC_ART)
    return place(art, (side, side), ((side - inner) // 2,) * 2 + ((side + inner) // 2,) * 2)


def wordmark(art: Image.Image, size: tuple[int, int], white: bool, font_path: Path) -> Image.Image:
    width, height = size
    canvas = Image.new("RGBA", size)
    canvas.alpha_composite(resize(art, height), (0, 0))
    draw = ImageDraw.Draw(canvas)
    gap = round(height * 0.3)
    room = width - height - gap
    points = height
    while True:
        font = ImageFont.truetype(str(font_path), points)
        left, top, right, bottom = draw.textbbox((0, 0), NAME, font=font)
        if right - left <= room and bottom - top <= height * 0.72:
            break
        points -= 1
    color = (255, 255, 255, 255) if white else (95, 99, 104, 255)
    draw.text((height + gap - left, (height - (bottom - top)) // 2 - top), NAME, font=font, fill=color)
    return canvas


def ico(art: Image.Image, sizes: tuple[int, ...]) -> bytes:
    """256 用 PNG，其余用 32 位 BMP，与 Chromium 原来的 chromium.ico 一样。"""
    entries, blobs = [], []
    for side in sizes:
        image = resize(art, side)
        if side >= 256:
            buffer = io.BytesIO()
            image.save(buffer, "PNG")
            blob = buffer.getvalue()
        else:
            pixels = image.transpose(Image.FLIP_TOP_BOTTOM).tobytes("raw", "BGRA")
            mask_row = ((side + 31) // 32) * 4
            header = struct.pack("<IiiHHIIiiII", 40, side, side * 2, 1, 32, 0, len(pixels), 0, 0, 0, 0)
            blob = header + pixels + bytes(mask_row * side)
        entries.append((side, blob))
        blobs.append(blob)
    offset = 6 + 16 * len(entries)
    data = struct.pack("<HHH", 0, 1, len(entries))
    for side, blob in entries:
        data += struct.pack("<BBBBHHII", side % 256, side % 256, 0, 0, 1, 32, len(blob), offset)
        offset += len(blob)
    return data + b"".join(blobs)


def svg(art: Image.Image) -> str:
    buffer = io.BytesIO()
    resize(art, 256).save(buffer, "PNG", optimize=True)
    data = base64.b64encode(buffer.getvalue()).decode()
    return ('<svg viewBox="0 0 256 256" xmlns="http://www.w3.org/2000/svg">'
            f'<image width="256" height="256" href="data:image/png;base64,{data}"/></svg>\n')


def mac_assets(art: Image.Image, out: Path, work: Path) -> None:
    """照上游的结构：AppIcon.icon 给 macOS 26，AppIcon.appiconset 给更早的系统，另有 Icon 图标集。"""
    icon = work / "AppIcon.icon"
    (icon / "Assets").mkdir(parents=True)
    full_bleed(art, 1024).save(icon / "Assets/bottreas.png")
    (icon / "icon.json").write_text(json.dumps({
        "groups": [{
            "layers": [{"image-name": "bottreas.png", "name": "bottreas", "glass": False}],
            "shadow": {"kind": "none", "opacity": 0},
            "specular": False,
            "translucency": {"enabled": False, "value": 0},
        }],
        "supported-platforms": {"squares": "shared"},
    }, indent=2))
    catalog = work / "Assets.xcassets"
    appicon = catalog / "AppIcon.appiconset"
    appicon.mkdir(parents=True)
    (catalog / "Contents.json").write_text(json.dumps({"info": {"author": "xcode", "version": 1}}))
    images = []
    for point in (16, 32, 128, 256, 512):
        for scale in (1, 2):
            name = f"appicon_{point * scale}.png"
            if not (appicon / name).exists():
                mac_icon(art, point * scale).save(appicon / name)
            images.append({"filename": name, "idiom": "mac", "scale": f"{scale}x", "size": f"{point}x{point}"})
    (appicon / "Contents.json").write_text(json.dumps({"images": images, "info": {"author": "xcode", "version": 1}}))
    iconset = catalog / "Icon.iconset"
    iconset.mkdir()
    mac_icon(art, 256).save(iconset / "icon_256x256.png")
    mac_icon(art, 512).save(iconset / "icon_256x256@2x.png")
    compiled = work / "compiled"
    compiled.mkdir()
    subprocess.run([
        "xcrun", "actool", "--compile", str(compiled), "--platform", "macosx",
        "--minimum-deployment-target", "12.0", "--app-icon", "AppIcon", "--target-device", "mac",
        "--output-partial-info-plist", str(work / "partial.plist"), "--errors", "--warnings",
        str(catalog), str(icon),
    ], check=True, stdout=subprocess.DEVNULL)
    shutil.copyfile(compiled / "Assets.car", out / "Assets.car")
    legacy = work / "app.iconset"
    legacy.mkdir()
    for point in (16, 32, 128, 256, 512):
        mac_icon(art, point).save(legacy / f"icon_{point}x{point}.png")
        mac_icon(art, point * 2).save(legacy / f"icon_{point}x{point}@2x.png")
    subprocess.run(["iconutil", "-c", "icns", str(legacy), "-o", str(out / "app.icns")], check=True)


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--font", type=Path, required=True, help="横排标志里产品名用的字体，例如 Roboto-Regular.ttf")
    args = parser.parse_args()
    version = Version.parse((KERNEL_DIR / "VERSION").read_text("utf-8"))
    art = load_source()
    with tempfile.TemporaryDirectory() as tmp:
        upstream = Path(tmp) / "upstream"
        source.fetch(version, [f"{branding.THEME}/{name}" for name in (*PLACED, *WORDMARKS)], upstream)
        shutil.rmtree(THEME / "chromium", ignore_errors=True)
        for scale in (100, 200):
            shutil.rmtree(THEME / f"default_{scale}_percent", ignore_errors=True)
        for name in PLACED:
            old = Image.open(upstream / branding.THEME / name).convert("RGBA")
            target = THEME / name
            target.parent.mkdir(parents=True, exist_ok=True)
            place(art, old.size, old.getchannel("A").getbbox()).save(target, optimize=True)
        for name in WORDMARKS:
            old = Image.open(upstream / branding.THEME / name)
            wordmark(art, old.size, name.endswith("_white.png"), args.font).save(THEME / name, optimize=True)
        (THEME / "chromium/product_logo.svg").write_text(svg(art))
        (THEME / "chromium/win").mkdir(parents=True, exist_ok=True)
        (THEME / "chromium/win/chromium.ico").write_bytes(ico(art, (16, 32, 48, 256)))
        (THEME / "chromium/mac").mkdir(parents=True, exist_ok=True)
        mac_assets(art, THEME / "chromium/mac", Path(tmp) / "mac")
    for platform in ("macos-arm64", "windows-x64", "linux-x64"):
        lacking = branding.missing(THEME, platform)
        if lacking:
            raise SystemExit(f"{platform} 缺少：{lacking}")
    print("已生成", sum(1 for p in THEME.rglob("*") if p.is_file() and not p.name.startswith(".")), "个文件")


if __name__ == "__main__":
    main()
