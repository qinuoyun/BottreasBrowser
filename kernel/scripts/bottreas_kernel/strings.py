"""把界面文字里的产品名从 Chromium 改为 Bottreas，并保住各语言的译文。

grit 用英文原文的指纹作为译文的 id。只改英文会让全部译文失配，界面退回英文，
所以英文和译文必须一起改。涉及几百条文字和几十种语言，写成补丁无法维护。

保留不改的：版权所有者 The Chromium Authors、ChromiumOS、“由 Chromium 开源项目
实现”里指向该项目的链接文字，以及 desc 等不显示的属性。
"""

import hashlib
import html
import re
from pathlib import Path
from typing import NamedTuple

GRDS = ("chrome/app/chromium_strings.grd", "components/components_chromium_strings.grd")
NAME = "Bottreas"

ATTRS = r"""(?:[^>"']|"[^"]*"|'[^']*')*"""
TAG = re.compile(rf"(<{ATTRS}>)")
MESSAGE = re.compile(rf"<!--.*?-->|(<message\b{ATTRS}(?<!/)>)(.*?)(</message>)", re.S)
TRANSLATION = re.compile(rf"(<translation\b{ATTRS}>)(.*?)(</translation>)", re.S)
OLD = re.compile(r"Chromium(?! ?OS)")


class Report(NamedTuple):
    messages: int  # 改动的英文消息
    translations: dict[str, int]  # 每种语言改动的译文
    missing: dict[str, int]  # 改了英文、但该语言本来就没有译文的消息


def rebrand(src: Path) -> Report:
    total, translations, missing = 0, {}, {}
    xtbs: dict[Path, str] = {}
    grds: dict[Path, str] = {}
    for name in GRDS:
        grd = src / name
        ids: dict[str, str] = {}
        main = _read(grd)
        parts = [grd.parent / part for part in re.findall(r'<part file="([^"]+)"', main)]
        for path in (grd, *parts):
            text = _read(path)
            grds[path], count = _rewrite_messages(text, ids)
            total += count
        for match in re.finditer(r'<file path="([^"]+\.xtb)" lang="([^"]+)"', main):
            path, lang = grd.parent / match[1], match[2]
            xtbs[path], found = _rewrite_translations(_read(path), ids)
            translations[lang] = translations.get(lang, 0) + len(found)
            missing[lang] = missing.get(lang, 0) + len(ids.keys() - found)
    # 先写译文再写原文：中途失败时重跑，仍能从原文算出同一份对照。
    for path, text in (*xtbs.items(), *grds.items()):
        path.write_bytes(text.encode("utf-8"))
    return Report(total, translations, missing)


def _read(path: Path) -> str:
    return path.read_bytes().decode("utf-8")


def _rewrite_messages(text: str, ids: dict[str, str]) -> tuple[str, int]:
    count = 0

    def replace(match: re.Match) -> str:
        nonlocal count
        opening, body, closing = match.groups()
        if opening is None or "Chromium Authors" in body:
            return match[0]
        new = _rename(body)
        if new == body:
            return match[0]
        count += 1
        if _attr(opening, "translateable") != "false":
            if _attr(opening, "use_name_for_id") == "true":
                name = _attr(opening, "name")
                ids[name] = name
            else:
                meaning = _attr(opening, "meaning")
                ids[message_id(body, meaning)] = message_id(new, meaning)
        return opening + new + closing

    return MESSAGE.sub(replace, text), count


def _rewrite_translations(text: str, ids: dict[str, str]) -> tuple[str, set[str]]:
    found = set()

    def replace(match: re.Match) -> str:
        opening, body, closing = match.groups()
        old = _attr(opening, "id")
        if old not in ids:
            return match[0]
        found.add(old)
        return opening.replace(f'id="{old}"', f'id="{ids[old]}"') + _rename(body) + closing

    return TRANSLATION.sub(replace, text), found


def _rename(body: str) -> str:
    pieces = TAG.split(body)
    in_link = False
    for index, piece in enumerate(pieces):
        if index % 2:
            if "BEGIN_LINK_CHROMIUM" in piece:
                in_link = True
            elif "END_LINK_CHROMIUM" in piece:
                in_link = False
        elif not in_link:
            pieces[index] = OLD.sub(NAME, piece)
    return "".join(pieces)


def _attr(tag: str, name: str) -> str:
    match = re.search(rf"""\s{name}=(?:"([^"]*)"|'([^']*)')""", tag)
    return html.unescape(match[1] if match[1] is not None else match[2]) if match else ""


def message_id(body: str, meaning: str = "") -> str:
    """与 tools/grit/grit/extern/tclib.py 的 GenerateMessageId 相同。"""
    text = re.sub(rf"<!--.*?-->", "", body, flags=re.S)
    text = re.sub(
        rf"<ph\b({ATTRS})(?:/>|>.*?</ph>)",
        lambda match: _attr(" " + match[1], "name").upper(), text, flags=re.S,
    )
    text = html.unescape(text).strip()
    # 三个单引号用来保留首尾空白，本身不属于文字。
    text = text.removeprefix("'''").removesuffix("'''").strip()
    value = _fingerprint(text)
    if meaning:
        value = _fingerprint(meaning) + (value << 1) + (value < 0)
    return str(value & 0x7FFFFFFFFFFFFFFF)


def _fingerprint(text: str) -> int:
    value = int.from_bytes(hashlib.md5(text.encode("utf-8")).digest()[:8], "big")
    return value - (1 << 64) if value >> 63 else value
