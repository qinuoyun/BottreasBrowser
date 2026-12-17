#!/usr/bin/env bash
# 把 Linux 内核打成 zip。
#
# 用法：package-linux.sh <unsigned.tar.gz> <输出目录> <包序号>
#
#   RELEASE  为 true 时使用正式文件名；否则带 -unsigned，仅供测试
#
# Linux 没有系统级的程序签名，内核是否可信只由签名的版本清单保证。
set -euo pipefail

if (( $# != 3 )); then
  echo "用法：$0 <unsigned.tar.gz> <输出目录> <包序号>" >&2
  exit 2
fi
KERNEL_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
INPUT="$1" OUTPUT="$2" BUILD="$3"
VERSION="$(tr -d '[:space:]' < "$KERNEL_DIR/VERSION")"
NAME="$(python3 "$KERNEL_DIR/scripts/kernel.py" package-name --platform linux-x64 --build "$BUILD")"
if [[ "${RELEASE:-false}" != true ]]; then NAME="${NAME%.zip}-unsigned.zip"; fi

WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT
tar -C "$WORK" -xzf "$INPUT"

# 在没有编译环境的机器上运行一次，能发现缺少的文件和系统库。--version 不会启动沙箱和界面。
# 在别的系统上组装时 Linux 程序运行不了（退出码 126），跳过。
rc=0
found="$("$WORK/bottreas-kernel/chrome" --version 2> "$WORK/run.err")" || rc=$?
if (( rc == 126 )) && [[ "$(uname -s)" != Linux ]]; then
  echo "::warning::不在 Linux 上，没有试运行内核"
else
  (( rc == 0 )) || { cat "$WORK/run.err" >&2; echo "::error::内核不能运行" >&2; exit 1; }
  echo "$found"
  [[ " $found " == *" $VERSION "* ]] || { echo "::error::内核版本不是 $VERSION" >&2; exit 1; }
fi

mkdir -p "$OUTPUT"
OUTPUT="$(cd "$OUTPUT" && pwd)"
rm -f "$OUTPUT/$NAME"
# zipfile 会保存可执行权限。
(cd "$WORK" && python3 -m zipfile -c "$OUTPUT/$NAME" bottreas-kernel)
cd "$OUTPUT"
if command -v sha256sum > /dev/null; then sha256sum "$NAME"; else shasum -a 256 "$NAME"; fi | tee "$NAME.sha256"
