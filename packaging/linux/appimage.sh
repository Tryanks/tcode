#!/usr/bin/env bash
set -euo pipefail

if [ "$#" -ne 4 ]; then
    echo "usage: $0 <version> <arch> <binary> <dist-dir>" >&2
    exit 2
fi

version="$1"
arch="$2"
binary="$3"
dist="$4"

case "$arch" in
    x64) appimage_arch=x86_64 ;;
    arm64) appimage_arch=aarch64 ;;
    *)
        echo "unsupported arch: $arch" >&2
        exit 2
        ;;
esac

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
stage="$(mktemp -d)"
trap 'rm -rf "$stage"' EXIT

appdir="$stage/tcode.AppDir"
mkdir -p \
    "$appdir/usr/bin" \
    "$appdir/usr/share/applications" \
    "$appdir/usr/share/icons/hicolor/1024x1024/apps" \
    "$appdir/usr/share/metainfo"

install -m 755 "$binary" "$appdir/usr/bin/tcode"
install -m 644 "$repo_root/packaging/linux/com.tryanks.tcode.desktop" \
    "$appdir/com.tryanks.tcode.desktop"
install -m 644 "$repo_root/packaging/linux/com.tryanks.tcode.desktop" \
    "$appdir/usr/share/applications/com.tryanks.tcode.desktop"
install -m 644 "$repo_root/assets/icons/app/tcode.png" \
    "$appdir/usr/share/icons/hicolor/1024x1024/apps/com.tryanks.tcode.png"
install -m 644 "$repo_root/assets/icons/app/tcode.png" \
    "$appdir/com.tryanks.tcode.png"
install -m 644 "$repo_root/assets/icons/app/tcode.png" \
    "$appdir/.DirIcon"
install -m 644 "$repo_root/packaging/linux/com.tryanks.tcode.metainfo.xml" \
    "$appdir/usr/share/metainfo/com.tryanks.tcode.metainfo.xml"
ln -s usr/bin/tcode "$appdir/AppRun"

curl -fsSL --retry 3 --retry-delay 2 \
    -o "$stage/appimagetool.AppImage" \
    "https://github.com/AppImage/appimagetool/releases/download/continuous/appimagetool-${appimage_arch}.AppImage"
curl -fsSL --retry 3 --retry-delay 2 \
    -o "$stage/runtime" \
    "https://github.com/AppImage/type2-runtime/releases/download/continuous/runtime-${appimage_arch}"
chmod +x "$stage/appimagetool.AppImage"

mkdir -p "$dist"
output="$dist/tcode-${version}-linux-${arch}.AppImage"
ARCH="$appimage_arch" "$stage/appimagetool.AppImage" \
    --appimage-extract-and-run \
    --no-appstream \
    --runtime-file "$stage/runtime" \
    "$appdir" \
    "$output"
test -s "$output"
