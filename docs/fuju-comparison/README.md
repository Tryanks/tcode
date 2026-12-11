# GPUI and Fuju visual comparison

The gallery links the full-resolution original and Fuju screenshots for each captured page, theme and state. The images preserve the differences the two clients rendered. Contact sheets are scaled for browsing. The measurements use the original-size PNGs.

[Open the screenshot gallery](gallery.md) · [Raw pixel measurements and image hashes](metrics.json)

| Original GPUI desktop | Fuju desktop |
| --- | --- |
| [![Original populated conversation](linux-x11/light/gpui/chat.png)](linux-x11/light/gpui/chat.png) | [![Fuju populated conversation](linux-x11/light/fuju/chat.png)](linux-x11/light/fuju/chat.png) |

## Source and reproduction

The original Linux executable comes from Tcode v0.5.7. The release archive has SHA-256 `752373ad2eae5449bc3d7ff7b44234a2d657d90b3f7b942cf7a39371f095ccd5`, and the executable has SHA-256 `be5c7d56fe29d9838db172107eb391731a4fbe49b01fbca99d2cec940cb34bc6`. The intervening change between v0.5.7 and the migration base affected the iOS text-input implementation. [Release](https://github.com/Tryanks/tcode/releases/tag/v0.5.7) · [Compare the source trees](https://github.com/Tryanks/tcode/compare/v0.5.7...2b1f0e1e1e4acaa3cc19ed4291d1d448e1ff5dd2)

The desktop capture driver creates a synthetic profile, migrates it once, and opens independent byte-identical copies in the two clients. The default session includes a small Git worktree, a complete conversation, and two empty threads. Applications render on Linux X11 under Xvfb at 96 DPI, scale 1 and 1200 × 800 client pixels. The eight-card workspace overview uses a matched 1500 × 1000 window so the top and bottom cards are visible together. An English locale, UTC and the same installed fonts apply to both. Additional fixtures exercise conditional screens. Visible content witnesses and stabilized frames guard the named routes. [Capture instructions](../../fuju/tests/visual/README.md)

The raw measurements use per-pixel RGB absolute differences. A location counts as changed when any channel differs, including slight antialiasing and color differences. Mean RGB error is measured from 0 to 255. Archive confirmation, the project menu, project thread rules and the paused Git host editor use the same X11 compositor for transient windows in both clients. In the compact harness account view, GPUI continued to show “Checking” after a 20-second wait while Fuju had completed its local availability check. The two clients used the same synthetic account and CLI fixture. Relative date labels, filesystem usage and the native text caret can vary between runs. A missing capture has no numeric score.

## Original documentation examples

The earlier product illustrations remain independent source references. They use their original content, platform and framing. [Light conversation](https://github.com/Tryanks/tcode/blob/2b1f0e1e1e4acaa3cc19ed4291d1d448e1ff5dd2/docs/images/chat-light.png) · [Dark conversation](https://github.com/Tryanks/tcode/blob/2b1f0e1e1e4acaa3cc19ed4291d1d448e1ff5dd2/docs/images/chat-dark.png) · [Queued turns](https://github.com/Tryanks/tcode/blob/2b1f0e1e1e4acaa3cc19ed4291d1d448e1ff5dd2/docs/images/queue.png) · [Git diff](https://github.com/Tryanks/tcode/blob/2b1f0e1e1e4acaa3cc19ed4291d1d448e1ff5dd2/docs/images/diff.png) · [ACP marketplace](https://github.com/Tryanks/tcode/blob/2b1f0e1e1e4acaa3cc19ed4291d1d448e1ff5dd2/docs/images/acp-marketplace.png)

[Capture provenance by state](provenance.json) records the fixture and binary hashes available for each archived capture. Both clients shared the Debian 13 host, X11 display geometry and font inventory. The original Linux release requires glibc 2.43, so it used an isolated matching loader and Mesa software Vulkan. The candidate used the Fuju Linux rendering backend. The capture program checked each independent profile copy before launch. Original and candidate client binaries contain their own rendering and font-selection code.

The desktop navigation inventory follows the original app's destinations and right-panel tabs. Different operating systems can expose native controls with different metrics. A compact Linux window or mobile web viewport has its own entry in the gallery when captured. [Original destination enum](https://github.com/Tryanks/tcode/blob/2b1f0e1e1e4acaa3cc19ed4291d1d448e1ff5dd2/crates/ui/src/window_state.rs#L9) · [Original right-panel enum](https://github.com/Tryanks/tcode/blob/2b1f0e1e1e4acaa3cc19ed4291d1d448e1ff5dd2/crates/core/src/ui.rs#L10)

## Platform coverage

The gallery labels each captured runtime and viewport. Linux X11 has the desktop suite. A narrow Linux window and a mobile-browser viewport test different navigation paths and appear separately when paired evidence is available. Native Windows, macOS, Android and iOS renderers still require their own matched screenshots. This gallery gives no pixel-parity score for those renderers.

The compact Linux reference runs the original project's phone example against the synthetic profile. Its gallery includes the settings list, eleven sections exposed by both builds, and their nested account, Git host, plugin and thread-rule views. The original Android and iOS manifests enable native Preview and omit remote hosting. Fuju shows the Preview row in its compact settings list. The comparison's GPUI phone example runs with default features disabled and omits that row. [iOS manifest](https://github.com/Tryanks/tcode/blob/2b1f0e1e1e4acaa3cc19ed4291d1d448e1ff5dd2/crates/ios/Cargo.toml) · [Android manifest](https://github.com/Tryanks/tcode/blob/2b1f0e1e1e4acaa3cc19ed4291d1d448e1ff5dd2/crates/android/Cargo.toml)

The native Wayland Preview runs on a separate headless Sway compositor with WebKitGTK. Both clients requested the same numeric loopback URL and rendered the fixture’s “Notebook preview” heading and description in light and dark themes. The desktop window was 1200 × 800 at scale 1. [Wayland reproduction instructions](../../fuju/tests/visual/README.md#native-wayland-preview)

The narrow browser suite uses Chromium with a 390 × 844 touch viewport. The original Web build omits the native Preview backend and its command, so the browser tool comparisons cover Changes, Terminal, Plan and Pull Requests. The native desktop suite captures an actual local webpage in Preview. [Original platform capabilities](https://github.com/Tryanks/tcode/blob/2b1f0e1e1e4acaa3cc19ed4291d1d448e1ff5dd2/crates/ui/build.rs#L62)

Captured Fuju builds are identified per image in the provenance. The common desktop assembly is `ac762d7f70cabaa44779782bc7ee93119bdf174050feb7ddb0e21366690108b4`. The follow-up assembly with shared settings row and tool changes is `d40d13f0b66730c1927b0842ae33a7c29e78ed0a7d68ed6b016db45a4fdc1663`, bundled with native host `ff00c139c33cb2712d07368a303f4efbe017938b44b16499a982dfe27bac68d4`. Earlier captures retained for individual states record their own assembly and available native-host hashes.

Focused desktop captures also identify their binaries individually. The fresh-session and conversation fixes use `b13a4b419442…`, the collaboration editor and harness-installation dialog use `7b85b15d1418…`, and the model and permission menus use `4e9e625ca5f9…`. Their full assembly hashes are recorded beside their PNG hashes.
