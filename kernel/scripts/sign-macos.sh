#!/usr/bin/env bash
# 给 macOS 内核签名、公证并打成 zip。
#
# 用法：sign-macos.sh <unsigned.tar.gz> <输出目录> <包序号>
#
# 正式签名需要这些环境变量，缺任何一个都会失败：
#   MACOS_IDENTITY              “Developer ID Application: 名称 (TEAMID)”
#   MACOS_CERTIFICATE           .p12 证书的 base64；留空表示证书已在钥匙串里
#   MACOS_CERTIFICATE_PASSWORD  .p12 的密码
#   NOTARY_KEY                  App Store Connect API 私钥（.p8 的内容）
#   NOTARY_KEY_ID、NOTARY_ISSUER
#
# MACOS_IDENTITY 为空时只做临时签名，文件名带 -unsigned，仅供测试；
# 设置 REQUIRE_SIGNING=true 则改为报错。
set -euo pipefail

if (( $# != 3 )); then
  echo "用法：$0 <unsigned.tar.gz> <输出目录> <包序号>" >&2
  exit 2
fi
KERNEL_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
INPUT="$1" OUTPUT="$2" BUILD="$3"
VERSION="$(tr -d '[:space:]' < "$KERNEL_DIR/VERSION")"
NAME="$(python3 "$KERNEL_DIR/scripts/kernel.py" package-name --platform macos-arm64 --build "$BUILD")"

WORK="$(mktemp -d)"
KEYCHAIN="$WORK/signing.keychain-db"
OLD_KEYCHAINS=()
cleanup() {
  if [[ -f "$KEYCHAIN" ]]; then
    security list-keychains -d user -s ${OLD_KEYCHAINS[@]+"${OLD_KEYCHAINS[@]}"}
    security delete-keychain "$KEYCHAIN"
  fi
  rm -rf "$WORK"
}
trap cleanup EXIT

# 证书只放进临时钥匙串，退出时删除。
import_certificate() {
  local password line
  password="$(openssl rand -hex 24)"
  while IFS= read -r line; do
    line="${line#"${line%%[![:space:]]*}"}"
    line="${line#\"}"
    OLD_KEYCHAINS+=("${line%\"}")
  done < <(security list-keychains -d user)
  (umask 077; printf '%s' "$MACOS_CERTIFICATE" | base64 -D > "$WORK/certificate.p12")
  security create-keychain -p "$password" "$KEYCHAIN"
  security set-keychain-settings -lut 21600 "$KEYCHAIN"
  security unlock-keychain -p "$password" "$KEYCHAIN"
  security import "$WORK/certificate.p12" -k "$KEYCHAIN" -T /usr/bin/codesign \
    -P "${MACOS_CERTIFICATE_PASSWORD:?需要设置 MACOS_CERTIFICATE_PASSWORD}"
  rm "$WORK/certificate.p12"
  security set-key-partition-list -S apple-tool:,apple: -s -k "$password" "$KEYCHAIN" > /dev/null
  security list-keychains -d user -s "$KEYCHAIN" ${OLD_KEYCHAINS[@]+"${OLD_KEYCHAINS[@]}"}
}

# Chromium 自带的签名程序知道每个部件各自需要的权限和选项。
sign_release() {
  : "${NOTARY_KEY:?需要设置 NOTARY_KEY}" "${NOTARY_KEY_ID:?需要设置 NOTARY_KEY_ID}" "${NOTARY_ISSUER:?需要设置 NOTARY_ISSUER}"
  if [[ -n "${MACOS_CERTIFICATE:-}" ]]; then import_certificate; fi
  (umask 077; printf '%s\n' "$NOTARY_KEY" > "$WORK/notary.p8")
  python3 "$WORK/in/Bottreas Packaging/sign_chrome.py" \
    --input "$WORK/in" --output "$WORK/signed" --identity "$MACOS_IDENTITY" \
    --disable-packaging --notarize=staple \
    "--notary-arg=--key" "--notary-arg=$WORK/notary.p8" \
    "--notary-arg=--key-id" "--notary-arg=$NOTARY_KEY_ID" \
    "--notary-arg=--issuer" "--notary-arg=$NOTARY_ISSUER"
  APP="$(find "$WORK/signed" -maxdepth 3 -name Bottreas.app -type d | head -1)"
  [[ -n "$APP" ]] || { echo "::error::签名程序没有输出 Bottreas.app" >&2; exit 1; }
  xcrun stapler validate "$APP"
  spctl --assess --type execute -vv "$APP"
}

# 不能用 sign_chrome.py 做临时签名：它会打开库校验，而临时签名没有 Team ID，
# 主程序会因此拒绝加载自己的框架，一启动就退出。
sign_adhoc() {
  echo "::warning::没有设置 MACOS_IDENTITY，只做临时签名，不能发布"
  APP="$WORK/in/Bottreas.app"
  codesign --force --deep --sign - "$APP"
}

mkdir -p "$WORK/in" "$WORK/signed" "$OUTPUT"
tar -C "$WORK/in" -xzf "$INPUT"
[[ -x "$WORK/in/Bottreas.app/Contents/MacOS/Bottreas" ]] || { echo "::error::输入里没有 Bottreas.app" >&2; exit 1; }
actual="$(plutil -extract CFBundleShortVersionString raw "$WORK/in/Bottreas.app/Contents/Info.plist")"
[[ "$actual" == "$VERSION" ]] || { echo "::error::应用版本是 ${actual}，不是 $VERSION" >&2; exit 1; }

APP=""
if [[ -n "${MACOS_IDENTITY:-}" ]]; then
  sign_release
elif [[ "${REQUIRE_SIGNING:-false}" == true ]]; then
  echo "::error::要求正式签名，但没有设置 MACOS_IDENTITY" >&2
  exit 1
else
  sign_adhoc
  NAME="${NAME%.zip}-unsigned.zip"
fi
codesign --verify --deep --strict "$APP"

rm -f "$OUTPUT/$NAME"
# ditto 会保留软链接、权限和扩展属性；解压也要用 ditto -x -k。
ditto -c -k --keepParent "$APP" "$OUTPUT/$NAME"
(cd "$OUTPUT" && shasum -a 256 "$NAME" | tee "$NAME.sha256")
