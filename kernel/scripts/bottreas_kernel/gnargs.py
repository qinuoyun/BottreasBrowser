"""由 kernel/args 生成 args.gn，并拦下不允许出现的配置。"""

import re
from pathlib import Path

REQUIRED = {
    "is_official_build": "true",
    "is_chrome_branded": "false",
    "is_debug": "false",
    "is_component_build": "false",
    "proprietary_codecs": "true",
    "ffmpeg_branding": '"Chrome"',
}
TARGETS = {
    "macos-arm64": {"target_os": '"mac"', "target_cpu": '"arm64"'},
    "windows-x64": {"target_os": '"win"', "target_cpu": '"x64"'},
    "linux-x64": {"target_os": '"linux"', "target_cpu": '"x64"'},
}
LINE = re.compile(r'([a-z][a-z0-9_]*)\s*=\s*(true|false|-?\d+|"[^"\\$\n]*")')


def quote(value: str) -> str:
    """GN 字符串字面量。"""
    if "\n" in value or "\r" in value:
        raise ValueError("GN 字符串不能换行")
    return '"' + re.sub(r'([\\"$])', r"\\\1", value) + '"'


def parse(text: str, source: str) -> dict[str, str]:
    result: dict[str, str] = {}
    for number, raw in enumerate(text.splitlines(), 1):
        line = raw.strip()
        if not line or line.startswith("#"):
            continue
        match = LINE.fullmatch(line)
        if not match:
            raise ValueError(f"{source}:{number} 不是“名称 = 值”：{line}")
        name, value = match.groups()
        if name in result:
            raise ValueError(f"{source}:{number} 重复设置 {name}")
        result[name] = value
    return result


def check(args: dict[str, str], platform: str) -> None:
    for name, value in (REQUIRED | TARGETS[platform]).items():
        if args.get(name) != value:
            raise ValueError(f"{name} 必须是 {value}，现在是 {args.get(name)}")
    # 沙箱的任何开关都只能保持源码默认值，或者明确为 true。
    for name, value in args.items():
        if "sandbox" in name and value != "true":
            raise ValueError(f"不允许关闭沙箱：{name} = {value}")


def render(
    args_dir: Path, platform: str, api_key: str = "", overrides: str = ""
) -> str:
    """合并共用参数、平台参数和临时覆盖，返回 args.gn 的内容。"""
    if platform not in TARGETS:
        raise ValueError(f"未知平台 {platform}")
    merged: dict[str, str] = {}
    for path in (args_dir / "common.gn", args_dir / f"{platform}.gn"):
        for name, value in parse(path.read_text("utf-8"), path.name).items():
            if name in merged:
                raise ValueError(f"{path.name} 重复设置 {name}")
            merged[name] = value
    merged |= parse(overrides, "覆盖参数")
    check(merged, platform)
    if api_key:
        merged["google_api_key"] = quote(api_key)
    return "".join(f"{name} = {value}\n" for name, value in merged.items())
