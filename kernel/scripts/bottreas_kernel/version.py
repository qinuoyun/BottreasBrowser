"""Chromium 版本号，以及 Extended Stable 的最新版本。"""

import json
import re
import urllib.request
from typing import Callable, NamedTuple

API = (
    "https://versionhistory.googleapis.com/v1/chrome/platforms/{platform}"
    "/channels/extended/versions?pageSize=100"
)
# Linux 没有 Extended Stable 渠道，跟随另外两个平台，用同一个源码标签。
API_PLATFORMS = {"macos-arm64": "mac_arm64", "windows-x64": "win64"}


class Version(NamedTuple):
    major: int
    minor: int
    build: int
    patch: int

    @classmethod
    def parse(cls, text: str) -> "Version":
        text = text.strip()
        if not re.fullmatch(r"(0|[1-9]\d*)(\.(0|[1-9]\d*)){3}", text, re.ASCII):
            raise ValueError(f"不是完整的 Chromium 版本号：{text!r}")
        return cls(*map(int, text.split(".")))

    def __str__(self) -> str:
        return ".".join(map(str, self))


def package_name(version: str, build: int, platform: str) -> str:
    """内核包的文件名。放在这里而不是 manifest：打包的机器上没有安装 cryptography。"""
    return f"bottreas-kernel-{Version.parse(version)}-{build}-{platform}.zip"


def http_get(url: str) -> bytes:
    request = urllib.request.Request(url, headers={"User-Agent": "kernel-build"})
    with urllib.request.urlopen(request, timeout=60) as response:
        return response.read()


def latest(platform: str, get: Callable[[str], bytes] = http_get) -> Version:
    """该平台当前最高的 Extended Stable 版本。"""
    data = json.loads(get(API.format(platform=API_PLATFORMS[platform])))
    versions = [Version.parse(item["version"]) for item in data.get("versions", [])]
    if not versions:
        raise ValueError(f"{platform} 没有返回任何 Extended Stable 版本")
    return max(versions)
