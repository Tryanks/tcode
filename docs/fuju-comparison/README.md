# Tcode before and after the Fuju migration

[PR #1250](https://github.com/Tryanks/tcode/pull/1250) · [Feature map](../fuju/feature-map.md) · [Capture dimensions and SHA-256](captures.tsv)

Choose a theme and a page to see the two full-resolution PNGs side by side. The original GPUI client is on the left. The new C# client uses Fuju and Fuju.Fluent on the right. Each pair has the same viewport, theme and product task. The layouts, fixture content, provider availability, dates and selected data can differ. The counts include separate states of one page, such as a closed chooser and an open one.

Surface | Light | Dark | Total
--- | ---: | ---: | ---:
Linux desktop | [115](linux-x11/light/README.md) | [112](linux-x11/dark/README.md) | 227
Compact native layout on Linux | [42](linux-compact/light/README.md) | [42](linux-compact/dark/README.md) | 84
Wayland preview | [1](linux-wayland/light/README.md) | [1](linux-wayland/dark/README.md) | 2
Desktop browser | [29](desktop-web/light/README.md) | [16](desktop-web/dark/README.md) | 45
Phone browser | [23](mobile-web/light/README.md) | [22](mobile-web/dark/README.md) | 45
Total | 210 | 193 | 403

[Six more pairs](interop.md) show the official v0.5.8 client using the new host and the Fuju client using the official v0.5.8 host.

[309 additional Fuju captures](additional.md) cover Visualize with Antigravity, Grok, Codex, OpenCode and ACP, Zed over iroh, Git project transfers, multiple Traverse sources, shared projects, Android and iOS, Gitea review and merge, CLI plugin operations, project imports and large attachment consent. These views have no matching baseline. The narrow Linux layout and mobile browser have their own comparison sets above.

Original GPUI | Fuju
--- | ---
[![GPUI conversation](linux-x11/light/gpui/chat.png)](linux-x11/light/gpui/chat.png) | [![Fuju conversation](linux-x11/light/fuju/chat.png)](linux-x11/light/fuju/chat.png)
[![GPUI review](desktop-web/light/gpui/web-review-files.png)](desktop-web/light/gpui/web-review-files.png) | [![Fuju review](desktop-web/light/fuju/web-review-files.png)](desktop-web/light/fuju/web-review-files.png)
[![GPUI preview](linux-wayland/dark/gpui/preview.png)](linux-wayland/dark/gpui/preview.png) | [![Fuju preview](linux-wayland/dark/fuju/preview.png)](linux-wayland/dark/fuju/preview.png)

## How to interpret the captures

- **Baseline.** All 403 original PNGs match the Git blob IDs under `gpui/` in the [earlier capture set](https://github.com/jiayuqi7813/tcode/tree/b807882ed83770f30368d3afe9fb1633bb722fa4/docs/fuju-comparison). Its [capture notes](https://github.com/jiayuqi7813/tcode/blob/b807882ed83770f30368d3afe9fb1633bb722fa4/docs/fuju-comparison/README.md) identify the [v0.5.7 Linux release](https://github.com/Tryanks/tcode/releases/tag/v0.5.7) and its archive SHA-256 `752373ad2eae5449bc3d7ff7b44234a2d657d90b3f7b942cf7a39371f095ccd5`. The source audit uses the newer revision identified in the feature map. Three baseline pairs of states rendered identical pixels. They are the light desktop PR link dialog and empty input, dark desktop chat and grouped sidebar, and light desktop browser conversation and reviewers. All 403 current counterparts have distinct pixels.
- **Linux desktop.** The new captures use the C# workspace with isolated profiles. Most mount the production shell through Fuju.Testing with Linux text layout and native image decoding. X11 windows under Xvfb cover native popups and WebKitGTK. The regular size is 1200 × 800. Workspace activity uses 1500 × 1000. The Wayland preview runs on Sway with WPE WebKit.
- **Compact layout.** The Linux visual build selects the phone layout at 390 × 844. The separate Android emulator and iOS Simulator captures show the platform applications connecting to a host.
- **Browser.** Chromium runs the Tryanks.Fuju.Web client served by Tcode at 1200 × 844 or 390 × 844. Review screens use temporary local repositories. Browser login, pairing and provider screens use isolated test data.
- **Coverage.** The comparison preserves all original capture names and both theme sets as recorded, including their different counts. Example histories, challenge prompts, loading and failure conditions can be seeded. The screenshots document rendering. See the [verification record](../fuju/verification/README.md) for operations checked against running services, CLI versions and limits.
