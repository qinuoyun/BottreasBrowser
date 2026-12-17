#!/usr/bin/env bash
# 给 Windows 内核签名并打成 zip，在 Git Bash 里运行。
#
# 用法：sign-windows.sh <unsigned.tar.gz> <输出目录> <包序号>
#
#   SIGNTOOL_ARGS  选择证书的 signtool 参数，一行一个，例如
#                    /sha1
#                    <证书指纹>
#                  或云签名服务的 /dlib、/dmdf 参数。现在的公开代码签名证书
#                  私钥都在硬件或云端，所以不接受 .pfx。
#   TIMESTAMP_URL  时间戳服务，默认 http://timestamp.digicert.com
#   SIGNTOOL       signtool.exe 的路径，默认取 Windows SDK 里最新的
#
# SIGNTOOL_ARGS 为空时不签名，文件名带 -unsigned，仅供测试；
# 设置 REQUIRE_SIGNING=true 则改为报错。
set -euo pipefail

if (( $# != 3 )); then
  echo "用法：$0 <unsigned.tar.gz> <输出目录> <包序号>" >&2
  exit 2
fi
KERNEL_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
INPUT="$1" OUTPUT="$2" BUILD="$3"
PY=python3
if [[ "$(uname -s)" == MINGW* ]]; then PY=python; fi
VERSION="$(tr -d '[:space:]' < "$KERNEL_DIR/VERSION")"
NAME="$("$PY" "$KERNEL_DIR/scripts/kernel.py" package-name --platform windows-x64 --build "$BUILD" | tr -d '\r')"

WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT
ROOT="$WORK/bottreas-kernel"

# 斜杠开头的 signtool 参数不能被 Git Bash 当成路径改写，所以文件用相对路径传。
signtool() { MSYS2_ARG_CONV_EXCL='*' MSYS_NO_PATHCONV=1 "$SIGNTOOL" "$@"; }

sign() {
  local args=() files=() line file
  if [[ -z "${SIGNTOOL:-}" ]]; then
    SIGNTOOL="$(find "/c/Program Files (x86)/Windows Kits/10/bin" -path '*/x64/signtool.exe' | sort -V | tail -1)"
  fi
  [[ -n "$SIGNTOOL" ]] || { echo "::error::找不到 signtool.exe" >&2; exit 1; }
  while IFS= read -r line; do
    line="${line%$'\r'}"
    if [[ -n "$line" ]]; then args+=("$line"); fi
  done <<< "$SIGNTOOL_ARGS"
  cd "$ROOT"
  while IFS= read -r file; do
    # 微软等第三方已经签好的文件保持原样。
    if ! signtool verify /pa /q "$file" > /dev/null 2>&1; then files+=("$file"); fi
  done < <(find . -type f \( -iname '*.exe' -o -iname '*.dll' \) | sed 's|^\./||' | sort)
  (( ${#files[@]} > 0 )) || { echo "::error::没有需要签名的文件" >&2; exit 1; }
  signtool sign /fd SHA256 /td SHA256 /tr "${TIMESTAMP_URL:-http://timestamp.digicert.com}" "${args[@]}" "${files[@]}"
  for file in "${files[@]}"; do signtool verify /pa /q "$file"; done
  cd - > /dev/null
}

mkdir -p "$OUTPUT"
tar -C "$WORK" -xzf - < "$INPUT"
[[ -f "$ROOT/chrome.exe" && -f "$ROOT/$VERSION/chrome.dll" ]] ||
  { echo "::error::输入里没有 $VERSION 的 chrome.exe 和 chrome.dll" >&2; exit 1; }

if [[ -n "${SIGNTOOL_ARGS:-}" ]]; then
  sign
elif [[ "${REQUIRE_SIGNING:-false}" == true ]]; then
  echo "::error::要求正式签名，但没有设置 SIGNTOOL_ARGS" >&2
  exit 1
else
  echo "::warning::没有设置 SIGNTOOL_ARGS，不签名，不能发布"
  NAME="${NAME%.zip}-unsigned.zip"
fi

rm -f "$OUTPUT/$NAME"
OUTPUT="$(cd "$OUTPUT" && pwd)"
# Git Bash 没有 zip 命令。
(cd "$WORK" && "$PY" -m zipfile -c "$OUTPUT/$NAME" bottreas-kernel)
cd "$OUTPUT"
if command -v sha256sum > /dev/null; then sha256sum "$NAME"; else shasum -a 256 "$NAME"; fi | tee "$NAME.sha256"
