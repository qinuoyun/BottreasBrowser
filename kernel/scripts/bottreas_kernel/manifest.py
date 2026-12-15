"""内核版本清单的生成、签名和校验。格式说明见 kernel/docs/manifest.md。"""

import base64
import binascii
import hashlib
import json
import re
from pathlib import Path, PurePosixPath
from typing import Any
from urllib.parse import urlsplit

from cryptography.exceptions import InvalidSignature
from cryptography.hazmat.primitives import serialization
from cryptography.hazmat.primitives.asymmetric.ed25519 import (
    Ed25519PrivateKey,
    Ed25519PublicKey,
)

from . import PLATFORMS
from .version import Version

SCHEMA = 1
# 加在载荷前面再签名，使这把密钥的签名不能挪作别的用途。
CONTEXT = b"bottreas-kernel-manifest-v1\n"
EXECUTABLES = {
    "macos-arm64": "Bottreas.app/Contents/MacOS/Bottreas",
    "windows-x64": "bottreas-kernel/chrome.exe",
    "linux-x64": "bottreas-kernel/chrome",
}
TOP_KEYS = {"schema", "sequence", "generated_at", "kernels"}
KERNEL_KEYS = {"version", "build", "platform", "url", "size", "sha256", "executable"}


def package_name(version: str, build: int, platform: str) -> str:
    return f"bottreas-kernel-{Version.parse(version)}-{build}-{platform}.zip"


def file_digest(path: Path) -> tuple[int, str]:
    with path.open("rb") as file:
        digest = hashlib.file_digest(file, "sha256").hexdigest()
    return path.stat().st_size, digest


def entry(package: Path, version: str, build: int, platform: str, base_url: str) -> dict:
    expected = package_name(version, build, platform)
    if package.name != expected:
        raise ValueError(f"包名应为 {expected}，现在是 {package.name}")
    size, digest = file_digest(package)
    return {
        "version": version,
        "build": build,
        "platform": platform,
        "url": f"{base_url.rstrip('/')}/{expected}",
        "size": size,
        "sha256": digest,
        "executable": EXECUTABLES[platform],
    }


def create(kernels: list[dict], sequence: int, generated_at: str) -> bytes:
    payload = {
        "schema": SCHEMA,
        "sequence": sequence,
        "generated_at": generated_at,
        "kernels": kernels,
    }
    check(payload)
    return (json.dumps(payload, ensure_ascii=False, indent=2) + "\n").encode("utf-8")


def check(payload: Any) -> None:
    """检查载荷。未知字段也拒绝：它们多半是写错的字段名。"""
    _keys(payload, TOP_KEYS, "清单")
    if payload["schema"] != SCHEMA:
        raise ValueError(f"不支持的清单格式 {payload['schema']!r}")
    _positive(payload["sequence"], "sequence")
    if not _matches(r"\d{4}-\d\d-\d\dT\d\d:\d\d:\d\dZ", payload["generated_at"]):
        raise ValueError("generated_at 应形如 2026-12-14T00:00:00Z")
    if not isinstance(payload["kernels"], list) or not payload["kernels"]:
        raise ValueError("清单里没有内核")
    seen = set()
    for kernel in payload["kernels"]:
        _check_kernel(kernel)
        key = (kernel["platform"], kernel["version"], kernel["build"])
        if key in seen:
            raise ValueError(f"重复的内核：{key}")
        seen.add(key)


def _check_kernel(kernel: Any) -> None:
    _keys(kernel, KERNEL_KEYS, "内核")
    if not isinstance(kernel["version"], str):
        raise ValueError("version 应为字符串")
    Version.parse(kernel["version"])
    _positive(kernel["build"], "build")
    _positive(kernel["size"], "size")
    if kernel["platform"] not in PLATFORMS:
        raise ValueError(f"未知平台 {kernel['platform']!r}")
    if not _matches(r"[0-9a-f]{64}", kernel["sha256"]):
        raise ValueError("sha256 应为 64 位小写十六进制")
    if not _matches(r"https://[!-~]+", kernel["url"]):
        raise ValueError("url 必须是 https 地址")
    url = urlsplit(kernel["url"])
    if not url.hostname or url.username is not None or url.password is not None:
        raise ValueError("url 必须有主机名，且不能带用户名或密码")
    # 主控会把它接在安装目录后面，不允许指到目录外。
    executable = kernel["executable"]
    if not _matches(r"[A-Za-z0-9._ /-]+", executable) or any(
        part in ("", ".", "..") for part in executable.split("/")
    ) or PurePosixPath(executable).is_absolute():
        raise ValueError(f"executable 不是安全的相对路径：{executable!r}")


def _matches(pattern: str, value: Any) -> bool:
    return isinstance(value, str) and re.fullmatch(pattern, value, re.ASCII) is not None


def _positive(value: Any, name: str) -> None:
    if type(value) is not int or value < 1:
        raise ValueError(f"{name} 应为正整数")


def _keys(value: Any, keys: set[str], what: str) -> None:
    if not isinstance(value, dict) or value.keys() != keys:
        found = set(value) if isinstance(value, dict) else set()
        raise ValueError(f"{what}的字段不对：{sorted(found ^ keys)}")


def key_id(public_key: bytes) -> str:
    return hashlib.sha256(public_key).hexdigest()[:16]


def public_bytes(key: Ed25519PrivateKey) -> bytes:
    return key.public_key().public_bytes(
        serialization.Encoding.Raw, serialization.PublicFormat.Raw
    )


def load_private(pem: bytes) -> Ed25519PrivateKey:
    key = serialization.load_pem_private_key(pem, None)
    if not isinstance(key, Ed25519PrivateKey):
        raise ValueError("签名私钥必须是 Ed25519")
    return key


def sign(payload: bytes, keys: list[Ed25519PrivateKey]) -> bytes:
    """返回信封。轮换密钥期间可以同时用新旧两把签名。"""
    check(_decode(payload))
    envelope = {
        "payload": base64.b64encode(payload).decode(),
        "signatures": [
            {
                "key_id": key_id(public_bytes(key)),
                "signature": base64.b64encode(key.sign(CONTEXT + payload)).decode(),
            }
            for key in keys
        ],
    }
    return (json.dumps(envelope, indent=2) + "\n").encode()


def verify(envelope: bytes, public_keys: list[bytes], min_sequence: int = 1) -> dict:
    """先验签再解析载荷。任何一把受信任的公钥验过即可。"""
    outer = _decode(envelope)
    _keys(outer, {"payload", "signatures"}, "信封")
    payload = _base64(outer["payload"])
    if not isinstance(outer["signatures"], list):
        raise ValueError("signatures 应为数组")
    trusted = {key_id(key): key for key in public_keys}
    if not any(_valid(item, payload, trusted) for item in outer["signatures"]):
        raise ValueError("清单签名无效")
    result = _decode(payload)
    check(result)
    if result["sequence"] < min_sequence:
        raise ValueError(f"清单序号 {result['sequence']} 比已见过的 {min_sequence} 旧")
    return result


def _valid(item: Any, payload: bytes, trusted: dict[str, bytes]) -> bool:
    _keys(item, {"key_id", "signature"}, "签名")
    key = trusted.get(item["key_id"]) if isinstance(item["key_id"], str) else None
    if key is None:
        return False
    try:
        Ed25519PublicKey.from_public_bytes(key).verify(
            _base64(item["signature"]), CONTEXT + payload
        )
    except InvalidSignature:
        return False
    return True


def _base64(value: Any) -> bytes:
    try:
        return base64.b64decode(value, validate=True)
    except (TypeError, ValueError, binascii.Error) as error:
        raise ValueError("不是有效的 base64") from error


def _decode(data: bytes) -> Any:
    def unique(pairs: list[tuple[str, Any]]) -> dict:
        result = dict(pairs)
        if len(result) != len(pairs):
            raise ValueError("JSON 里有重复的字段")
        return result

    return json.loads(data.decode("utf-8"), object_pairs_hook=unique)


def verify_file(kernel: dict, path: Path) -> None:
    size, digest = file_digest(path)
    if size != kernel["size"] or digest != kernel["sha256"]:
        raise ValueError(f"{path.name} 的大小或 SHA-256 与清单不符")
