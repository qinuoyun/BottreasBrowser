#!/usr/bin/env bash
# =============================================================================
# release.sh — BottreasBrowser 三平台全量发布脚本（macOS arm64、Windows x64、Linux x64）
# -----------------------------------------------------------------------------
# 复用 HOME（www.bottreas.com）的客户端发版闸门与阿里云 OSS（bottreas-update）：
#   1. 发布三平台 Chromium 160 内核包与 Ed25519 签名 manifest.json 至：
#        oss://bottreas-update/browser/kernel/
#   2. 构建并签名三平台 BottreasBrowser 安装包（每个安装包内置对应平台内核，装完即用）：
#        - macOS arm64: BottreasBrowser_<ver>_aarch64.dmg + BottreasBrowser.app.tar.gz(.sig)
#        - Windows x64: BottreasBrowser_<ver>_x64-setup.exe + BottreasBrowser_<ver>_x64-setup.nsis.zip(.sig)
#        - Linux x64:   BottreasBrowser_<ver>_amd64.deb(.sig)
#   3. 上传到 OSS：
#        更新包 -> oss://bottreas-update/browser/pro-client/<ver>/
#        安装包 -> oss://bottreas-update/browser/pro-client/
#   4. 登记 latest.json（与 linux.json）到 HOME：product=pro-client, oem=browser
#
# 用法：
#   scripts/release.sh 0.1.0 --kernels-dir /path/to/kernels [--notes "..."]
#   scripts/release.sh 0.1.0 --kernels-dir /path/to/kernels --dry-run
#   scripts/release.sh 0.1.0 --kernels-dir /path/to/kernels --no-linux
#   scripts/release.sh 0.1.0 --kernels-dir /path/to/kernels --add-linux
#   scripts/release.sh 0.1.0 --stage-only
#   scripts/release.sh 0.1.0 --kernels-only --kernels-dir /path/to/kernels
# =============================================================================
set -euo pipefail

ROOT="$(cd -P "$(dirname "$0")/.." && pwd -P)"
DESKTOP="$ROOT/apps/desktop"
TAURI="$DESKTOP/src-tauri"
CONF="$TAURI/tauri.conf.json"

PRODUCT="pro-client"
OEM="browser"
APP_NAME="BottreasBrowser"
KERNEL_VERSION="${KERNEL_VERSION:-160.0.8195.45}"
KERNEL_BUILD="${KERNEL_BUILD:-5}"
KERNEL_SEQ="${KERNEL_SEQ:-1}"
OSS_BUCKET="${OSS_BUCKET:-bottreas-update}"
OSS_REGION="${OSS_REGION:-cn-hangzhou}"
OSS_PROFILE="${OSS_PROFILE:-default}"
UPDATE_BASE="https://${OSS_BUCKET}.oss-${OSS_REGION}.aliyuncs.com"
HOME_BASE="${HOME_BASE:-https://www.bottreas.com}"
SIGN_KEY="${SIGN_KEY:-$HOME/.bottreas-keys/bottreas-updater.key}"
KERNEL_SIGN_KEY="${KERNEL_SIGN_KEY:-$HOME/.bottreas-keys/bottreas-browser-kernel.pem}"
HOME_DOTENV="${HOME_DOTENV:-/www/wwwroot/Home/.env}"
RELEASE_SSH_HOST="${RELEASE_SSH_HOST:-root@47.99.112.38}"
WIN_HOST="${WIN_HOST:-192.168.8.59}"
WIN_USER="${WIN_USER:-sean}"
LINUX_HOST="${LINUX_HOST:-user@192.168.8.43}"
LINUX_USER="${LINUX_USER:-user}"
LINUX_DIR="${LINUX_DIR:-/home/user/bottreas-browser-build}"
BOTTREAS_OS_DIR="${BOTTREAS_OS_DIR:-$HOME/code/BottreasOS}"
LINUX_ARCH="linux-x86_64"

log(){ echo -e "\033[1;36m[release]\033[0m $*"; }
warn(){ echo -e "\033[1;33m[warn]\033[0m $*"; }
die(){ echo -e "\033[1;31m[err]\033[0m $*" >&2; exit 1; }

VER=""; NOTES=""; DRY=0; KERNELS_DIR=""; STAGE_ONLY=0; NO_LINUX=0; ADD_LINUX=0; KERNELS_ONLY=0; NO_WIN=0; SKIP_MAC=0; SKIP_KERNELS=0; ALLOW_DIRTY=0
while [ $# -gt 0 ]; do
  case "$1" in
    --dry-run) DRY=1 ;;
    --notes) shift; NOTES="${1:-}" ;;
    --notes=*) NOTES="${1#--notes=}" ;;
    --kernels-dir) shift; KERNELS_DIR="${1:-}" ;;
    --kernels-dir=*) KERNELS_DIR="${1#--kernels-dir=}" ;;
    --stage-only) STAGE_ONLY=1 ;;
    --no-linux) NO_LINUX=1 ;;
    --no-win) NO_WIN=1 ;;
    --skip-mac) SKIP_MAC=1 ;;
    --skip-kernels) SKIP_KERNELS=1 ;;
    --add-linux) ADD_LINUX=1 ;;
    --kernels-only) KERNELS_ONLY=1 ;;
    --allow-dirty) ALLOW_DIRTY=1 ;;
    -h|--help) sed -n '2,26p' "$0"; exit 0 ;;
    -*) die "未知参数: $1" ;;
    *) VER="$1" ;;
  esac
  shift
done

[[ "$VER" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || die "请给出语义化版本号，如: scripts/release.sh 0.1.0"
[ -n "$NOTES" ] || NOTES="BottreasBrowser $VER 正式发布（内置 Chromium ${KERNEL_VERSION} 防关联指纹内核）"

U="$UPDATE_BASE/$OEM/$PRODUCT"
VU="$U/$VER"
KU="$UPDATE_BASE/$OEM/kernel"
DIST="$ROOT/dist-release/$VER"
mkdir -p "$DIST"

home_internal_token(){
  if [ -n "${HOME_INTERNAL_TOKEN:-}" ]; then echo "$HOME_INTERNAL_TOKEN"; return; fi
  [ -n "${RELEASE_SSH_HOST:-}" ] || { echo ""; return; }
  ssh -o BatchMode=yes "$RELEASE_SSH_HOST" \
    "grep -E '^INTERNAL_AUTH_TOKEN=' $HOME_DOTENV 2>/dev/null | head -1 | cut -d= -f2-" 2>/dev/null | tr -d '\r\n"'
}

stage_to_home(){
  local file="$1" arch="${2:-}" tok code
  tok="$(home_internal_token)"
  if [ -z "$tok" ]; then
    warn "未获取到 HOME_INTERNAL_TOKEN，跳过 HOME 登记。可用 --stage-only 补登记。"
    return 1
  fi
  code="$(jq -n --arg p "$PRODUCT" --arg o "$OEM" --arg a "$arch" --arg v "$VER" --slurpfile pl "$file" \
      '{product:$p,oem:$o,arch:$a,version:$v,payloadJson:$pl[0],operator:"release.sh"}' \
    | curl -s -o /tmp/_bb_stage_resp.$$ -w '%{http_code}' -X POST "$HOME_BASE/api/v1/internal/release/stage" \
        -H "X-Internal-Token: $tok" -H 'Content-Type: application/json' -d @-)"
  if [ "$code" = 200 ] && jq -e '.code == 0' /tmp/_bb_stage_resp.$$ >/dev/null 2>&1; then
    rm -f /tmp/_bb_stage_resp.$$
    log "✓ 已登记 HOME: $PRODUCT/$OEM${arch:+ [$arch]} v$VER"
    return 0
  fi
  warn "HOME 登记失败 (HTTP ${code:-?}): $(cat /tmp/_bb_stage_resp.$$ 2>/dev/null)"
  rm -f /tmp/_bb_stage_resp.$$
  return 1
}

oss_put(){
  local f="$1" dst="$2" chk="$3" code
  aliyun --profile "$OSS_PROFILE" oss cp "$f" "oss://$OSS_BUCKET/$dst" -f --region "$OSS_REGION" >/dev/null \
    || { warn "上传失败: $(basename "$f")"; return 1; }
  code="$(curl -s --retry 3 --retry-delay 2 --max-time 20 -o /dev/null -w '%{http_code}' -I "$chk")"
  echo "    $(basename "$f") -> HTTP $code"
  [ "$code" = 200 ]
}

if [ "$STAGE_ONLY" = 1 ]; then
  [ -f "$DIST/latest.json" ] || [ -f "$DIST/linux.json" ] || die "找不到 $DIST/latest.json"
  [ ! -f "$DIST/latest.json" ] || stage_to_home "$DIST/latest.json" || exit 1
  [ ! -f "$DIST/linux.json" ] || stage_to_home "$DIST/linux.json" "$LINUX_ARCH" || exit 1
  exit 0
fi

# ---------------- 发布三平台签名内核清单 ----------------
publish_kernels(){
  [ -n "$KERNELS_DIR" ] && [ -d "$KERNELS_DIR" ] || die "请用 --kernels-dir 指定包含三平台内核 zip 的目录"
  [ -f "$KERNEL_SIGN_KEY" ] || die "找不到内核清单签名私钥: $KERNEL_SIGN_KEY"

  local kstage="$DIST/kernel-stage"
  rm -rf "$kstage" && mkdir -p "$kstage"

  local plat pkg
  for plat in macos-arm64 windows-x64 linux-x64; do
    pkg="$(ls "$KERNELS_DIR"/bottreas-kernel-${KERNEL_VERSION}-${KERNEL_BUILD}-${plat}*.zip 2>/dev/null | head -1 || true)"
    [ -f "$pkg" ] || die "缺少 $plat 内核包 ($KERNELS_DIR/bottreas-kernel-${KERNEL_VERSION}-${KERNEL_BUILD}-${plat}*.zip)"
    cp "$pkg" "$kstage/bottreas-kernel-${KERNEL_VERSION}-${KERNEL_BUILD}-${plat}.zip"
  done

  log "生成并 Ed25519 签名内核清单 manifest.json (seq=$KERNEL_SEQ)"
  PYTHONPATH="$ROOT/kernel/scripts" python3 - "$kstage" "$KERNEL_VERSION" "$KERNEL_BUILD" "$KERNEL_SEQ" "$KU" "$KERNEL_SIGN_KEY" "$DIST/kernel-manifest.json" <<'PY'
import datetime, pathlib, sys
from bottreas_kernel import manifest

kstage = pathlib.Path(sys.argv[1])
version = sys.argv[2]
build = int(sys.argv[3])
seq = int(sys.argv[4])
base_url = sys.argv[5]
priv_path = pathlib.Path(sys.argv[6])
out_path = pathlib.Path(sys.argv[7])

entries = []
for plat in ("macos-arm64", "windows-x64", "linux-x64"):
    pkg = kstage / f"bottreas-kernel-{version}-{build}-{plat}.zip"
    entries.append(manifest.entry(pkg, version, build, plat, base_url))

now = datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
payload = manifest.create(entries, seq, now)
key = manifest.load_private(priv_path.read_bytes())
envelope = manifest.sign(payload, [key])
# 本地立即验签自检
manifest.verify(envelope, [manifest.public_bytes(key)], min_sequence=seq)
out_path.write_bytes(envelope)
print(f"Signed kernel manifest OK: key_id={manifest.key_id(manifest.public_bytes(key))}, kernels={len(entries)}")
PY

  if [ "$DRY" = 1 ]; then
    log "--dry-run: 跳过上传内核与 manifest.json"
    return 0
  fi

  log "上传三平台内核包与 manifest.json 到 OSS ($KU/)"
  for plat in macos-arm64 windows-x64 linux-x64; do
    local name="bottreas-kernel-${KERNEL_VERSION}-${KERNEL_BUILD}-${plat}.zip"
    oss_put "$kstage/$name" "$OEM/kernel/$name" "$KU/$name" || die "上传内核失败: $name"
  done
  oss_put "$DIST/kernel-manifest.json" "$OEM/kernel/manifest.json" "$KU/manifest.json" || die "上传内核 manifest.json 失败"
  rm -rf "$kstage"
}

if [ "$KERNELS_ONLY" = 1 ]; then
  publish_kernels
  log "✅ 三平台内核与签名 manifest.json 已发布：$KU/manifest.json"
  exit 0
fi

# ---------------- 前置检查 ----------------
for t in jq curl npm cargo rustup zip python3; do command -v "$t" >/dev/null || die "缺少命令: $t"; done
[ -f "$SIGN_KEY" ] || die "找不到 updater 签名私钥: $SIGN_KEY"
[ "$DRY" = 1 ] || command -v aliyun >/dev/null || die "缺少 aliyun CLI"
[ -n "$KERNELS_DIR" ] && [ -d "$KERNELS_DIR" ] || die "请用 --kernels-dir 指定包含三平台内核 zip 的目录"

if [ "$ALLOW_DIRTY" != 1 ] && [ "$DRY" != 1 ]; then
  dirty="$(git -C "$ROOT" status --porcelain --untracked-files=no \
    | grep -vE '(Cargo\.(toml|lock)|apps/desktop/(package\.json|src-tauri/tauri\.conf\.json))$' || true)"
  [ -z "$dirty" ] || die "工作区有未提交改动，请先提交或使用干净 worktree：\n$dirty"
fi

# 写入版本号
log "同步版本号 → $VER"
tmp="$(mktemp)"
jq --arg v "$VER" '.version=$v' "$CONF" > "$tmp" && mv "$tmp" "$CONF"
jq --arg v "$VER" '.version=$v' "$DESKTOP/package.json" > "$tmp" && mv "$tmp" "$DESKTOP/package.json"
perl -0pi -e "s/^version = \"[^\"]*\"/version = \"$VER\"/m" "$ROOT/Cargo.toml"

# ---------------- Linux 构建函数 ----------------
LDEB="${APP_NAME}_${VER}_amd64.deb"
build_linux(){
  local lpkg
  lpkg="$(ls "$KERNELS_DIR"/bottreas-kernel-${KERNEL_VERSION}-${KERNEL_BUILD}-linux-x64*.zip 2>/dev/null | head -1 || true)"
  [ -f "$lpkg" ] || die "缺少 Linux 内核包"
  [ -f "$BOTTREAS_OS_DIR/packaging/desktop/build-app-deb.sh" ] || die "找不到 $BOTTREAS_OS_DIR/packaging/desktop/build-app-deb.sh"

  local lssh="ssh -o BatchMode=yes -o ConnectTimeout=10 -o ServerAliveInterval=20 -o ServerAliveCountMax=30"
  $lssh "$LINUX_HOST" "command -v dpkg-deb >/dev/null && [ -x /home/$LINUX_USER/.cargo/bin/cargo ]" 2>/dev/null \
    || die "Linux 构建机 $LINUX_HOST 不可用（需免密 ssh、dpkg-deb 及 $LINUX_USER 的 cargo）"

  log "构建 Linux ($LINUX_HOST)"
  ( cd "$DESKTOP" && npm run build >/tmp/bb-linux-vite.log 2>&1 ) || { tail -30 /tmp/bb-linux-vite.log; die "前端构建失败"; }

  local vendor="$ROOT/dist-release/.linux-vendor"
  ( cd "$ROOT" && cargo vendor --quiet "$vendor" >/dev/null ) || die "cargo vendor 失败"

  $lssh "$LINUX_HOST" "mkdir -p '$LINUX_DIR/.cargo' '$LINUX_DIR/out' '$LINUX_DIR/.tmp'" || die "连接 Linux 构建机失败"
  rsync -a --delete -e "$lssh" \
    --exclude target --exclude node_modules --exclude dist-release --exclude .git \
    --exclude apps/desktop/src-tauri/resources/kernel \
    "$ROOT/" "$LINUX_HOST:$LINUX_DIR/ws/" || die "同步源码到 Linux 构建机失败"
  rsync -a --delete -e "$lssh" "$vendor/" "$LINUX_HOST:$LINUX_DIR/vendor/" || die "同步 Rust 依赖失败"
  rsync -a -e "$lssh" "$BOTTREAS_OS_DIR/packaging/desktop/build-app-deb.sh" "$lpkg" "$LINUX_HOST:$LINUX_DIR/" || die "同步打包脚本与内核失败"

  $lssh "$LINUX_HOST" "mkdir -p '$LINUX_DIR/ws/.cargo' && cat > '$LINUX_DIR/ws/.cargo/config.toml'" <<CARGO
[source.crates-io]
replace-with = "vendored-sources"

[source.vendored-sources]
directory = "$LINUX_DIR/vendor"
CARGO

  local kname="$(basename "$lpkg")"
  $lssh "$LINUX_HOST" "cd '$LINUX_DIR' && rm -rf out .tmp && mkdir -p out .tmp \
    && if [ \"\$(id -u)\" = 0 ]; then \
         chown -R $LINUX_USER: '$LINUX_DIR' \
         && runuser -u $LINUX_USER -- env PATH=/home/$LINUX_USER/.cargo/bin:/usr/bin:/bin TMPDIR='$LINUX_DIR/.tmp' \
            bash ws/scripts/package-linux-app.sh ws out build-app-deb.sh '$LINUX_DIR/$kname' > build.log 2>&1; \
       else \
         env PATH=\"\$HOME/.cargo/bin:/home/$LINUX_USER/.cargo/bin:/usr/bin:/bin\" TMPDIR='$LINUX_DIR/.tmp' \
            bash ws/scripts/package-linux-app.sh ws out build-app-deb.sh '$LINUX_DIR/$kname' > build.log 2>&1; \
       fi \
    || { grep -v '^ *Compiling' build.log | tail -40; exit 1; }" \
    || die "Linux 构建失败（详见 $LINUX_HOST:$LINUX_DIR/build.log）"

  scp -q -o BatchMode=yes "$LINUX_HOST:$LINUX_DIR/out/$LDEB" "$DIST/$LDEB" || die "取回 Linux deb 失败"
  ( cd "$DESKTOP" && pw="${TAURI_SIGNING_PRIVATE_KEY_PASSWORD:-}" \
    && unset TAURI_SIGNING_PRIVATE_KEY TAURI_SIGNING_PRIVATE_KEY_PASSWORD \
    && npx tauri signer sign -f "$SIGN_KEY" -p "$pw" "$DIST/$LDEB" >/dev/null ) \
    || die "Linux deb 签名失败"

  jq -n --arg v "$VER" --arg n "$NOTES" --arg d "$(date -u +%Y-%m-%dT%H:%M:%SZ)" --arg u "$U/$LDEB" \
    '{version:$v,notes:$n,pub_date:$d,platforms:{"linux-x86_64":{signature:"",url:$u}}}' > "$DIST/linux.json"
  log "✓ Linux 安装包就绪: $DIST/$LDEB"
}

add_linux_to_latest(){
  jq --arg s "$(cat "$DIST/$LDEB.sig")" --arg u "$U/$LDEB" \
    '.platforms["linux-x86_64"]={signature:$s,url:$u}' "$DIST/latest.json" > "$DIST/lm" && mv "$DIST/lm" "$DIST/latest.json"
}

if [ "$ADD_LINUX" = 1 ]; then
  build_linux
  if [ "$DRY" = 1 ]; then
    jq . "$DIST/linux.json"; exit 0
  fi
  oss_put "$DIST/$LDEB" "$OEM/$PRODUCT/$LDEB" "$U/$LDEB" || die "上传 Linux deb 失败"
  stage_to_home "$DIST/linux.json" "$LINUX_ARCH" || die "登记 Linux 清单失败"
  if [ -f "$DIST/latest.json" ]; then
    add_linux_to_latest
    aliyun --profile "$OSS_PROFILE" oss cp "$DIST/latest.json" "oss://$OSS_BUCKET/$OEM/$PRODUCT/$VER/latest.json" -f --region "$OSS_REGION" >/dev/null || true
    stage_to_home "$DIST/latest.json" || die "重新登记 latest.json 失败"
  fi
  log "✅ Linux deb 已补发并登记 HOME"
  exit 0
fi

# ---------------- 1. 发布三平台签名内核清单 ----------------
if [ "$SKIP_KERNELS" != 1 ]; then
  publish_kernels
else
  log "--skip-kernels: 跳过重复上传三平台内核与 manifest.json"
fi

# ---------------- 2. 构建 macOS arm64（内置 macOS Build 5 内核） ----------------
if [ -z "${APPLE_SIGNING_IDENTITY:-}" ]; then
  APPLE_SIGNING_IDENTITY="$(security find-identity -v -p codesigning 2>/dev/null | sed -n 's/.*"\(Developer ID Application:[^"]*\)".*/\1/p' | head -1 || true)"
fi
export APPLE_SIGNING_IDENTITY
export TAURI_SIGNING_PRIVATE_KEY="$SIGN_KEY"
export TAURI_SIGNING_PRIVATE_KEY_PASSWORD="${TAURI_SIGNING_PRIVATE_KEY_PASSWORD:-}"

if [ "$SKIP_MAC" != 1 ]; then
jq -n --arg v "$VER" --arg n "$NOTES" --arg d "$(date -u +%Y-%m-%dT%H:%M:%SZ)" \
  '{version:$v,notes:$n,pub_date:$d,platforms:{}}' > "$DIST/latest.json"

MPKG="$(ls "$KERNELS_DIR"/bottreas-kernel-${KERNEL_VERSION}-${KERNEL_BUILD}-macos-arm64*.zip 2>/dev/null | head -1 || true)"
[ -f "$MPKG" ] || die "缺少 macOS arm64 内核包"

log "解包并内置 macOS arm64 内核: $(basename "$MPKG")"
rm -rf "$TAURI/resources/kernel" && mkdir -p "$TAURI/resources/kernel"
ditto -x -k "$MPKG" "$TAURI/resources/kernel"
chmod -R u+w "$TAURI/resources/kernel"
xattr -cr "$TAURI/resources/kernel" 2>/dev/null || true
[ -f "$TAURI/resources/kernel/Bottreas.app/Contents/MacOS/Bottreas" ] || die "macOS 内核解包结构异常"

log "构建 macOS arm64 (.app / .dmg / .app.tar.gz)"
chmod -R u+w "$ROOT/target/aarch64-apple-darwin/release/kernel" "$ROOT/target/aarch64-apple-darwin/release/bundle" 2>/dev/null || true
rm -rf "$ROOT/target/aarch64-apple-darwin/release/kernel" "$ROOT/target/aarch64-apple-darwin/release/bundle"
cat > /tmp/bb-mac-bundle.json <<'JSON'
{"bundle":{"resources":{"resources/kernel/":"kernel/"}}}
JSON
( cd "$DESKTOP" && npm run build && CARGO_PROFILE_RELEASE_BUILD_OVERRIDE_OPT_LEVEL=0 CARGO_PROFILE_RELEASE_BUILD_OVERRIDE_DEBUG=true npx tauri build --target aarch64-apple-darwin --bundles app,dmg --config /tmp/bb-mac-bundle.json ) \
  || die "macOS arm64 构建失败"
rm -rf "$TAURI/resources/kernel" /tmp/bb-mac-bundle.json

BDIR="$ROOT/target/aarch64-apple-darwin/release/bundle"
TAR="$(ls "$BDIR"/macos/*.app.tar.gz 2>/dev/null | head -1)"
SIG="$(ls "$BDIR"/macos/*.app.tar.gz.sig 2>/dev/null | head -1)"
DMG="$(ls "$BDIR"/dmg/*.dmg 2>/dev/null | head -1)"
[ -f "$TAR" ] && [ -f "$SIG" ] && [ -f "$DMG" ] || die "macOS 产物不完整"
cp "$TAR" "$DIST/${APP_NAME}.app.tar.gz"
cp "$SIG" "$DIST/${APP_NAME}.app.tar.gz.sig"
cp "$DMG" "$DIST/${APP_NAME}_${VER}_aarch64.dmg"
jq --arg s "$(cat "$SIG")" --arg u "$VU/${APP_NAME}.app.tar.gz" \
  '.platforms["darwin-aarch64"]={signature:$s,url:$u}' "$DIST/latest.json" > "$DIST/lm" && mv "$DIST/lm" "$DIST/latest.json"
log "✓ macOS arm64 产物就绪: $(ls -lh "$DIST/${APP_NAME}_${VER}_aarch64.dmg" | awk '{print $5, $9}')"
else
  log "--skip-mac: 复用已有 $DIST/latest.json 与 macOS 产物"
  [ -f "$DIST/latest.json" ] || die "--skip-mac 需要先有 $DIST/latest.json"
fi

# ---------------- 3. 远程构建 Windows x64（内置 Windows Build 5 内核） ----------------
WEXE="${APP_NAME}_${VER}_x64-setup.exe"
WZIP="${APP_NAME}_${VER}_x64-setup.nsis.zip"
if [ "$NO_WIN" != 1 ]; then
  WPKG="$(ls "$KERNELS_DIR"/bottreas-kernel-${KERNEL_VERSION}-${KERNEL_BUILD}-windows-x64*.zip 2>/dev/null | head -1 || true)"
  [ -f "$WPKG" ] || die "缺少 Windows x64 内核包"

  SSHP="-o BatchMode=yes -o ConnectTimeout=10 -o ServerAliveInterval=20 -o ServerAliveCountMax=30 -o TCPKeepAlive=yes"
  WSSH(){ ssh $SSHP "$WIN_USER@$WIN_HOST" "$@"; }
  WSCP(){ scp $SSHP "$@"; }

  log "远程构建 Windows x64 ($WIN_USER@$WIN_HOST)"
  ( cd "$DESKTOP" && TAURI_ENV_PLATFORM=windows npm run build >/tmp/bb-win-vite.log 2>&1 ) || { tail -30 /tmp/bb-win-vite.log; die "Windows 前端构建失败"; }
  COPYFILE_DISABLE=1 tar czf /tmp/bb-win-src.tgz -C "$ROOT" \
    --exclude=target --exclude=node_modules --exclude=dist-release --exclude=.git \
    --exclude=apps/desktop/src-tauri/resources/kernel .

  cat > /tmp/bb-winbuild.cmd <<'WCMD'
@echo off
setlocal enableextensions
set VER=%1
set KZIP=%2
set KMETA=%3
set CARGO_TARGET_DIR=%USERPROFILE%\bb-target
set NSIS=%CARGO_TARGET_DIR%\x86_64-pc-windows-msvc\release\bundle\nsis
set WEXE=BottreasBrowser_%VER%_x64-setup.exe
cd /d %USERPROFILE%
if not exist bb-target if exist bb-build\target move bb-build\target bb-target >nul
if exist bb-build rmdir /s /q bb-build
mkdir bb-build
tar -xzf bb-win-src.tgz -C bb-build || (echo EXTRACT-FAIL & exit /b 11)
mkdir bb-build\apps\desktop\src-tauri\resources\kernel
copy /y "%USERPROFILE%\%KZIP%" "bb-build\apps\desktop\src-tauri\resources\kernel\bottreas-kernel-bundle.zip" >nul || (echo KERNEL-COPY-FAIL & exit /b 12)
echo %KMETA%> "bb-build\apps\desktop\src-tauri\resources\kernel\bottreas-kernel-bundle.meta"
cd /d %USERPROFILE%\bb-build\apps\desktop
if not exist dist\index.html (echo DIST-MISSING & exit /b 13)
if exist package-lock.json del /f /q package-lock.json
call npm.cmd install --no-save --no-package-lock @tauri-apps/cli@2.13.1 --registry=https://registry.npmmirror.com
if errorlevel 1 (
  call npm.cmd install --no-save --no-package-lock @tauri-apps/cli@2.13.1 --registry=https://registry.npmjs.org || (echo TAURI-CLI-INSTALL-FAIL & exit /b 14)
)
echo {"build":{"beforeBuildCommand":""},"bundle":{"createUpdaterArtifacts":false,"resources":{"resources/kernel/":"kernel/"},"windows":{"nsis":{"compression":"none"}}}} > win-bundle.json
call node_modules\.bin\tauri.CMD build --config win-bundle.json --target x86_64-pc-windows-msvc --bundles nsis
if not exist "%NSIS%\*-setup.exe" (echo NO-SETUP-EXE & exit /b 16)
for %%F in ("%NSIS%\*-setup.exe") do copy /y "%%F" "%USERPROFILE%\%WEXE%"
if not exist "%USERPROFILE%\%WEXE%" (echo COPY-FAIL & exit /b 18)
echo WINBUILD-OK
exit /b 0
WCMD

  WKNAME="$(basename "$WPKG")"
  WSCP /tmp/bb-win-src.tgz "$WIN_USER@$WIN_HOST:bb-win-src.tgz" || die "上传源码到 Windows 失败"
  WSCP /tmp/bb-winbuild.cmd "$WIN_USER@$WIN_HOST:bb-winbuild.cmd" || die "上传构建脚本到 Windows 失败"
  WSSH "if not exist %USERPROFILE%\\$WKNAME exit /b 1" 2>/dev/null || WSCP "$WPKG" "$WIN_USER@$WIN_HOST:$WKNAME" || die "上传 Windows 内核包失败"
  WSSH "bb-winbuild.cmd $VER $WKNAME ${KERNEL_VERSION}-${KERNEL_BUILD}" || die "Windows 构建失败"
  WSCP "$WIN_USER@$WIN_HOST:$WEXE" "$DIST/$WEXE" || die "取回 Windows 安装包失败"
  rm -f /tmp/bb-win-src.tgz /tmp/bb-winbuild.cmd

  ( cd "$DIST" && rm -f "$WZIP" && zip -0 -j -X "$WZIP" "$WEXE" >/dev/null ) || die "打包 Windows 更新 zip 失败"
  ( cd "$DESKTOP" && pw="${TAURI_SIGNING_PRIVATE_KEY_PASSWORD:-}" \
    && unset TAURI_SIGNING_PRIVATE_KEY TAURI_SIGNING_PRIVATE_KEY_PASSWORD \
    && npx tauri signer sign -f "$SIGN_KEY" -p "$pw" "$DIST/$WZIP" >/dev/null ) \
    || die "Windows 更新包签名失败"
  jq --arg s "$(cat "$DIST/$WZIP.sig")" --arg u "$VU/$WZIP" \
    '.platforms["windows-x86_64"]={signature:$s,url:$u}' "$DIST/latest.json" > "$DIST/lm" && mv "$DIST/lm" "$DIST/latest.json"
  log "✓ Windows x64 产物就绪: $(ls -lh "$DIST/$WEXE" | awk '{print $5, $9}')"
fi

# ---------------- 4. 构建 Linux x64（内置 Linux Build 5 内核） ----------------
if [ "$NO_LINUX" != 1 ]; then
  build_linux
  add_linux_to_latest
else
  warn "--no-linux: 跳过 Linux 构建"
fi

log "产物汇总 ($DIST):"
ls -lh "$DIST"

if [ "$DRY" = 1 ]; then
  log "--dry-run: 不上传 OSS、不登记 HOME。latest.json:"
  jq . "$DIST/latest.json"
  exit 0
fi

# ---------------- 5. 上传 OSS ----------------
log "上传客户端安装包与更新包到 OSS"
allok=1
for f in "$DIST"/*; do
  b="$(basename "$f")"
  case "$b" in latest.json|linux.json|kernel-manifest.json|*.sig|kernel-stage) continue ;; esac
  [ -f "$f" ] || continue
  case "$b" in
    *.dmg|*-setup.exe|*.deb) dst="$OEM/$PRODUCT/$b"; chk="$U/$b" ;;
    *)                       dst="$OEM/$PRODUCT/$VER/$b"; chk="$VU/$b" ;;
  esac
  oss_put "$f" "$dst" "$chk" || allok=0
done
[ "$allok" = 1 ] || die "有文件上传 OSS 失败，中止 HOME 登记"
aliyun --profile "$OSS_PROFILE" oss cp "$DIST/latest.json" "oss://$OSS_BUCKET/$OEM/$PRODUCT/$VER/latest.json" -f --region "$OSS_REGION" >/dev/null || true

# ---------------- 6. 登记 HOME ----------------
stage_to_home "$DIST/latest.json" || true
[ ! -f "$DIST/linux.json" ] || stage_to_home "$DIST/linux.json" "$LINUX_ARCH" || true

cat <<EOF

✅ BottreasBrowser v$VER 构建、上传与 HOME 登记完成！
   内核清单：$KU/manifest.json
   客户端更新源：$HOME_BASE/api/v1/update/$OEM/$PRODUCT/latest.json
   下一步：在 HOME 管理后台【发版管理】找到 pro-client / browser，将 v$VER 点击「发布」即可全量生效。
EOF
