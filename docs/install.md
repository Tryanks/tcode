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

One command installs the latest release for your account, without `sudo`, and
the same command updates it:

```sh
curl -fsSL https://raw.githubusercontent.com/Tryanks/tcode/main/install.sh | sh
```

It needs `curl` or `wget`; with `wget`, start it with
`wget -qO- https://raw.githubusercontent.com/Tryanks/tcode/main/install.sh | sh`.
[`install.sh`](../install.sh) downloads the package for your processor, checks
it against the release's `SHA256SUMS.txt`, and puts the program in
`~/.local/bin` and its launcher entry and icon under `~/.local/share`. It
changes nothing when the release cannot run on your system, and prints the
packages to install when libraries are missing. It does not edit your shell's
startup files: when `~/.local/bin` is not on your `PATH`, it prints the line to
add. For [`tcode-headless`](remote.md#run-tcode-without-the-desktop-app), the
server without a window, add `--headless`:

```sh
curl -fsSL https://raw.githubusercontent.com/Tryanks/tcode/main/install.sh | sh -s -- --headless
```

On Arch Linux you can install the AUR package `tcode-bin` instead.

### Uninstalling

Quit Tcode, then:

```sh
curl -fsSL https://raw.githubusercontent.com/Tryanks/tcode/main/install.sh | sh -s -- --uninstall
```

This removes `tcode` and `tcode-headless` from `~/.local/bin`, the launcher
entry, the icon and the **Open at login** entry, also when you extracted the
archive there yourself. Your threads and settings stay in `~/.tcode`. To delete
them too, add `--purge`:

```sh
curl -fsSL https://raw.githubusercontent.com/Tryanks/tcode/main/install.sh | sh -s -- --uninstall --purge
```

`--purge` asks first, because `~/.tcode` also holds the worktrees of your
threads, with any work in them you have not committed. Your projects, your agent
CLIs, a data directory you chose yourself, and the connections Tcode added to
Zed's settings are left alone.

### Requirements

Tcode needs glibc 2.39 or newer (Ubuntu 24.04, Debian 13, Fedora 40), ALSA,
Fontconfig, the Wayland/X11 client libraries, libgbm and a Vulkan loader with a
working Vulkan driver:

```sh
# Debian / Ubuntu
sudo apt install libasound2t64 libfontconfig1 libgbm1 libwayland-client0 \
  libx11-6 libxkbcommon0 libxkbcommon-x11-0 libvulkan1 mesa-vulkan-drivers
# Fedora
sudo dnf install alsa-lib fontconfig mesa-libgbm libwayland-client libX11 \
  libxkbcommon libxkbcommon-x11 vulkan-loader mesa-vulkan-drivers
# Arch Linux (also install your GPU's Vulkan driver: vulkan-radeon,
# vulkan-intel or nvidia-utils)
sudo pacman -S --needed alsa-lib fontconfig mesa wayland libx11 \
  libxkbcommon libxkbcommon-x11 vulkan-icd-loader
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

### Installing by hand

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
