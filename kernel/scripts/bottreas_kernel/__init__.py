"""Bottreas 内核的编译工具。这里的代码都能脱离 Chromium 源码测试。"""

from pathlib import Path

KERNEL_DIR = Path(__file__).resolve().parents[2]
PLATFORMS = ("macos-arm64", "windows-x64", "linux-x64")
