#!/usr/bin/env bash
# =============================================================================
# package-linux-app.sh — 把 BottreasBrowser 打成 BottreasOS 的 .app 应用包（及分发 deb）
# -----------------------------------------------------------------------------
# 用法（在工作区根目录运行，或由 scripts/release.sh 在 Linux 构建机上调用）：
#   scripts/package-linux-app.sh <workspace 根目录> <输出目录> [build-app-deb.sh 路径] [linux 内核 zip 路径]
# =============================================================================
set -euo pipefail

WS=$(realpath "${1:?用法: package-linux-app.sh <workspace 根目录> <输出目录> [build-app-deb.sh] [kernel.zip]}")
OUT=$(realpath -m "${2:?缺少输出目录}")
APPDEB=${3:-}
KERNEL_ZIP=${4:-}

SRC="$WS/apps/desktop/src-tauri"
TRIPLE=$(gcc -dumpmachine) # x86_64-linux-gnu
SYSLIB=/usr/lib/$TRIPLE
VERSION=$(python3 -c 'import json,sys;print(json.load(open(sys.argv[1]))["version"])' "$SRC/tauri.conf.json")
IDENT=$(python3 -c 'import json,sys;print(json.load(open(sys.argv[1]))["identifier"])' "$SRC/tauri.conf.json")
NAME=BottreasBrowser
APP="$OUT/$NAME.app"
USR="$APP/usr"

log(){ echo -e "\033[1;36m[linux-app]\033[0m $*"; }
die(){ echo -e "\033[1;31m[err]\033[0m $*" >&2; exit 1; }

[ -f "$WS/apps/desktop/dist/index.html" ] || die "缺少前端产物 apps/desktop/dist/：请先构建前端"

log "编译 Release ($VERSION)"
(cd "$WS" && cargo build --release -p bottreas-desktop --features tauri/custom-protocol)
BIN="$WS/target/release/bottreas-browser"
[ -x "$BIN" ] || die "没有找到 $BIN"

log "组装 $APP"
rm -rf "$APP"
mkdir -p "$USR/bin" "$USR/lib" "$APP/bin"
install -m755 "$BIN" "$USR/bin/bottreas-browser"
strip --strip-debug "$USR/bin/bottreas-browser"

# WebKit 辅助进程
WKDIR=$SYSLIB/webkit2gtk-4.1
[ -d "$WKDIR" ] || die "没有 $WKDIR，请安装 libwebkit2gtk-4.1-0"
mkdir -p "$USR/lib/$TRIPLE"
cp -a "$WKDIR" "$USR/lib/$TRIPLE/"
rm -f "$USR/lib/$TRIPLE/webkit2gtk-4.1/MiniBrowser"

# GIO 模块（TLS 必需）
mkdir -p "$USR/lib/gio/modules"
cp -a "$SYSLIB"/gio/modules/*.so "$USR/lib/gio/modules/" 2>/dev/null || true
[ -f "$USR/lib/gio/modules/libgiognutls.so" ] || die "缺少 libgiognutls.so，请安装 glib-networking"

# gdk-pixbuf 加载器
mkdir -p "$USR/lib/gdk-pixbuf-2.0"
cp -a "$SYSLIB/gdk-pixbuf-2.0/2.10.0/loaders" "$USR/lib/gdk-pixbuf-2.0/"
install -m755 "$SYSLIB/gdk-pixbuf-2.0/gdk-pixbuf-query-loaders" "$USR/bin/gdk-pixbuf-query-loaders"

# GSettings schema
mkdir -p "$USR/share/glib-2.0/schemas"
cp /usr/share/glib-2.0/schemas/org.gtk.Settings.*.gschema.xml "$USR/share/glib-2.0/schemas/"
glib-compile-schemas "$USR/share/glib-2.0/schemas"

EXCLUDE_RE='^(ld-linux.*|libc\.so.*|libm\.so.*|libdl\.so.*|libpthread\.so.*|librt\.so.*|libresolv\.so.*|libutil\.so.*|libanl\.so.*|libnsl\.so.*|libBrokenLocale\.so.*|libmvec\.so.*|libGL\.so.*|libGLX\.so.*|libGLdispatch\.so.*|libOpenGL\.so.*|libEGL\.so.*|libGLESv.*|libgbm\.so.*|libdrm\.so.*|libva\.so.*|libvdpau\.so.*|libnvidia.*|libcuda\.so.*|libxcb-dri.*|libfontconfig\.so.*|libfreetype\.so.*|libasound\.so.*|libpulse\.so.*|libpipewire.*|libgcc_s\.so.*|libstdc\+\+\.so.*|libz\.so.*|libexpat\.so.*|libudev\.so.*|libsystemd\.so.*|libdbus-1\.so.*|libX11\.so.*|libX11-xcb\.so.*|libxcb\.so.*|libwayland-client\.so.*|libwayland-server\.so.*|libwayland-egl\.so.*|libwayland-cursor\.so.*)$'

elf_files() {
  find "$USR" -type f \( -perm -u+x -o -name '*.so*' \) -print0 | while IFS= read -r -d '' f; do
    if file -b "$f" | grep -q '^ELF'; then printf '%s\n' "$f"; fi
  done
}

log "收集依赖库"
declare -A SEEN=()
changed=1
while [ $changed -eq 1 ]; do
  changed=0
  while IFS= read -r f; do
    while read -r soname path; do
      [ -n "$path" ] && [ -f "$path" ] || continue
      [[ "$soname" =~ $EXCLUDE_RE ]] && continue
      [ -n "${SEEN[$soname]:-}" ] && continue
      SEEN[$soname]=1
      if [ ! -e "$USR/lib/$soname" ]; then
        cp -L "$path" "$USR/lib/$soname"
        chmod 644 "$USR/lib/$soname"
        changed=1
      fi
    done < <(ldd "$f" 2>/dev/null | awk '/=> \//{print $1, $3}')
  done < <(elf_files)
done
log "已收集 ${#SEEN[@]} 个库"

WK_SO=$(ls "$USR"/lib/libwebkit2gtk-4.1.so.* | head -1)
python3 - "$WK_SO" "$SYSLIB/webkit2gtk-4.1" <<'PY'
import sys
p, old = sys.argv[1], sys.argv[2].encode()
new = b"././" + old[len(b"/usr"):]
assert old.startswith(b"/usr/") and len(new) == len(old)
data = open(p, "rb").read()
n = data.count(old)
if n == 0:
    sys.exit("libwebkit 里没有找到辅助进程路径 %s" % old.decode())
open(p, "wb").write(data.replace(old, new))
print("  libwebkit: 替换辅助进程路径 %d 处" % n)
PY

log "设置 RPATH"
while IFS= read -r f; do
  dir=$(dirname "$f")
  rel=$(python3 -c 'import os,sys;print(os.path.relpath(sys.argv[1],sys.argv[2]))' "$USR/lib" "$dir")
  if [ "$rel" = "." ]; then rp='$ORIGIN'; else rp="\$ORIGIN/$rel"; fi
  if readelf -d "$f" 2>/dev/null | grep -q NEEDED; then
    patchelf --set-rpath "$rp" "$f"
  fi
done < <(elf_files)

# 依赖自检（在解包 Chromium 内核前执行，避免干扰内核自带二进制）
log "依赖自检"
missing=0
while IFS= read -r f; do
  while read -r soname; do
    [[ "$soname" =~ $EXCLUDE_RE ]] && continue
    [ -e "$USR/lib/$soname" ] && continue
    echo "  缺库: $soname  (被 ${f#$APP/} 需要)"; missing=1
  done < <(readelf -d "$f" 2>/dev/null | sed -n 's/.*Shared library: \[\(.*\)\]/\1/p')
done < <(elf_files)
[ $missing -eq 0 ] || die "有依赖库没有打进包"

# 内置 Chromium 160 Linux 内核到 $USR/lib/kernel/（kernel.rs 会自动从 ../lib/kernel/bottreas-kernel/chrome 发现）
if [ -n "$KERNEL_ZIP" ]; then
  [ -f "$KERNEL_ZIP" ] || die "找不到 Linux 内核包: $KERNEL_ZIP"
  log "内置 Linux 内核: $(basename "$KERNEL_ZIP")"
  mkdir -p "$USR/lib/kernel"
  unzip -q "$KERNEL_ZIP" -d "$USR/lib/kernel"
  [ -x "$USR/lib/kernel/bottreas-kernel/chrome" ] || chmod +x "$USR/lib/kernel/bottreas-kernel/chrome" "$USR/lib/kernel/bottreas-kernel/chrome_crashpad_handler" 2>/dev/null || true
  [ -f "$USR/lib/kernel/bottreas-kernel/chrome" ] || die "内置内核包结构异常：缺少 bottreas-kernel/chrome"
fi

cat > "$APP/bin/bottreas-browser" <<'SH'
#!/bin/sh
set -eu
self=$(readlink -f "$0")
app=$(cd "$(dirname "$self")/.." && pwd)
usr="$app/usr"
cache="${XDG_CACHE_HOME:-$HOME/.cache}/BottreasBrowser"
mkdir -p "$cache"

export GIO_MODULE_DIR="$usr/lib/gio/modules"
export GSETTINGS_SCHEMA_DIR="$usr/share/glib-2.0/schemas"

loaders="$cache/pixbuf-loaders.cache"
stamp="$usr $(stat -c %Y "$usr/bin/bottreas-browser" 2>/dev/null || echo 0)"
if [ ! -s "$loaders" ] || [ "$(cat "$loaders.stamp" 2>/dev/null)" != "$stamp" ]; then
    "$usr/bin/gdk-pixbuf-query-loaders" "$usr"/lib/gdk-pixbuf-2.0/loaders/*.so > "$loaders.tmp" 2>/dev/null \
        && mv "$loaders.tmp" "$loaders" && printf '%s' "$stamp" > "$loaders.stamp"
fi
[ -s "$loaders" ] && export GDK_PIXBUF_MODULE_FILE="$loaders"

cd "$usr"
exec "$usr/bin/bottreas-browser" "$@"
SH
chmod 755 "$APP/bin/bottreas-browser"

ICON_PNG="$SRC/icons/icon.png"
[ -f "$ICON_PNG" ] || die "缺少 $ICON_PNG"
python3 - "$ICON_PNG" "$APP/icon.svg" <<'PY'
import base64, sys
data = base64.b64encode(open(sys.argv[1], "rb").read()).decode()
svg = ('<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" '
       'width="1024" height="1024" viewBox="0 0 1024 1024">'
       '<image width="1024" height="1024" xlink:href="data:image/png;base64,%s"/></svg>\n' % data)
open(sys.argv[2], "w").write(svg)
PY

python3 - "$APP/app.json" "$IDENT" "$VERSION" <<'PY'
import json, sys
path, ident, ver = sys.argv[1:4]
m = {
    "id": ident,
    "name": "BottreasBrowser",
    "version": ver,
    "exec": "bin/bottreas-browser",
    "icon": "icon.svg",
    "comment": "通用防关联指纹浏览器",
    "genericName": "Anti-Detect Browser",
    "categories": ["Network", "WebBrowser"],
    "keywords": ["browser", "fingerprint", "浏览器", "指纹浏览器", "Bottreas"],
    "startupWMClass": "bottreas-browser",
}
with open(path, "w", encoding="utf-8") as f:
    json.dump(m, f, ensure_ascii=False, indent=2)
    f.write("\n")
PY

mapfile -t EXECS < <(find "$APP" -type f -perm -u+x ! -name '*.so' ! -name '*.so.*')
find "$APP" -type d -exec chmod 755 {} +
find "$APP" -type f -exec chmod 644 {} +
chmod 755 "${EXECS[@]}"

du -sh "$APP"
log "完成: $APP"

if [ -n "$APPDEB" ]; then
  log "生成分发 deb"
  sh "$APPDEB" "$APP" "$OUT"
  ls -lh "$OUT"/*.deb
fi
