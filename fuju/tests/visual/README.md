# Native visual comparison

The Linux capture driver uses the clients' normal entry points. It needs Python 3.11+, Pillow 10.1+, Git, Xvfb, dbus-daemon, xauth, xprop, xwininfo, xset, xdotool, ImageMagick `import`, fontconfig and English Tesseract. Install the application's system dependencies and put these commands on PATH. Use the same machine, fonts and display server for both clients. Each X11 capture starts a private D-Bus session in the fixture’s runtime directory and stops it when the client closes. A new high-numbered Xvfb display requires a per-run Xauthority cookie. The runner verifies the display socket belongs to its Xvfb process and checks the client window’s PID and identity before every input or screenshot. The public display number, process IDs and window class are recorded in `display-identity.json`. For a long release capture, the optional `priority-output` file in `${TMPDIR:-/tmp}/tcode-visual-displays-$(id -u)/` can contain its absolute output tree. Matching sessions receive the next free slot in queue order. Remove the file after the capture.

From the repository root, set GPUI_CLIENT, FUJU_CLIENT and FUJU_HOST to the absolute paths of the verified original Linux executable or its launcher, the built Fuju desktop executable, and its Rust host respectively. The Fuju installation includes the host beside the client. Keep the fixture and its small Git checkout at the same path during the comparison.

```sh
python fuju/tests/visual/capture.py prepare --theme light \
  --seed /tmp/tcode-visual-fixture/light --host "$FUJU_HOST"
python fuju/tests/visual/capture.py render --kind gpui --client "$GPUI_CLIENT" \
  --seed /tmp/tcode-visual-fixture/light --output /tmp/tcode-original-light
python fuju/tests/visual/capture.py render --kind fuju --client "$FUJU_CLIENT" \
  --seed /tmp/tcode-visual-fixture/light --output /tmp/tcode-fuju-light
python fuju/tests/visual/compare.py --reference /tmp/tcode-original-light \
  --actual /tmp/tcode-fuju-light --output /tmp/tcode-differences
```

Repeat with `--theme dark` and fresh destination directories. `--routes settings` runs only the settings routes. The run records each route's visual witness, any failure, native frames and OCR. Inspect the discarded/failed view before publishing any evidence. Both clients receive an isolated home, synthetic profile and fixture Git repository. Keep diagnostics and runtime data out of the gallery.

To check a candidate against a stored original use the stored `gpui` directory as `--reference`. Add `--require-identical` to fail on even a one-channel difference at one pixel. Mismatched dimensions and missing images fail comparison. The comparison never writes either input. Use `--require-complete` on the gallery command to check that every named state has both images in both themes on every listed surface. Use `gallery.py --require-identical` to require every named state on all four surfaces and fail on any RGB difference. Generate contact sheets and measurements for the archived pairs using `python fuju/tests/visual/gallery.py docs/fuju-comparison`. [Review gallery](../../../docs/fuju-comparison/README.md)

## Conditional routes

The optional `--scene` argument on `prepare` adds the scene's input to the synthetic profile before the store is migrated. A linked-tools fixture supplies an offline child thread, pull-request list and cached detail. Its desktop toolbar is exercised with `--routes tools`. Approval, question and queued-turn scenes use the local stdio fixture to create the corresponding provider protocol state. Capture them with `--routes scene`. Both clients consume the same fixture.

```sh
python fuju/tests/visual/capture.py prepare --scene approval --theme light \
  --seed /tmp/tcode-visual-fixture/approval-light --host "$FUJU_HOST"
python fuju/tests/visual/capture.py render --kind gpui --client "$GPUI_CLIENT" \
  --seed /tmp/tcode-visual-fixture/approval-light --output /tmp/tcode-original-approval --routes scene
python fuju/tests/visual/capture.py render --kind fuju --client "$FUJU_CLIENT" \
  --seed /tmp/tcode-visual-fixture/approval-light --output /tmp/tcode-fuju-approval --routes scene
```

`sidebar`, `panes`, `overlays` and `tool-preview` can also be run against the default fixture. `--only settings-general,settings-maintenance` limits a settings pass to those sections. Two X11 capture processes can run at once; others wait for a display slot. The driver records the native client rectangle including floating menus and preserves its original RGB pixels. Any grayscale thresholding is applied only to OCR copies.

Prepare a `settings-conditional` seed with `--provider-cli /path/to/codex` for the isolated additional account and paused Git host. Select the desktop details with `--routes settings --only settings-harness-account,settings-host-managed`, or run `compact.py --groups settings-details` against the same seed. A `settings-guide` seed contains a named collaboration, one reviewer and its saved guide. Use `--routes settings --only settings-edit-collaboration,settings-model-guide` to capture both dialogs.

The `tools` group exercises working-tree diffs, the terminal, the plan and the pull request inspector. Prepare a `tools-linked` seed for the inspector with an existing pull request and child agent. Prepare a `tools-rail` seed with `--width 1500 --height 1000` to capture the eight conditional thread-overview cards in one window. Its journal includes an observed-screen image that both clients read from the host. The `tool-preview` group opens a fixture page on localhost in the native embedded web engine.

## Compact layout and browser

The upstream phone example selects the original compact layout and connects to the same synthetic host data using `--local`. Build it from the comparison base checkout with `cargo build --locked -p tcode-ui --example phone --no-default-features`. Set `GPUI_PHONE` to a small executable launcher which runs that binary with `--local`. The example in this configuration omits optional native services such as embedded preview.

From the migration checkout, build the Fuju compact fixture into its own output directory. The fixture defines `TCODE_VISUAL_PHONE` while compiling the desktop entry point. It renders the native mobile navigation in a Linux window. Both clients use the same 390×844 geometry and independently cloned seed.

```sh
dotnet build fuju/Tcode/Tcode.csproj --artifacts-path target/compact-fixture \
  -p:CustomAfterMicrosoftCommonTargets="$PWD/fuju/tests/visual/CompactFixture.targets"
python fuju/tests/visual/compact.py --kind gpui --client "$GPUI_PHONE" \
  --source-binary "$GPUI_PHONE_BINARY" --seed "$SEED" --output "$CAPTURES/compact/gpui"
python fuju/tests/visual/compact.py --kind fuju --client "$FUJU_PHONE" \
  --seed "$SEED" --output "$CAPTURES/compact/fuju"
```

Use `--groups settings-sections` on both compact clients for the ten shared machine settings sections. The checks open each section from the index and require text from its content. Use `--groups settings-details` for nested navigation. Use `--groups plugins` to open the compact plugin list, select Claude Code and verify the return to the harness list.

### Native Wayland Preview

The Wayland driver creates a private 1200 × 800 headless Sway compositor for each client, navigates its Preview to a loopback HTTP page, and uses the rendered “Notebook preview” heading as its capture witness. Install Sway, grim, wtype, wayland-scanner, a C compiler, pkg-config, Wayland client development headers and the wlr-protocols XML in addition to the native client dependencies, including WebKitGTK. Run it as a normal user with a working WebKit sandbox and a GPUI-compatible Vulkan device or software driver.

```sh
python fuju/tests/visual/wayland_preview.py --kind gpui --client "$GPUI_CLIENT" \
  --seed "$SEED" --port 43829 --output "$CAPTURES/wayland/gpui"
python fuju/tests/visual/wayland_preview.py --kind fuju --client "$FUJU_CLIENT" \
  --seed "$SEED" --port 43829 --output "$CAPTURES/wayland/fuju"
```

The driver finds the virtual pointer protocol under the standard XDG data directories. Supply `--pointer-protocol /path/to/wlr-virtual-pointer-unstable-v1.xml` when the protocol is installed elsewhere. When the original needs a loader wrapper, pass the wrapper as `--client` and its original executable as `--source-binary`. Use the same port and theme on both clients and an unused output directory for each run. The gallery accepts the matched route under `--surface linux-wayland --route preview`.

### Narrow browser

For the narrow web comparison, install the Python Playwright package and Chromium. Each `--client` is a headless server built with its production web bundle enabled. The driver runs the server on loopback with discovery disabled, signs into a fresh profile and captures the shipped canvas with touch emulation. It uses desktop toolbars to select clipped controls before taking inspector screenshots at 390×844. The original browser build excludes the native preview panel.

```sh
python fuju/tests/visual/web_narrow.py --kind gpui --client "$GPUI_HEADLESS" \
  --seed "$SEED" --panels --output "$CAPTURES/web/gpui"
python fuju/tests/visual/web_narrow.py --kind fuju --client "$FUJU_HEADLESS" \
  --seed "$SEED" --panels --output "$CAPTURES/web/fuju"
python fuju/tests/visual/secondary_routes.py --gpui "$GPUI_CLIENT" --fuju "$FUJU_CLIENT" \
  --seed "$SEED" --output "$CAPTURES/dialogs"
```

Run each comparison separately in both themes. Pass `--compositor` to `capture.py render` to run xcompmgr on its isolated X11 display when capturing menus or dialogs opened from native menus. The dialog comparison also uses xcompmgr during confirmation. It also captures startup scanning by delaying a legacy index read with a named pipe and captures a failed import using an intentionally malformed synthetic index.


For a new comparison, review both frames for the named state and any private data. Register the unmodified pair and regenerate the gallery with the commands below. The archive verifies the visual witnesses, image dimensions and fixture fingerprints. A new scenario name preserves an existing original when the fixture changes.

```sh
python fuju/tests/visual/archive_pair.py --surface linux-x11 --theme light --route chat \
  --gpui /tmp/tcode-original-light --fuju /tmp/tcode-fuju-light --gallery /tmp/tcode-gallery
python fuju/tests/visual/gallery.py /tmp/tcode-gallery
```

An original captured during a transition can be corrected with `--supersede-reference PREVIOUS_SHA256 PINNED_RAW_URL --reference-reason REASON`. First reproduce the settled state twice on the same original build and fixture. The archive checks the previous image against both the local manifest and the public PNG at its full commit SHA. Its provenance keeps the previous hash, public link and reason alongside the replacement.

When recording the self-contained Fuju headless binary, pass `--verify-site target/fuju-web/wwwroot` to check that the page loaded its published application and runtime WebAssembly modules. The capture records their SHA-256 hashes from the running server.

For a focused narrow browser run, replace `--panels` with `--inspectors-only`. It opens the real command palette and the Changes, Plan and Pull requests tabs at 390 × 844. It preserves the complete viewport while using the menu bounds for dark-theme text recognition.

Use `--dock-boundaries` with each headless client to open the Pull requests inspector and resize the connected browser to 640, 647, 648 and 649 pixels. The check measures the surface colors in the saved frames to verify where the inspector changes from covering the viewport to docking beside the conversation.

Use `--terminal-only` to open and close the terminal through the header menu. The check requires the synthetic Bash prompt and both command acknowledgements from the serving machine. Use `--resize-only` to resize the signed-in page across header breakpoints with the Git menu open.

Pass `--desktop-workspace` to visit the workspace and tools through mouse input in a 1200 × 844 desktop browser. Use `--settings-width 1200` for desktop settings or `--settings-width 390` for the touch browser. An optional `--settings-routes` argument accepts comma-separated route names. The narrow browser keeps the original settings sidebar. For clipped labels, the driver verifies the same active page at 1200 pixels, restores the 390-pixel viewport and saves its settled frame.

Use `--scene settings-acp-installed` with `capture.py prepare` to create a disabled, local ACP agent called Notebook helper. On desktop, render with `--routes settings --only settings-harness-acp-installed,settings-harness-acp-remove`. For compact Linux, use the same seed with `compact.py --groups harness-acp`. Both drivers open the installed Harness, then open and cancel its removal confirmation. The Codex permission menu uses `settings-conditional` with `--routes settings --only settings-harness-permissions` on desktop or `--groups harness-permissions` on compact.

The `settings-guide` and `settings-conditional` seed scenes enable the model guide, collaboration editor, installed harness account and managed Git host. The `settings-web-device` and `settings-web-group` scenes add a disconnected “Spare tablet” to a disposable profile for the two removal dialogs. The driver checks the exact fixture, cancels and reopens the named action, then confirms it against the temporary host copy. Traverse and per-machine hosting require the original native hosting feature. Browser Preview settings require a preview backend, which the original Web build excludes.

## Pull request overviews

After regenerating the gallery, run `python fuju/tests/visual/review_overviews.py docs/fuju-comparison` from the repository root. It groups the original and Fuju comparison sheets by platform and theme for the GitHub submission form. Each overview preserves every decoded pixel of its component sheets.
