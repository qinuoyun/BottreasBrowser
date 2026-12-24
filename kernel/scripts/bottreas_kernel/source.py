"""按文件获取某个 Chromium 版本的源码，用来验证补丁，不需要完整检出。"""

import base64
import re
import time
import urllib.error
from pathlib import Path
from typing import Callable

from .version import Version, http_get

URL = "https://chromium.googlesource.com/chromium/src/+/refs/tags/{version}/{path}?format=TEXT"
WEBRTC_PREFIX = "third_party/webrtc/"
WEBRTC_URL = "https://webrtc.googlesource.com/src/+/{rev}/{path}?format=TEXT"


def _webrtc_revision(version: Version, get: Callable[[str], bytes], pause: float) -> str:
    deps_raw = base64.b64decode(
        _retry(URL.format(version=version, path="DEPS"), get, pause),
        validate=True,
    ).decode("utf-8")
    match = re.search(
        r"'src/third_party/webrtc'\s*:\s*[^@]+@'\s*\+\s*'([0-9a-f]{40})'",
        deps_raw,
    )
    if not match:
        match = re.search(r"'src/third_party/webrtc'[^']*'[^']*@([0-9a-f]{40})'", deps_raw)
    if not match:
        raise ValueError(f"无法从 {version} 的 DEPS 解析 third_party/webrtc 版本")
    return match.group(1)


def fetch(
    version: Version, paths: list[str], dest: Path,
    get: Callable[[str], bytes] = http_get, pause: float = 2,
) -> None:
    webrtc_rev: str | None = None
    for path in paths:
        target = dest / path
        if not target.resolve().is_relative_to(dest.resolve()):
            raise ValueError(f"路径越界：{path}")
        if path.startswith(WEBRTC_PREFIX):
            if webrtc_rev is None:
                webrtc_rev = _webrtc_revision(version, get, pause)
            rel = path[len(WEBRTC_PREFIX):]
            url = WEBRTC_URL.format(rev=webrtc_rev, path=rel)
        else:
            url = URL.format(version=version, path=path)
        data = _retry(url, get, pause)
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_bytes(base64.b64decode(data, validate=True))


def _retry(url: str, get: Callable[[str], bytes], pause: float) -> bytes:
    for attempt in range(5):
        try:
            return get(url)
        except urllib.error.HTTPError as error:
            # 404 是文件在这个版本里不存在，重试没有意义。
            if error.code == 404:
                raise ValueError(f"源码里没有这个文件：{url}") from error
            last = error
        except OSError as error:
            last = error
        time.sleep(pause * 2**attempt)
    raise ValueError(f"取源码失败：{url}：{last}")
