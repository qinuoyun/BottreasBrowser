#!/usr/bin/env bash
# 在本机把外壳（图标等）套到线上编译好的核心上，再签名、打包。改图标不用重新编译。
#
# 用法：assemble.sh <核心> <平台> <输出目录> <包序号>
#
#   核心  线上编译产出的未签名产物：GitHub 上 kernel-unsigned-<平台> 的 zip，
#         或者其中的 unsigned.tar.gz。核心只有升级 Chromium、改补丁或 GN 参数时才需要重新编译。
#   平台  macos-arm64、windows-x64 或 linux-x64
#
# 签名所需的环境变量与 sign-macos.sh、sign-windows.sh 相同；不设置时只打测试包。
# UPSTREAM_ICONS 指向已下载的 Chromium 原图标时不再联网下载。
# macOS 包要在 macOS 上组装；Windows 包要正式签名时必须在 Windows 的 Git Bash 里组装。
set -euo pipefail

if (( $# != 4 )); then
  echo "用法：$0 <核心> <平台> <输出目录> <包序号>" >&2
  exit 2
fi
SCRIPTS="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
CORE="$1" PLATFORM="$2" OUTPUT="$3" BUILD="$4"
PY=python3
if [[ "$(uname -s)" == MINGW* ]]; then PY=python; fi
case "$PLATFORM" in
  macos-arm64) PACKAGE=sign-macos.sh ;;
  windows-x64) PACKAGE=sign-windows.sh ;;
  linux-x64) PACKAGE=package-linux.sh ;;
  *) echo "未知平台：$PLATFORM" >&2; exit 2 ;;
esac
if [[ "$PLATFORM" == macos-arm64 && "$(uname -s)" != Darwin ]]; then
  echo "macOS 包只能在 macOS 上组装" >&2
  exit 1
fi

WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT
mkdir "$WORK/root"
case "$CORE" in
  *.zip)
    "$PY" -m zipfile -e "$CORE" "$WORK/download"
    TARBALL="$WORK/download/unsigned.tar.gz"
    [[ -f "$TARBALL" ]] || { echo "$CORE 里没有 unsigned.tar.gz" >&2; exit 1; }
    ;;
  *) TARBALL="$CORE" ;;
esac
tar -C "$WORK/root" -xzf - < "$TARBALL"

upstream=()
if [[ -n "${UPSTREAM_ICONS:-}" ]]; then upstream=(--upstream "$UPSTREAM_ICONS"); fi
# bash 3.2 在 set -u 下展开空数组会报错。
"$PY" "$SCRIPTS/kernel.py" apply-shell "$WORK/root" --platform "$PLATFORM" ${upstream[@]+"${upstream[@]}"}

tar -C "$WORK/root" -czf - . > "$WORK/unsigned.tar.gz"
"$SCRIPTS/$PACKAGE" "$WORK/unsigned.tar.gz" "$OUTPUT" "$BUILD"
