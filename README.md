# Tcode

Tcode is a native GUI for terminal coding agents. A host owns the projects, agents, transcripts, settings, terminals and access policy. Windows and signed-in browsers are views of that host. The desktop starts its host in a separate process using the same Tcode executable.

**This branch is under active review in [#1250](https://github.com/Tryanks/tcode/pull/1250).** The [PR summary](docs/fuju/pr-description.md), [audit](docs/fuju/audit.md), [feature inventory](docs/fuju/feature-map.md) and [verification record](docs/fuju/verification/README.md) track the migration from v0.5.8. [Later upstream changes](docs/fuju/upstream.md) have separate verification status. The [screenshot gallery](docs/fuju-comparison/README.md) contains 409 before-and-after pairs and 336 additional Fuju captures. Back up your profile before testing a development build.

## Run from source

Install the [.NET 11 SDK](https://dotnet.microsoft.com/download/dotnet/11.0) and an agent CLI that you have signed in to on the host. Desktop targets are macOS 27 or newer on Apple silicon, Windows 11 on x64 or ARM64 and Linux on x64 or ARM64. The Metal library in [Fuju](https://github.com/eimsound/Fuju) requires macOS 27 even when an earlier SDK can compile the C# project.

Linux needs a working Vulkan driver and either a Wayland compositor or an X11 server. On Debian and Ubuntu, install the client libraries and a C compiler for linking Fuju. Choose the Vulkan driver for your GPU.

```console
sudo apt install build-essential libasound2 libfontconfig1 libgbm1 libwayland-client0 libwayland-cursor0 libxcb-present0 libxcb-sync1 libxcb-xinput0 libxcb-xkb1 libxkbcommon-x11-0 libvulkan1 mesa-vulkan-drivers
```

Web previews use WebKitGTK 4.1 on X11. On Wayland, Fuju.WebView composites pages using the bundled WPE WebKit 2.54.4 runtime (glibc 2.38 or newer). Install `bubblewrap` and `xdg-dbus-proxy` for WebKit process isolation. On Debian or Ubuntu, installing `libwebkit2gtk-4.1-0` also supplies the media and network dependencies used by the Wayland engine.

Windows on ARM64 requires the MSVC ARM64 build tools, Git for Windows and Rustup. Prepare the pinned upstream builds of Fuju.Native, iroh-ffi and the Traverse worker iroh-relay with `dotnet run --project tools/Package -- windows-arm64`. Their releases do not ship native Windows ARM64 binaries. Run Tcode from a trusted checkout.

```console
dotnet run --project src/Tcode -- . --open-latest
```

Tcode has dedicated adapters for Claude Code, Codex, pi, OpenCode, Cursor, Grok and Antigravity. Additional agents can connect over ACP. Account selection, the model catalog and available controls depend on the selected agent. Provider output enters the same event history used by the timeline, queue, approvals, tools, search and export. Install or select a CLI under Settings before sending a prompt.

## Use the browser

A desktop publish includes the [Tryanks.Fuju.Web](https://github.com/Tryanks/Fuju.Web) client. Build this bundle with the WebAssembly workload. From the repository root on Linux, for example, run

```console
dotnet workload install wasm-tools
dotnet publish src/Tcode -c Release -r linux-x64 --self-contained true -o artifacts/Tcode
artifacts/Tcode/Tcode --web
```

Starting another window with `--web` also works when the host is already running. It enables HTTPS for that host's lifetime. It keeps any existing listener and leaves the saved startup preference unchanged. To choose a port, use `--browser-listen 127.0.0.1:47420`. The earlier shortcuts `Tcode --web --listen 127.0.0.1 --port 47420` and `Tcode --browser-only` also use HTTPS. For `Tcode serve`, `--port` selects the native iroh UDP port.

Open **Settings → Remote** on the host to manage browser access and revoke individual browser devices. The default address is `https://127.0.0.1:47420/`. Verify the SHA-256 fingerprint shown by the running host against the certificate in the browser. A fresh loopback profile offers password setup on first use. To set the password before listening, run `Tcode set-password --password-stdin` with the password on standard input.

Keep the password private. It gives full access to the host's projects, agents and terminal. To share a more limited view, choose **Invite a browser** under **Settings → Remote**. Select read-only access to all projects or an existing space. A space uses the same project list, model restrictions, approval rules and tool permissions as a native connection.

You can also run `Tcode pair --browser` for read-only access or `Tcode pair --browser --space ID` for a space on the running host. Send the code privately. The guest enters it in the password field within ten minutes. Each code works once and issuing one cancels the previous code. Share the HTTPS address separately. Never put credentials in a URL.

Each new browser receives a revocable device credential in a secure HTTP-only cookie for 30 days. Revoking the device disconnects its open tabs. Changing a space drops old connections so they must refresh their permissions. Deleting a space removes its browser grants. Spaces restrict what the Tcode client can do. Agents and terminals still run under the host account. Use separate hosts, profiles and OS accounts for users who need operating-system isolation.

## Run without a window

```console
Tcode serve --browser-only
Tcode serve --no-web --port 47420
Tcode serve --browser-listen 127.0.0.1:47421 --traverse off
Tcode pair
```

Choose one `serve` command per host. The first runs HTTPS only. The second runs only native connections. The third runs both and disables Traverse. For a listener beyond loopback, provision the password first, then specify `--browser-cert` and `--browser-name` for the hostname on the certificate. Use a PFX with a private key or add `--browser-key` for a PEM key. Keep private keys readable only by the host account.

Supervisors can start `Tcode serve --exit-on-stdin-close` with an input pipe. Keep it open for the lifetime of the server, even if the first line supplies a password. Close the pipe and wait for Tcode to exit before reusing the profile. Normal `serve` processes keep running after end of input.

Native clients use encrypted iroh connections. `Tcode pair` prints a short-lived single-use invitation when pairing is enabled on the running host. Use `Tcode pair --new` to replace an expired, consumed or unshared native invitation without restarting the host. This immediately invalidates the previous invitation. Scan the QR code or add the invitation from Machines. Use the host's access settings to manage devices, spaces and permissions. Operators can also [run their own Traverse service](src/Traverse/README.md).

For NAS deployment see [Docker, HTTPS and volume upgrades](docs/docker.md).

## Existing profiles

The default profile is `~/.tcode`. Use `--data-dir` or `TCODE_DATA_DIR` for a separate profile. Close the previous host before switching versions. To try an upgrade, copy the **whole** profile, including attachments, before opening the copy. First launch reads the previous database or file index, compressed history, settings and device data. The earlier Fuju development build's `library.json` and adjacent images are also recognized. Managed project state and history are recorded in `managed/profile.sqlite3`. The old host does not read new changes made there.

For a legacy SQLite profile, keep `tcode.db`, any `tcode.db.v1` and the `blobs` directory with the profile. After reading the original history the host accepts new messages while it copies older rows in the background. Settings → Advanced → Maintenance shows progress. The copy pauses to leave 2 GiB free. Free some space and select **Measure again** to retry, or wait up to 15 minutes. You can close Tcode and reopen the same profile. While the copy is pending, keep the original database intact and use the current build. Tcode checks the source of every unfinished thread before combining it with later messages.

When the default directory is empty, Tcode looks for an earlier platform data directory named `tcode`. It locks both profiles and copies the files, leaving the originals in place. Start the app once before pairing or changing the browser password. If interrupted, restart with the same directories. Tcode verifies files already transferred and stops on conflicting changes. Abandoned staging files are kept under `managed/interrupted-*`. Use `TCODE_DATA_DIR` to select an existing managed profile directly.

## Development checks

```console
dotnet build Tcode.slnx -c Release -warnaserror
dotnet test --solution Tcode.slnx -c Release --no-build
```

A release publish can reuse a browser build with `-p:TcodeWebRoot=/absolute/path/to/wwwroot`. Set `TCODE_PUBLISHED` to the published desktop folder and run `dotnet test --project tests/Published` for the CLI, HTTPS and iroh checks. Add `-p:TestBrowser=true` and set `TCODE_CHROMIUM` to a Chrome or Chromium executable for the real browser sign-in and reconnect test.

See [Contributing](CONTRIBUTING.md) for the product principles, development process and review expectations.
