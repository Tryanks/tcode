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
    x64|arm64) ;;
    *)
        echo "unsupported arch: $arch" >&2
        exit 2
        ;;
esac

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
stage="$(mktemp -d)"
trap 'rm -rf "$stage"' EXIT

manifest="$stage/com.tryanks.tcode.yml"
install -m 644 "$repo_root/packaging/linux/com.tryanks.tcode.yml" "$manifest"
install -m 755 "$binary" "$stage/tcode"
install -m 644 "$repo_root/packaging/linux/com.tryanks.tcode.desktop" \
    "$stage/com.tryanks.tcode.desktop"
install -m 644 "$repo_root/assets/icons/app/tcode.png" "$stage/com.tryanks.tcode.png"
install -m 644 "$repo_root/packaging/linux/com.tryanks.tcode.metainfo.xml" \
    "$stage/com.tryanks.tcode.metainfo.xml"

mkdir -p "$dist"
output="$dist/tcode-${version}-linux-${arch}.flatpak"
flatpak-builder \
    --force-clean \
    --disable-rofiles-fuse \
    --repo="$stage/repo" \
    --state-dir="$stage/state" \
    "$stage/build" \
    "$manifest"
flatpak build-bundle \
    --runtime-repo=https://flathub.org/repo/flathub.flatpakrepo \
    "$stage/repo" \
    "$output" \
    com.tryanks.tcode
test -s "$output"
