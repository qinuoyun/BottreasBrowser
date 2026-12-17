#!/usr/bin/env bash
# 取源码、打补丁、编译 Bottreas 内核。每个命令是 CI 一段任务里的一步，
# 由 .github/workflows/kernel-platform.yml 调用：
#
#   prepare                 选定 Xcode 或工作盘，清理托管机磁盘
#   fetch                   取源码、打补丁、生成构建文件（第一段）
#   check-state             核对下载的编译树，不完整就删掉，供工作流重新下载
#   restore                 还原上一段打包的编译树（后续各段）
#   update-patches          把还原的编译树更新到现在的补丁，只改写有变化的文件
#   build                   运行 ninja，到时间就停
#   package                 取出未签名的产物，交给 sign-macos.sh、
#                           sign-windows.sh 或 package-linux.sh
#   save                    打包编译树，交给下一段
#   drop-artifacts <名称>    删除本次运行的一个中间产物
#
# 环境变量：
#   PLATFORM             macos-arm64、windows-x64 或 linux-x64，必填
#   GOOGLE_API_KEY       可空；安全浏览等服务需要
#   GN_ARGS_EXTRA        临时追加或覆盖的 GN 参数，分号分隔
#   REQUIRE_BRANDING     为 true 时，缺少 Bottreas 图标就失败
#   XCODE_VERSION        macOS 上使用的 Xcode
#   JOB_START            本段开始的时间戳，build 必填
#   BUILD_UNTIL_MINUTE   开始多少分钟后停止编译，默认 300
#   BOTTREAS_WORK        工作目录；每一段必须相同，构建文件里有绝对路径
#
# 分段接力、看门狗和托管机处理改自 bottreas-cef 的 scripts/cef-build.sh（MIT，
# 见 kernel/THIRD_PARTY_NOTICES.md）。兼容 macOS 的 bash 3.2 和 Windows 的 Git Bash。
set -euo pipefail

PLATFORM="${PLATFORM:?需要设置 PLATFORM：macos-arm64、windows-x64 或 linux-x64}"
KERNEL_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
VERSION="$(tr -d '[:space:]' < "$KERNEL_DIR/VERSION")"

IS_WINDOWS=false IS_LINUX=false
case "$PLATFORM" in
  macos-arm64)
    PY=python3 GCLIENT=gclient GN=buildtools/mac/gn
    TARGETS=(chrome chrome/installer/mac)
    WORK="${BOTTREAS_WORK:-$HOME/bottreas}"
    ;;
  windows-x64)
    IS_WINDOWS=true
    PY=python GCLIENT=gclient.bat GN=buildtools/win/gn.exe
    TARGETS=(chrome/installer/mini_installer:mini_installer_archive)
    # 短路径，避开 Windows 的 260 字符限制。
    WORK="${BOTTREAS_WORK:-/c/b}"
    ;;
  linux-x64)
    IS_LINUX=true
    PY=python3 GCLIENT=gclient GN=buildtools/linux64/gn
    # installer_deps 会编译安装包里的全部文件，并去掉程序里的符号表（*.stripped）。
    TARGETS=(chrome chrome/installer/linux:installer_deps)
    WORK="${BOTTREAS_WORK:-$HOME/bottreas}"
    ;;
  *) echo "未知平台 $PLATFORM" >&2; exit 2 ;;
esac

SRC="$WORK/src"
OUT=out/Release # 相对 SRC
NINJA=third_party/ninja/ninja # 相对 SRC
TEMP_DIR="${RUNNER_TEMP:-${TMPDIR:-/tmp}}"
STATE_DIR="$TEMP_DIR/kernel-state"
UNSIGNED_DIR="$TEMP_DIR/kernel-unsigned"
XCODE_APP=/Applications/Xcode-bottreas.app
CHROMIUM_GIT=https://chromium.googlesource.com
# 编译用不到的测试数据，删掉可以减小每一段要打包的编译树。
PRUNE_DIRS="third_party/blink/web_tests chrome/test/data content/test/data"

export PATH="$WORK/depot_tools:$PATH"
if $IS_WINDOWS; then
  # 用托管机上的 Visual Studio，而不是谷歌内部的工具链包。
  export DEPOT_TOOLS_WIN_TOOLCHAIN=0 GYP_MSVS_VERSION=2026
  vs="$("/c/Program Files (x86)/Microsoft Visual Studio/Installer/vswhere.exe" -latest -property installationPath 2> /dev/null | tr -d '\r' || true)"
  if [[ -n "$vs" ]]; then export vs2026_install="$vs" GYP_MSVS_OVERRIDE_PATH="$vs"; fi
fi

output() {
  echo "$1"
  if [[ -n "${GITHUB_OUTPUT:-}" ]]; then echo "$1" >> "$GITHUB_OUTPUT"; fi
}

fail() {
  echo "::error::$*" >&2
  exit 1
}

kernel() { "$PY" "$KERNEL_DIR/scripts/kernel.py" "$@"; }

disk() { df -h "$(dirname "$WORK")" | awk 'NR == 2 { print $4 " 可用，共 " $2 }'; }

cpus() {
  if $IS_WINDOWS; then echo "${NUMBER_OF_PROCESSORS:-4}"
  else sysctl -n hw.ncpu 2> /dev/null || nproc; fi
}

sha256() {
  if command -v shasum > /dev/null; then shasum -a 256 "$@"; else sha256sum "$@"; fi
}

# ---- prepare ----------------------------------------------------------------

prepare() {
  # 会删除 Xcode、SDK 和工具缓存，只能在用完即弃的托管机上运行。
  # 不能只看 GITHUB_ACTIONS：Gitea 等的 runner 和自托管机器也会设置它。
  [[ "${GITHUB_ACTIONS:-}" == true && "${RUNNER_ENVIRONMENT:-}" == github-hosted ]] || fail "prepare 会删除系统里的工具，只能在 GitHub 托管机上运行。"
  echo "磁盘：$(disk)"
  if $IS_WINDOWS; then
    free_disk_windows
    use_roomiest_drive
  elif $IS_LINUX; then
    free_disk_linux
  else
    # Spotlight 会索引编译写出的几十 GB 文件。
    sudo mdutil -a -i off > /dev/null 2>&1 || true
    select_xcode
    free_disk_mac
  fi
  echo "磁盘：$(disk)"
}

free_disk_windows() {
  local tool
  rm -rf /c/Android "/c/Program Files (x86)/Android" /c/ghcup /c/Strawberry /c/rtools* \
    "/c/Program Files/dotnet" "/c/Program Files/MongoDB" "/c/Program Files/PostgreSQL" \
    /c/msys64 /c/Miniconda /c/tools/php* 2> /dev/null || true
  for tool in "${RUNNER_TOOL_CACHE:-/c/hostedtoolcache/windows}"/*; do
    if [[ "$(basename "$tool")" != Python ]]; then rm -rf "$tool" 2> /dev/null || true; fi
  done
}

# 源码、临时文件和 vpython 环境都放到剩余空间最大的盘。
use_roomiest_drive() {
  local drive=c
  if [[ -d /d ]] && (( $(df -k /d | awk 'NR == 2 { print $4 }') > $(df -k /c | awk 'NR == 2 { print $4 }') )); then drive=d; fi
  WORK="/$drive/b"
  mkdir -p "/$drive/tmp" "/$drive/vpython"
  {
    echo "BOTTREAS_WORK=$WORK"
    printf '%s=%s:\\%s\n' TEMP "${drive^^}" tmp TMP "${drive^^}" tmp VPYTHON_VIRTUALENV_ROOT "${drive^^}" vpython
  } >> "$GITHUB_ENV"
}

# 只留一个 Xcode，并固定它的路径：编译命令里带有 SDK 路径，路径一变 ninja 就会全部重编。
select_xcode() {
  local want="/Applications/Xcode_${XCODE_VERSION:-}.app" keep app
  if [[ -z "${XCODE_VERSION:-}" || ! -d "$want" ]]; then
    want="$(dirname "$(dirname "$(xcode-select -p)")")"
    echo "::warning::镜像里没有 Xcode ${XCODE_VERSION:-}，改用 ${want}。"
  fi
  keep="$(cd "$want" && pwd -P)"
  for app in /Applications/Xcode*.app; do
    if [[ -L "$app" ]]; then sudo rm -f "$app"
    elif [[ "$app" != "$keep" ]]; then sudo rm -rf "$app"; fi
  done
  sudo mv "$keep" "$XCODE_APP"
  sudo xcode-select --switch "$XCODE_APP"
  xcodebuild -version
}

free_disk_mac() {
  local tool
  xcrun simctl delete all > /dev/null 2>&1 || true
  sudo xcrun simctl runtime delete all > /dev/null 2>&1 || true
  sudo rm -rf "${ANDROID_HOME:-$HOME/Library/Android/sdk}" "$HOME/.dotnet"
  for tool in "${RUNNER_TOOL_CACHE:-$HOME/hostedtoolcache}"/*; do
    if [[ "$(basename "$tool")" != Python ]]; then sudo rm -rf "$tool"; fi
  done
}

free_disk_linux() {
  local tool
  sudo rm -rf /usr/local/lib/android /usr/local/.ghcup /opt/ghc /opt/az /usr/share/dotnet \
    /usr/share/swift /usr/share/miniconda /usr/local/share/powershell /usr/local/julia* /usr/lib/jvm
  sudo docker system prune --all --force > /dev/null 2>&1 || true
  for tool in "${RUNNER_TOOL_CACHE:-/opt/hostedtoolcache}"/*; do
    if [[ "$(basename "$tool")" != Python ]]; then sudo rm -rf "$tool"; fi
  done
}

# 编译时运行的工具依赖的系统库。每一段都是新机器，都要安装。
# 内核本身对着 Chromium 自带的 sysroot（Debian 11）编译，不受托管机系统版本影响。
ensure_linux_deps() {
  $IS_LINUX || return 0
  "$SRC/build/install-build-deps.sh" --no-prompt --no-syms --no-arm --no-chromeos-fonts
}

# Chromium 指定了一个 Windows SDK 版本，还需要其中的调试工具。镜像里没有就安装。
# 安装器地址见 https://learn.microsoft.com/windows/apps/windows-sdk/downloads
ensure_windows_sdk() {
  $IS_WINDOWS || return 0
  local kits="/c/Program Files (x86)/Windows Kits/10" version url
  version="$(sed -n "s/^SDK_VERSION = '\(.*\)'/\1/p" "$SRC/build/vs_toolchain.py" | tr -d '\r')"
  if [[ -d "$kits/Include/$version/um" && -f "$kits/Debuggers/x64/dbghelp.dll" ]]; then return; fi
  case "$version" in
    10.0.28000.0) url="https://go.microsoft.com/fwlink/?linkid=2382519" ;;
    *) fail "Chromium 需要 Windows SDK ${version}，请在 ensure_windows_sdk 里加上它的安装器地址。" ;;
  esac
  echo "安装 Windows SDK $version"
  curl -fsSL -o "$TEMP_DIR/winsdksetup.exe" "$url"
  "$TEMP_DIR/winsdksetup.exe" //features + //quiet //norestart //ceip off
  [[ -d "$kits/Include/$version/um" ]] || fail "Windows SDK $version 没有装上。"
  [[ -f "$kits/Debuggers/x64/dbghelp.dll" ]] || fail "Windows 调试工具没有装上。"
}

# ---- fetch ------------------------------------------------------------------

fetch() {
  local branding=()
  echo "Chromium ${VERSION}，$PLATFORM"
  mkdir -p "$WORK"
  git clone --quiet --depth 1 "$CHROMIUM_GIT/chromium/tools/depot_tools.git" "$WORK/depot_tools"

  # 只取这个标签，不要历史，省下几十 GB。
  git init --quiet "$SRC"
  git -C "$SRC" remote add origin "$CHROMIUM_GIT/chromium/src.git"
  git -C "$SRC" fetch --quiet --depth 1 origin "refs/tags/$VERSION:refs/tags/$VERSION"
  git -C "$SRC" checkout --quiet --detach "refs/tags/$VERSION"

  # managed 为 False：gclient 只管依赖，不动上面检出的 src。
  cat > "$WORK/.gclient" <<'GCLIENT_FILE'
solutions = [{
  "name": "src",
  "url": "https://chromium.googlesource.com/chromium/src.git",
  "managed": False,
  "custom_deps": {},
  "custom_vars": {"checkout_pgo_profiles": True},
}]
GCLIENT_FILE
  (cd "$WORK" && "$GCLIENT" sync --no-history --nohooks)
  ensure_windows_sdk
  ensure_linux_deps
  (cd "$WORK" && "$GCLIENT" runhooks)
  export DEPOT_TOOLS_UPDATE=0

  kernel apply-patches "$SRC"
  kernel rebrand-strings "$SRC"
  if [[ "${REQUIRE_BRANDING:-false}" == true ]]; then branding=(--require); fi
  # bash 3.2 在 set -u 下展开空数组会报错。
  kernel apply-branding "$SRC" --platform "$PLATFORM" ${branding[@]+"${branding[@]}"}
  configure
  prune
  echo "磁盘：$(disk)"
}

configure() {
  kernel render-args --platform "$PLATFORM" --output "$SRC/$OUT/args.gn"
  grep -v '^google_api_key' "$SRC/$OUT/args.gn"
  # 参数被上游删除或改名时立即失败，不要等编译完才发现没有生效。
  (cd "$SRC" && "$GN" gen "$OUT" --fail-on-unused-args)
}

# 用 exec 换掉当前 shell，调用处必须写成 ( run_ninja ... )，这样子 shell 的 PID 就是 ninja 的。
# MSYS2_ARG_CONV_EXCL：不让 Git Bash 把目标名当成路径改写。
run_ninja() {
  cd "$SRC"
  MSYS2_ARG_CONV_EXCL=chrome/ exec "$NINJA" -C "$OUT" "$@"
}

# 先把 PRUNE_DIRS 移出去，再让 ninja 空跑一遍，确认编译不需要它们；需要就放回来。
prune() {
  local trash="$WORK/pruned" dir
  for dir in $PRUNE_DIRS; do
    [[ -d "$SRC/$dir" ]] || continue
    if grep -qF "../../$dir/" "$SRC/$OUT/build.ninja.d"; then continue; fi
    mkdir -p "$trash/$(dirname "$dir")"
    mv "$SRC/$dir" "$trash/$dir"
  done
  if ! ( run_ninja -n "${TARGETS[@]}" > /dev/null ); then
    echo "::warning::编译需要 $PRUNE_DIRS 里的文件，保留它们。"
    for dir in $PRUNE_DIRS; do
      if [[ -d "$trash/$dir" ]]; then mv "$trash/$dir" "$SRC/$dir"; fi
    done
  fi
  rm -rf "$trash"
}

# ---- build ------------------------------------------------------------------

# 输出 status=finished，或 status=running 表示下一段要接着编译。
build() {
  export DEPOT_TOOLS_UPDATE=0
  local budget stopped="$TEMP_DIR/ninja-stopped" ninja_pid watchdog rc=0
  budget=$(( ${JOB_START:?需要设置 JOB_START} + ${BUILD_UNTIL_MINUTE:-300} * 60 - $(date +%s) ))
  rm -f "$stopped"
  if (( budget < ${MIN_BUDGET_SECONDS:-600} )); then
    echo "剩余时间太短，留给下一段"
    output status=running
    return
  fi
  echo "最多编译 $(( budget / 60 )) 分钟。磁盘：$(disk)"

  # ninja 停下后，下一段只补做没完成的步骤。
  export NINJA_STATUS="[%p %f/%t %e] "
  ( run_ninja -j "$(cpus)" "${TARGETS[@]}" ) &
  ninja_pid=$!
  (
    trap 'kill "$nap" 2> /dev/null; exit 0' TERM
    sleep "$budget" & nap=$!
    wait "$nap"
    kill -0 "$ninja_pid" || exit 0
    touch "$stopped"
    kill -TERM "$ninja_pid"
    # Git Bash 的 kill 到不了原生的 ninja.exe 和它启动的编译器。
    if $IS_WINDOWS; then taskkill //F //T //IM ninja.exe > /dev/null 2>&1 || true; fi
    sleep 600 & nap=$!
    wait "$nap"
    kill -KILL "$ninja_pid"
  ) > /dev/null 2>&1 &
  watchdog=$!
  wait "$ninja_pid" || rc=$?
  kill "$watchdog" 2> /dev/null || true
  wait "$watchdog" 2> /dev/null || true

  echo "磁盘：$(disk)"
  # 恰好在到时的一刻编译完成，也算完成。
  if (( rc == 0 )); then output status=finished
  elif [[ -f "$stopped" ]]; then output status=running
  else fail "ninja 失败，退出码 ${rc}。"; fi
}

# ---- package ----------------------------------------------------------------

# 签名在另一台干净的机器上进行，这里只交出它需要的文件。
package() {
  local stage="$WORK/package"
  rm -rf "$stage" "$UNSIGNED_DIR"
  mkdir -p "$stage" "$UNSIGNED_DIR"
  if $IS_WINDOWS; then
    "$SRC/third_party/lzma_sdk/bin/host_platform/7za.exe" x -y -bd \
      "-o$(cygpath -w "$stage")" "$(cygpath -w "$SRC/$OUT/chrome.7z")" > /dev/null
    [[ -f "$stage/Chrome-bin/chrome.exe" ]] || fail "chrome.7z 里没有 Chrome-bin/chrome.exe。"
    [[ -f "$stage/Chrome-bin/$VERSION/chrome.dll" ]] || fail "chrome.7z 的版本不是 ${VERSION}。"
    mv "$stage/Chrome-bin" "$stage/bottreas-kernel"
  elif $IS_LINUX; then
    stage_linux "$stage/bottreas-kernel"
  else
    # 签名程序和权限文件在“Bottreas Packaging”里，与应用一起交出去。
    ditto "$SRC/$OUT/Bottreas.app" "$stage/Bottreas.app"
    ditto "$SRC/$OUT/Bottreas Packaging" "$stage/Bottreas Packaging"
  fi
  # artifact 不保留软链接和可执行权限，所以先打成 tar。
  # 用重定向而不是 -f：GNU tar 会把 D:\a\_temp 里冒号前的 D 当成远程主机。
  tar -C "$stage" -czf - . > "$UNSIGNED_DIR/unsigned.tar.gz"
  ls -lh "$UNSIGNED_DIR"
}

# 文件清单对照 chrome/installer/linux/common/installer.py，升级基线时要复查。有两个不放进包里：
#   chrome-sandbox             要由 root 拥有并设置 setuid 才有用，主控更新的内核做不到，
#                              沙箱改用用户命名空间，见 kernel/docs/manifest.md
#   chrome-management-service  谷歌企业版的设备信任功能
stage_linux() {
  local dest="$1" out="$SRC/$OUT" file
  mkdir -p "$dest/locales" "$dest/MEIPreload"
  for file in chrome chrome_crashpad_handler; do
    install -m 755 "$out/$file.stripped" "$dest/$file"
  done
  # 这些库是否存在取决于 GN 参数。
  for file in libEGL.so libGLESv2.so libvulkan.so.1 libvk_swiftshader.so libqt5_shim.so libqt6_shim.so; do
    if [[ -f "$out/$file.stripped" ]]; then install -m 644 "$out/$file.stripped" "$dest/$file"; fi
  done
  for file in resources.pak chrome_100_percent.pak chrome_200_percent.pak icudtl.dat \
    MEIPreload/manifest.json MEIPreload/preloaded_data.pb; do
    install -m 644 "$out/$file" "$dest/$file"
  done
  install -m 644 "$out"/locales/*.pak "$dest/locales/"
  if [[ -f "$out/vk_swiftshader_icd.json" ]]; then
    install -m 644 "$out/vk_swiftshader_icd.json" "$dest/"
  fi
  # 两种 V8 快照只会生成一种。
  if [[ -f "$out/v8_context_snapshot.bin" ]]; then file=v8_context_snapshot.bin; else file=snapshot_blob.bin; fi
  install -m 644 "$out/$file" "$dest/"
}

# ---- save / restore ---------------------------------------------------------

# 打成 1 GB 一块。GNU tar 每打包一个文件就删除它，磁盘不必同时放下编译树和压缩包。
save() {
  local tar=tar remove=()
  if command -v gtar > /dev/null; then tar=gtar; fi
  if "$tar" --version | grep -q 'GNU tar'; then
    remove=(--remove-files)
  else
    echo "::warning::没有 GNU tar，编译树和压缩包会同时占用磁盘。"
  fi
  rm -rf "$STATE_DIR"
  mkdir -p "$STATE_DIR"
  "$tar" -C "$(dirname "$WORK")" ${remove[@]+"${remove[@]}"} -cf - "$(basename "$WORK")" |
    zstd -q -T0 -10 --long=27 |
    split -b 1024m - "$STATE_DIR/tree.tar.zst.part-"
  (cd "$STATE_DIR" && sha256 tree.tar.zst.part-* > SHA256SUMS)
  du -sh "$STATE_DIR"
}

# download-artifact 断线时可能只写出一部分文件，却报告成功。
check_state() {
  local state=complete
  if ! (cd "$STATE_DIR" && sha256 -c SHA256SUMS); then
    state=incomplete
    echo "::warning::编译树没有下载完整，重新下载。"
    rm -rf "$STATE_DIR"
  fi
  output "state=$state"
}

restore() {
  local tar=tar part rc=0 errors
  if command -v gtar > /dev/null; then tar=gtar; fi
  errors="$(mktemp)"
  (cd "$STATE_DIR" && sha256 -c SHA256SUMS)
  mkdir -p "$(dirname "$WORK")"
  for part in "$STATE_DIR"/tree.tar.zst.part-*; do
    cat "$part"
    rm "$part"
  done | zstd -d -q --long=27 | "$tar" -C "$(dirname "$WORK")" -xf - 2> "$errors" || rc=$?
  cat "$errors" >&2
  if (( rc != 0 )); then relink "$errors" || fail "解包失败，退出码 ${rc}。"; fi
  [[ -d "$SRC/$OUT" ]] || fail "还原的编译树里没有 $SRC/${OUT}。"
  ensure_windows_sdk
  ensure_linux_deps
  echo "磁盘：$(disk)"
}

# Git Bash 的 tar 用复制代替软链接，目标排在后面时会失败。整棵树解开后补建这些链接；
# tar 还报了别的错误就返回失败。
relink() {
  local line link target pattern="^tar: (.+): Cannot create symlink to '(.+)': No such file or directory$"
  if grep -Ev "Cannot create symlink to|Exiting with failure status" "$1" | grep -q .; then return 1; fi
  grep -q "Cannot create symlink to" "$1" || return 1
  while IFS= read -r line; do
    [[ $line =~ $pattern ]] || continue
    link="$(dirname "$WORK")/${BASH_REMATCH[1]}"
    target=${BASH_REMATCH[2]}
    rm -rf "$link"
    (
      cd "$(dirname "$link")"
      if MSYS=winsymlinks:nativestrict ln -s "$target" "$(basename "$link")" 2> /dev/null; then exit 0; fi
      if [[ -e $target ]]; then cp -r "$target" "$(basename "$link")"; exit 0; fi
      echo "跳过 ${link}：目标 $target 也不在编译树里。"
    )
  done < "$1"
}

# ---- 其他 -------------------------------------------------------------------

# 名称必须完全一致，以免 -1 匹配到 -10。
drop_artifacts() {
  local name="${1:?用法：build.sh drop-artifacts <名称>}" id
  gh api --paginate "repos/$GITHUB_REPOSITORY/actions/runs/$GITHUB_RUN_ID/artifacts" \
    --jq ".artifacts[] | select(.name == \"$name\") | .id" |
    while read -r id; do
      gh api -X DELETE "repos/$GITHUB_REPOSITORY/actions/artifacts/$id"
      echo "已删除 $name"
    done
}

# 失败时把日志里的错误和结尾写进运行摘要，不用翻几百 MB 的日志。
run_stage() {
  local log="$TEMP_DIR/kernel-stage.log" rc
  mkdir -p "$TEMP_DIR"
  # 不能写成 ( ... ) || rc=$?：那样子 shell 里的 set -e 会失效。
  set +e
  ( set -e; "$@" ) 2>&1 | tee "$log"
  rc=${PIPESTATUS[0]}
  set -e
  if (( rc != 0 )) && [[ -n "${GITHUB_STEP_SUMMARY:-}" ]]; then
    {
      echo "### build.sh $1 失败（退出码 ${rc}）"
      echo '```'
      grep -aiE 'error|fatal|failed|denied|no such file' "$log" | tail -n 40 | cut -c1-500 || true
      echo '--- 日志结尾 ---'
      tail -n 100 "$log" | cut -c1-500
      echo '```'
    } >> "$GITHUB_STEP_SUMMARY"
  fi
  return "$rc"
}

case "${1:-}" in
  prepare | fetch | restore | build | package | save) run_stage "$1" ;;
  check-state) check_state ;;
  update-patches) kernel update-patches "$SRC" ;;
  drop-artifacts) drop_artifacts "${2:-}" ;;
  *)
    echo "用法：$0 prepare|fetch|check-state|restore|update-patches|build|package|save|drop-artifacts <名称>" >&2
    exit 2
    ;;
esac
