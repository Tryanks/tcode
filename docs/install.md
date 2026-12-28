# Installing Tcode

What each release download is, what it needs to run, and how it is signed.
Containers are covered in [Tcode on Docker, NAS and homelab hosts](docker.md).

## Downloads

Every [release](https://github.com/Tryanks/tcode/releases) carries these
packages:

| Platform / device | Release download |
| --- | --- |
| macOS 27+, Apple silicon | Desktop `.dmg` / `.zip`; headless `.zip` |
| Windows 11+, x64 / arm64 | Desktop or headless `.zip` |
| Linux, x64 / arm64 | Desktop or headless `.tar.gz` |
| Android, arm64 | `tcode-<version>-android-arm64.apk` |
| iOS / iPadOS 27+, arm64 | `tcode-<version>-ios-arm64-unsigned.ipa` |
| Browser | Embedded in the headless release; open the HTTP link it prints (HTTPS only through your own tunnel). No separate app package |

`tcode-traverse` packages are the self-hostable Traverse instance
([remote guide](remote.md#self-hosting-traverse)). Windows MSI/NSIS and Linux
AppImage packages are not produced.

`SHA256SUMS.txt` lists every package. `tcode-release.json` lists them again
with sizes, signed by the Tcode publisher key in `tcode-release.json.sig`,
which is what Tcode's own updater checks before installing anything.

Each package uses the native application icon format for its platform: `.icns`
inside the macOS app bundle, an `.ico` resource embedded in the Windows
executable, and an XDG desktop entry plus themed PNG on Linux.

The embedded preview browser is available on macOS, Windows, Android, iOS and
Linux. The browser client opens dev servers in a new tab instead.

## macOS

Release builds are Developer ID signed and notarized when the maintainer has
configured signing credentials. For an unsigned build, clear the Gatekeeper
quarantine after moving the app to Applications:

```sh
xattr -dr com.apple.quarantine /Applications/Tcode.app
```

## Windows

The embedded preview uses the WebView2 runtime that ships with Windows. On x64,
the speech engine that voice input downloads needs the
[Microsoft Visual C++ Redistributable](https://aka.ms/vc14/vc_redist.x64.exe).
Windows builds are unsigned.

## Linux

Tcode needs ALSA, Fontconfig, the Wayland/X11 client libraries, libgbm and a
Vulkan loader with a working Vulkan driver:

```sh
# Debian / Ubuntu
sudo apt install libasound2 libfontconfig1 libgbm1 libwayland-client0 \
  libxkbcommon0 libxkbcommon-x11-0 libvulkan1 mesa-vulkan-drivers
# Arch Linux (also install your GPU's Vulkan driver: vulkan-radeon,
# vulkan-intel or nvidia-utils)
sudo pacman -S --needed alsa-lib fontconfig mesa wayland libxkbcommon \
  libxkbcommon-x11 vulkan-icd-loader
```

The side-panel preview browser is optional and needs WebKitGTK 4.1 (it brings
GTK 3). Without it everything else works, and the preview panel says it is
unavailable:

```sh
sudo apt install libwebkit2gtk-4.1-0      # Debian / Ubuntu
sudo pacman -S --needed webkit2gtk-4.1    # Arch Linux
```

On a Wayland session the preview runs WebKitGTK on a nested compositor of its
own (experimental; it needs `XDG_RUNTIME_DIR`). Start Tcode with
`WAYLAND_DISPLAY` unset to embed it through XWayland instead.

Extract the archive into a directory you own
(`mkdir -p ~/.local && cp -R bin share ~/.local/`) so Tcode can replace itself
when it updates; installed for all users, it asks for administrator permission.

## Android

The APK is signed with the project's release key and installs over previous
releases signed with it. A build signed with a different key (a local build, or
a release from before the key existed) must be uninstalled first.

## iOS and iPadOS

The IPA is unsigned. Re-sign it with your own Apple ID, or install it with a
sideloading tool such as AltStore or Sideloadly, before it runs on a device.
