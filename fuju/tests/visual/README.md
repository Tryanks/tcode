# Native visual comparison

The Linux capture driver uses the clients' normal entry points. It needs Python 3.11+, Pillow 10.1+, Git, Xvfb, xwininfo, xset, xdotool, ImageMagick `import`, fontconfig and English Tesseract. Install the application's system dependencies and put these commands on PATH. Use the same machine, fonts and display server for both clients.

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

To check a candidate against a stored original use the stored `gpui` directory as `--reference`. Add `--require-identical` to fail on even a one-channel difference at one pixel. Mismatched dimensions and missing images fail comparison. The comparison never writes either input. Use `--require-complete` on the gallery command to check that every named state has both images in both themes on every listed surface. Generate contact sheets and measurements for the archived pairs using `python fuju/tests/visual/gallery.py docs/fuju-comparison`. [Review gallery](../../../docs/fuju-comparison/README.md)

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

For a focused narrow browser run, replace `--panels` with `--inspectors-only`. It opens the real command palette and the Changes, Plan and Pull requests tabs at 390 × 844. It preserves the complete viewport while using the menu bounds for dark-theme text recognition.

Use `--terminal-only` to open and close the terminal through the header menu. The check requires the synthetic Bash prompt and both command acknowledgements from the serving machine. Use `--resize-only` to resize the signed-in page across header breakpoints with the Git menu open.
