"""按文件获取某个 Chromium 版本的源码，用来验证补丁，不需要完整检出。"""

import base64
import time
import urllib.error
from pathlib import Path
from typing import Callable

from .version import Version, http_get

URL = "https://chromium.googlesource.com/chromium/src/+/refs/tags/{version}/{path}?format=TEXT"


def fetch(
    version: Version, paths: list[str], dest: Path,
    get: Callable[[str], bytes] = http_get, pause: float = 2,
) -> None:
    for path in paths:
        target = dest / path
        if not target.resolve().is_relative_to(dest.resolve()):
            raise ValueError(f"路径越界：{path}")
        data = _retry(URL.format(version=version, path=path), get, pause)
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
