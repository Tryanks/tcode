## Installation

Use **Tcode** for both desktop and server installations. Run `Tcode serve` for a machine without a display. The application serves its own authenticated HTTPS browser client. Keep the entire installation directory together.

- **Windows 11** ships the WebView2 runtime used by Preview. Extract the ZIP and run `Tcode.exe`.
- **macOS 27 on Apple silicon** uses the app bundle in the disk image or ZIP. Developer ID signing and notarization require the maintainer’s signing configuration.
- **Linux** requires a Vulkan driver, fontconfig, Wayland or X11 and the distribution’s .NET runtime libraries such as ICU and OpenSSL. The .NET runtime itself is included. Extract the tarball, then run `bin/tcode`. WebKitGTK 4.1 enables the X11 preview.
- **Android** uses the ARM64 APK. An in-place update requires the same signing identity as the previous installation.
- **iPhone and iPad** use the unsigned ARM64 IPA. Sign it for your device before installing.

Before upgrading, close Tcode and copy your complete profile, including attachments. The first start imports saved conversations. The previous host cannot see later edits saved in the managed database.

The separate **Traverse** archives are for operators hosting a discovery and relay service. The container tags and Compose volume names used by existing deployments remain available.
