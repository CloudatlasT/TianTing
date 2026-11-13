#!/usr/bin/env bash
# 天庭浏览器运行时获取器：把 Chrome for Testing 与自包含 Xvfb 落到 data/browser/。
# 幂等：已就位就跳过；--force 重下。
#
#   tools/fetch-browser.sh [--force]
#
# 环境变量：
#   CHROME_VERSION        覆盖 Chrome for Testing 版本
#   TIANTING_BROWSER_DIR  覆盖落地目录（默认 <repo>/data/browser）

set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
DEST="${TIANTING_BROWSER_DIR:-$ROOT/data/browser}"
CHROME_VERSION="${CHROME_VERSION:-157.0.8103.78}"
FORCE=0
case "${1:-}" in
  --force) FORCE=1 ;;
  "") ;;
  *) echo "用法：$0 [--force]" >&2; exit 2 ;;
esac

say() { printf '\033[36m[browser]\033[0m %s\n' "$*"; }
die() { printf '\033[31m[browser]\033[0m %s\n' "$*" >&2; exit 1; }

ARCH="$(uname -m)"
case "$ARCH" in
  x86_64 | aarch64) ;;
  *) die "暂不支持架构：$ARCH" ;;
esac

command -v curl >/dev/null 2>&1 || die "缺少命令：curl"

# zip 用 bsdtar，其次 unzip；pkg.tar.zst 用 bsdtar，其次 tar --zstd
extract_zip() {
  if command -v bsdtar >/dev/null 2>&1; then
    bsdtar -xf "$1" -C "$2"
  elif command -v unzip >/dev/null 2>&1; then
    unzip -q "$1" -d "$2"
  else
    die "缺少解压工具：bsdtar 或 unzip"
  fi
}
extract_zst() {
  if command -v bsdtar >/dev/null 2>&1; then
    bsdtar -xf "$1" -C "$2"
  elif tar --zstd -tf "$1" >/dev/null 2>&1; then
    tar --zstd -xf "$1" -C "$2"
  else
    die "缺少解压工具：bsdtar 或支持 zstd 的 tar"
  fi
}

mkdir -p "$DEST"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

# ---------- 1. Chrome for Testing ----------
CHROME_DIR="$DEST/chrome-linux64"
if [ "$FORCE" = 1 ] || [ ! -x "$CHROME_DIR/chrome" ]; then
  say "下载 Chrome for Testing $CHROME_VERSION（约 200MB）"
  URL="https://storage.googleapis.com/chrome-for-testing-public/$CHROME_VERSION/linux64/chrome-linux64.zip"
  curl -fL --retry 2 --progress-bar -o "$TMP/chrome.zip" "$URL"
  rm -rf "$CHROME_DIR"
  extract_zip "$TMP/chrome.zip" "$DEST"
  [ -x "$CHROME_DIR/chrome" ] || die "Chrome 解压后缺少可执行文件"
  say "Chrome 就位：$("$CHROME_DIR/chrome" --version 2>/dev/null || echo "$CHROME_VERSION")"
else
  say "Chrome 已就位：$("$CHROME_DIR/chrome" --version 2>/dev/null || echo '?')"
fi

# ---------- 2. Xvfb（二进制 + 依赖库 + xkb 数据，全部自带） ----------
XVFB_DIR="$DEST/xvfb"
if [ "$FORCE" = 1 ] || [ ! -x "$XVFB_DIR/bin/Xvfb" ]; then
  say "准备自包含 Xvfb"
  mkdir -p "$XVFB_DIR/bin" "$XVFB_DIR/lib" "$XVFB_DIR/share/X11/xkb"

  fetch_arch_pkg() { # <pkgname> <repo-arch> <outdir>
    local pkg="$1" parm="$2" out="$3" meta file
    meta="$(curl -fsL "https://archlinux.org/packages/extra/$parm/$pkg/json/")" \
      || die "查询 $pkg 元数据失败"
    file="$(printf '%s' "$meta" | grep -o '"filename": "[^"]*"' | head -1 | sed 's/.*: "//; s/"$//')"
    [ -n "$file" ] || die "解析 $pkg 文件名失败"
    say "下载 $file"
    curl -fL --retry 2 --progress-bar -o "$TMP/$file" \
      "https://geo.mirror.pkgbuild.com/extra/os/$parm/$file"
    mkdir -p "$out"
    extract_zst "$TMP/$file" "$out"
  }

  if command -v pacman >/dev/null 2>&1; then
    fetch_arch_pkg xorg-server-xvfb "$ARCH" "$TMP/xvfb"
    fetch_arch_pkg xkeyboard-config any "$TMP/xkb"
    cp "$TMP/xvfb/usr/bin/Xvfb" "$XVFB_DIR/bin/Xvfb"
    # 包里的 /usr/share/X11/xkb 是绝对符号链接，真实数据在同级的 xkeyboard-config-2
    if [ -d "$TMP/xkb/usr/share/xkeyboard-config-2" ]; then
      cp -rL "$TMP/xkb/usr/share/xkeyboard-config-2/." "$XVFB_DIR/share/X11/xkb/"
    else
      cp -rL "$TMP/xkb/usr/share/X11/xkb/." "$XVFB_DIR/share/X11/xkb/"
    fi
  elif command -v apt-get >/dev/null 2>&1; then
    (cd "$TMP" && apt-get download xvfb xkb-data >/dev/null) \
      || die "apt-get download 失败（需要能访问 apt 源）"
    dpkg-deb -x "$(ls "$TMP"/xvfb_*.deb | head -1)" "$TMP/xvfb"
    dpkg-deb -x "$(ls "$TMP"/xkb-data_*.deb | head -1)" "$TMP/xkb"
    cp "$TMP/xvfb/usr/bin/Xvfb" "$XVFB_DIR/bin/Xvfb"
    cp -rL "$TMP/xkb/usr/share/X11/xkb/." "$XVFB_DIR/share/X11/xkb/"
  else
    die "不支持的发行版：需要 pacman 或 apt-get"
  fi

  # 收集 Xvfb 的非 glibc 动态库；运行时用 LD_LIBRARY_PATH 指过来
  ldd "$XVFB_DIR/bin/Xvfb" | awk '/=> \//{print $3}' \
    | grep -vE 'libc\.so|libm\.so|libresolv|ld-linux|libgcc_s|libstdc\+\+' \
    | while read -r so; do [ -f "$so" ] && cp -L "$so" "$XVFB_DIR/lib/"; done

  say "Xvfb 就位：$(du -sh "$XVFB_DIR" | cut -f1)"
else
  say "Xvfb 已就位：$(du -sh "$XVFB_DIR" | cut -f1)"
fi

# ---------- 3. 版本戳 ----------
{
  echo "chrome=$CHROME_VERSION"
  echo "arch=$ARCH"
  echo "fetched_at=$(date -u +%Y-%m-%dT%H:%M:%SZ)"
} >"$DEST/VERSION"

say "完成：$DEST"
say "虚拟屏：LD_LIBRARY_PATH=$XVFB_DIR/lib $XVFB_DIR/bin/Xvfb :99 -screen 0 1280x800x24 -nolisten tcp -xkbdir $XVFB_DIR/share/X11/xkb"
