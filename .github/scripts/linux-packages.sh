#!/usr/bin/env bash
set -euo pipefail

server=(build-essential clang cmake pkg-config libssl-dev libzstd-dev)
desktop=(
  "${server[@]}"
  libasound2-dev libfontconfig-dev libwayland-dev libxkbcommon-dev
  libxkbcommon-x11-dev libx11-xcb-dev libxcb1-dev libgbm-dev libvulkan-dev
  libwebkit2gtk-4.1-dev libgtk-3-dev
)

case "${1:-}" in
  server) packages=("${server[@]}") ;;
  desktop) packages=("${desktop[@]}") ;;
  *)
    echo "Usage: $0 server|desktop [package...]" >&2
    exit 2
    ;;
esac
shift

apt_get=(sudo apt-get -o Acquire::ForceIPv4=true -o Acquire::Retries=3)
"${apt_get[@]}" update
"${apt_get[@]}" install -y --no-install-recommends "${packages[@]}" "$@"
