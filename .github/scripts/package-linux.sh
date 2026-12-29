#!/usr/bin/env bash
set -euo pipefail

if [[ $# -ne 2 ]]; then
  echo "Usage: VERSION=<version> $0 <rust-target> <arch>" >&2
  exit 2
fi
target="$1"
arch="$2"

stage="dist/tcode-${VERSION}-linux-${arch}"
mkdir -p \
  "$stage/bin" \
  "$stage/share/applications" \
  "$stage/share/icons/hicolor/1024x1024/apps"
cp "target/$target/release/tcode" "$stage/bin/tcode"
cp assets/icons/app/tcode.png \
  "$stage/share/icons/hicolor/1024x1024/apps/com.tryanks.tcode.png"
chmod +x "$stage/bin/tcode"
cat > "$stage/share/applications/com.tryanks.tcode.desktop" <<DESKTOP
[Desktop Entry]
Type=Application
Name=Tcode
Comment=Desktop coding agent client
Exec=tcode
Icon=com.tryanks.tcode
Terminal=false
Categories=Development;
StartupWMClass=com.tryanks.tcode
DESKTOP
cat > "$stage/README.txt" <<README
Tcode ${VERSION}

Install for this account, where Tcode can update itself, with:
  mkdir -p ~/.local && cp -R bin share ~/.local/

Installed for all users instead (sudo cp -R bin share /usr/local/),
Tcode asks for administrator permission when it installs an update.

Runtime requirements include ALSA, Fontconfig, Wayland/X11 libraries,
libgbm, and a Vulkan loader plus a working Vulkan ICD/graphics driver.
README
tar -C dist -czf "dist/tcode-${VERSION}-linux-${arch}.tar.gz" \
  "tcode-${VERSION}-linux-${arch}"
rm -rf "$stage"
