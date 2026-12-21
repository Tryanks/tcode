# Application and delivery

[Original behavior and acceptance steps](../app-map.md) · [Environments and status definitions](README.md) · [Gallery](../../fuju-comparison/README.md)

### A01

**Live exercise** · Desktop startup imports the login shell, selects the data root, opens the host and presents a recoverable local failure.

Opened real Linux clients with isolated homes. A shell import check parsed greetings and multiline paths. A busy profile deferred a second launcher until the same endpoint was available.

**Limits** · The Linux desktop launch did not exercise a signed OS shortcut.

Implementation · [DesktopMain.cs](../../../src/Tcode/DesktopMain.cs) · [LoginShell.cs](../../../src/Tcode/LoginShell.cs) · [ProfilePaths.cs](../../../src/Host/Storage/ProfilePaths.cs) · [ConnectionDesktop.cs](../../../src/Tcode/ConnectionDesktop.cs)

Checks · [StartupTests.cs](../../../tests/UI/StartupTests.cs) · [DesktopEndpointTests.cs](../../../tests/Host/Protocol/DesktopEndpointTests.cs)

### A02

**Live exercise** · Open latest and relaunch, saved bounds, reopen, window preferences and OS menus.

Opened simultaneous windows, closed the owner, then reopened. Selected a saved remote by CLI. Eight separate launches retained the requested host name with a different prior selection. Directory and latest-thread cases ran through the mounted workspace.

**Limits** · macOS Dock reopen and saved geometry after minimizing on Windows need manual comparison.

Implementation · [MainApp.cs](../../../src/Tcode/MainApp.cs) · [Machines.cs](../../../src/Tcode/Machines.cs) · [WorkspaceStartup.cs](../../../src/Tcode/WorkspaceStartup.cs) · [DevicePreferences.cs](../../../src/Tcode/DevicePreferences.cs)

Checks · [StartupNavigationTests.cs](../../../tests/UI/StartupNavigationTests.cs) · [MachineConnectionTests.cs](../../../tests/UI/MachineConnectionTests.cs) · [DesktopTests.cs](../../../tests/Published/DesktopTests.cs)

### A03

**Live exercise** · Pending relocation and migration, progress, cancellation, failure and retry before opening the store.

Created and edited a multilingual draft in the official v0.5.8 host. Reopened it in place with the new host, reconnected the same device and verified the original database hash. Interrupted imports, mixed schemas and retry ran against SQLite. The gallery includes blocked and failed upgrades. Killed Linux Tcode mid-copy of two earlier profiles, verified pre-migration pairing refused, reopened each twice and compared source hashes, multilingual draft and compressed events.

Implementation · [ProfileStore.cs](../../../src/Host/Storage/ProfileStore.cs) · [LegacyReader.cs](../../../src/Host/Storage/LegacyReader.cs) · [WorkspaceMigration.cs](../../../src/Tcode/WorkspaceMigration.cs) · [ProfileRelocation.cs](../../../src/Host/Storage/ProfileRelocation.cs)

Checks · [PreviousReleaseTests.cs](../../../tests/UI/PreviousReleaseTests.cs) · [ProfileStoreTests.cs](../../../tests/Host/Storage/ProfileStoreTests.cs) · [ProfileRelocationTests.cs](../../../tests/Host/Storage/ProfileRelocationTests.cs) · [CommandTests.cs](../../../tests/Published/CommandTests.cs)

### A04

**Live exercise** · Quit warning for active and background work, shutdown barrier.

Closed two windows with a third still connected. The host served HTTPS until the last client closed. Sent EOF to a supervised server, then immediately reopened and queried its profile in twelve independent runs. Reproduced the Windows last-window failure with a locked profile on Linux. After changing the shutdown acknowledgement, closed the child owner first, queried the survivor and reopened the profile immediately in ten consecutive local runs. With a real Claude Code request held at a local endpoint and a separate message scheduled for later, the Fuju quit prompt counted one active thread. Cancel and Quit returned the expected decisions. After completion the scheduled message alone did not trigger a warning.

**Limits** · The prompt ran in a mounted Linux view. Paid provider calls and background-only OS shutdown remain unverified.

Implementation · [WorkspaceActions.cs](../../../src/Tcode/WorkspaceActions.cs) · [DesktopHost.cs](../../../src/Tcode/DesktopHost.cs) · [LocalEndpoint.cs](../../../src/Host/Transport/LocalEndpoint.cs)

Checks · [DesktopEndpointTests.cs](../../../tests/Host/Protocol/DesktopEndpointTests.cs) · [CommandTests.cs](../../../tests/Published/CommandTests.cs) · [DesktopTests.cs](../../../tests/Published/DesktopTests.cs) · [MachineConnectionTests.cs](../../../tests/UI/MachineConnectionTests.cs)

### A05

**Live exercise** · Commands and queries, correlation, typed errors, scope, unknown-peer and protocol handling.

Correlated independent clients and rejected identity substitution. Exchanged commands and queries in both directions between official v0.5.8 and C# over iroh. Verified that an old client could edit a thread and host preferences on the new server.

**Limits** · Cross-version checks cover the operations in the compatibility gallery.

Implementation · [HostConnection.cs](../../../src/Host/Transport/HostConnection.cs) · [Connection.cs](../../../src/Tcode/Connection.cs) · [RemoteProtocol.cs](../../../src/Remote/RemoteProtocol.cs)

Checks · [ClientWireTests.cs](../../../tests/Host/Protocol/ClientWireTests.cs) · [NativeHostingTests.cs](../../../tests/Host/Remote/NativeHostingTests.cs) · [PreviousReleaseTests.cs](../../../tests/UI/PreviousReleaseTests.cs)

### A06

**Live exercise** · Subscriptions, topic cursors, index fingerprint, snapshot plus tail, coalescing and unsubscribe.

Held the initial snapshot while changes arrived. Dropped a subscription, closed a pane while retaining its neighbor, parked two native connections and resumed both with their own threads.

Implementation · [HostRuntime.cs](../../../src/Host/HostRuntime.cs) · [HostConnection.cs](../../../src/Host/Transport/HostConnection.cs) · [Replica.cs](../../../src/Tcode/Replica.cs)

Checks · [ClientWireTests.cs](../../../tests/Host/Protocol/ClientWireTests.cs) · [PaneSubscriptionsTests.cs](../../../tests/UI/PaneSubscriptionsTests.cs) · [MobileLifecycleTests.cs](../../../tests/UI/MobileLifecycleTests.cs)

### A07

**Live exercise** · Durable outbox, command classes, bounded storage, acknowledgments, ordered replay, cancel and offline errors.

Reopened a pending thread after restart. A second delivery reused the original receipt. Two browser tabs sent three frames for two edits and the live SQLite host stored one matching receipt for each edit.

**Limits** · No desktop disk-full event was induced.

Implementation · [Outbox.cs](../../../src/Common/Outbox.cs) · [ConnectionDelivery.cs](../../../src/Tcode/ConnectionDelivery.cs) · [Delivery.cs](../../../src/Host/Transport/Delivery.cs)

Checks · [ProfileStoreTests.cs](../../../tests/Host/Storage/ProfileStoreTests.cs) · [StartupNavigationTests.cs](../../../tests/UI/StartupNavigationTests.cs) · [MobileLifecycleTests.cs](../../../tests/UI/MobileLifecycleTests.cs) · [BrowserTests.cs](../../../tests/Published/BrowserTests.cs)

### A08

**Live exercise** · Reconnect, path changes, heartbeat, wake, retry and terminal refusal.

Discovered both generations on the LAN. A relay-only fixture joined real endpoints through a local Traverse relay. Revoked a paired workspace and paired it again while parked. Android restored ten foreground connections in one process.

**Limits** · Physical Wi-Fi to cellular handover and relay fallback during a live turn are unverified.

Implementation · [WorkspaceConnection.cs](../../../src/Tcode/WorkspaceConnection.cs) · [RemoteClient.cs](../../../src/Remote/RemoteClient.cs) · [LocalDiscovery.cs](../../../src/Remote/LocalDiscovery.cs)

Checks · [MachineConnectionTests.cs](../../../tests/UI/MachineConnectionTests.cs) · [NativeHostingTests.cs](../../../tests/Host/Remote/NativeHostingTests.cs) · [RelayTests.cs](../../../tests/Traverse/RelayTests.cs)

### A09

**Live exercise** · Original data streams, metadata, block reads and cancellation alongside bounded messages.

Fetched a 9,000-byte original from the official host. Transferred 350,000 bytes over an independent native stream and checked every byte. A restricted device could not open an original. Mounted controls covered truncation, error and retry. Used a paused reader to disconnect a space mid-download and confirmed the concurrent request stream still responded beforehand. In U41 a compact 390 × 844 paired client cancelled the delayed original after 262,144 bytes and retrieved 16,777,443 bytes on retry.

**Limits** · Compact Fuju on Debian with iroh over loopback. No cellular network or physical handset in the interruption exercise.

Implementation · [ConnectionOriginal.cs](../../../src/Tcode/ConnectionOriginal.cs) · [RemoteConnection.cs](../../../src/Remote/RemoteConnection.cs) · [RemoteStreams.cs](../../../src/Host/Remote/RemoteStreams.cs)

Checks · [NativeHostingTests.cs](../../../tests/Host/Remote/NativeHostingTests.cs) · [PreviousReleaseTests.cs](../../../tests/UI/PreviousReleaseTests.cs) · [ImageViewerTests.cs](../../../tests/UI/ImageViewerTests.cs) · [OriginalStreamTests.cs](../../../tests/UI/OriginalStreamTests.cs)

### A10

**Live exercise** · Displayless hosting with name, data directory, ports, multiple Traverse sources or off, and browser listen configuration.

Started the same executable without a display, selected ports and disabled Traverse. Paired the installed client over iroh. A second desktop window enabled HTTPS, and a separate browser-only run exited cleanly. Invalid options were rejected.

Implementation · [DesktopOptions.cs](../../../src/Tcode/DesktopOptions.cs) · [DesktopHost.cs](../../../src/Tcode/DesktopHost.cs) · [NativeHosting.cs](../../../src/Host/Remote/NativeHosting.cs)

Checks · [CommandTests.cs](../../../tests/Published/CommandTests.cs) · [DesktopTests.cs](../../../tests/Published/DesktopTests.cs) · [StartupNavigationTests.cs](../../../tests/UI/StartupNavigationTests.cs)

### A11

**Live exercise** · Server administration, agent selection and password configuration, QR and invitation renewal, pair, revoke and clean interrupt.

Paired once from a running host. A second redemption failed. Password rotation invalidated a pending browser grant. CLI shutdown and re-open passed. Agent selection preserved existing installations in an isolated profile.

**Limits** · Scanning the QR code with a physical camera is unverified.

Implementation · [DesktopCommands.cs](../../../src/Tcode/DesktopCommands.cs) · [ContainerStartup.cs](../../../src/Tcode/ContainerStartup.cs) · [BrowserAccounts.cs](../../../src/Host/Web/BrowserAccounts.cs)

Checks · [ContainerAgentsTests.cs](../../../tests/Host/ContainerAgentsTests.cs) · [CommandTests.cs](../../../tests/Published/CommandTests.cs) · [BrowserInvitationTests.cs](../../../tests/Host/Web/BrowserInvitationTests.cs)

### A12

**Live exercise** · Browser bundle, client startup and application-hosted assets with no separate server install.

Loaded the shipped WebAssembly client over HTTPS, resized from desktop to phone dimensions, refreshed, signed in again and opened two tabs with the same account. The desktop and displayless entry points both served the browser bundle.

**Limits** · A physical IME candidate window in Safari remains open.

Implementation · [Web.csproj](../../../src/Web/Web.csproj) · [BrowserPlatform.csproj](../../../src/BrowserPlatform/BrowserPlatform.csproj) · [BrowserRoot.cs](../../../src/Web/BrowserRoot.cs) · [BrowserAssets.cs](../../../src/Host/Web/BrowserAssets.cs)

Checks · [BrowserTests.cs](../../../tests/Published/BrowserTests.cs) · [DesktopTests.cs](../../../tests/Published/DesktopTests.cs)

### A13

**Live exercise** · First password setup and sign-in, device registration and revocation, restart and failed attempts.

Completed first-use setup on loopback, signed in as owner and guest, verified secure HTTP-only cookies and revoked a live socket. Signed in with the original v0.5.8 password after upgrading. A non-loopback listener required configured TLS and a password.

**Limits** · No internet-facing deployment was used.

Implementation · [BrowserServer.cs](../../../src/Host/Web/BrowserServer.cs) · [BrowserAccounts.cs](../../../src/Host/Web/BrowserAccounts.cs) · [BrowserInvitations.cs](../../../src/Host/Web/BrowserInvitations.cs)

Checks · [BrowserServerTests.cs](../../../tests/Host/Web/BrowserServerTests.cs) · [BrowserInvitationTests.cs](../../../tests/Host/Web/BrowserInvitationTests.cs) · [PreviousReleaseTests.cs](../../../tests/UI/PreviousReleaseTests.cs)

### A14

**Live exercise** · Browser WebSocket, authenticated hello, machine identity, device metadata, access and original file requests.

Loaded a clean context at the same URL and received the password form. Chrome verified the authenticated scope. Space and read-only credentials exercised the real HTTPS listener and workspace policy. A token URL was refused.

Implementation · [BrowserTransport.cs](../../../src/Host/Web/BrowserTransport.cs) · [ConnectionBrowser.cs](../../../src/Tcode/ConnectionBrowser.cs) · [BrowserSession.cs](../../../src/Web/BrowserSession.cs)

Checks · [BrowserTests.cs](../../../tests/Published/BrowserTests.cs) · [BrowserInvitationTests.cs](../../../tests/Host/Web/BrowserInvitationTests.cs) · [BrowserServerTests.cs](../../../tests/Host/Web/BrowserServerTests.cs)

### A15

**Live exercise** · Browser device state and outbox, local preferences, persistent pending writes, network loss and refresh.

Disconnected two Chromium tabs from the running host and renamed different threads. Both titles returned in each tab after restart and after refresh. A second path closed both tabs during the outage. The host persisted two distinct changes.

Implementation · [BrowserStorage.cs](../../../src/Web/BrowserStorage.cs) · [ConnectionDelivery.cs](../../../src/Tcode/ConnectionDelivery.cs) · [DeviceNavigation.cs](../../../src/Tcode/DeviceNavigation.cs)

Checks · [BrowserTests.cs](../../../tests/Published/BrowserTests.cs)

### A16

**Live exercise** · Container configuration including persistent data, agents and access, multi-architecture images.

Linux Docker jobs started a named volume with a legacy session index, changed UID and GID, paired and restarted. A separate Traverse container wrote its own data and served health checks.

**Limits** · A physical ARM NAS and an upgrade of a production volume remain unverified.

Implementation · [Dockerfile](../../../Dockerfile) · [docker-compose.yml](../../../docker-compose.yml) · [ContainerStartup.cs](../../../src/Tcode/ContainerStartup.cs)

Checks · [ContainerTests.cs](../../../tests/Published/ContainerTests.cs)

### A17

**Live exercise** · Desktop builds and signing, macOS arm64, Windows and Linux x64/arm64, dev Windows artifact, installers, update metadata and licensing.

The build matrix produced packages on Linux x64 and arm64, Windows x64 and arm64, and macOS arm64. The packaged executable ran CLI, HTTPS and native pairing checks. Linux also opened the installed desktop and checked a second launch.

**Limits** · Signing, notarization, store installation and replacing a production build require release infrastructure.

Implementation · [Program.cs](../../../tools/Package/Program.cs) · [WindowsArm64.cs](../../../tools/Package/WindowsArm64.cs) · [release.yml](../../../.github/workflows/release.yml)

Checks · [CommandTests.cs](../../../tests/Published/CommandTests.cs) · [DesktopTests.cs](../../../tests/Published/DesktopTests.cs) · [ReleaseChecksTests.cs](../../../tests/Host/Preferences/ReleaseChecksTests.cs)

### A18

**Live exercise** · Web and server artifacts, iOS packaging, Android APK, publication and AUR.

Ran the archived browser client on Linux. Installed and exercised the Android emulator and iOS simulator apps. The workflow contains the release packaging steps.

**Limits** · Physical devices, signed mobile distribution and AUR publication remain unverified.

Implementation · [release.yml](../../../.github/workflows/release.yml) · [Web.csproj](../../../src/Web/Web.csproj) · [Mobile.csproj](../../../src/Mobile/Mobile.csproj)

Checks · [BrowserTests.cs](../../../tests/Published/BrowserTests.cs)

### A19

**Live exercise** · Platform checks, dependency, iOS and Android gates, Web, container and desktop checks.

Verified all seven jobs on [the screenshot revision](https://github.com/jiayuqi7813/tcode/actions/runs/49478383182). The later Linux workflow also executed the pinned v0.5.8 upgrade step.

**Limits** · See the PR verification record for the tested revision of later changes.

Implementation · [verify.yml](../../../.github/workflows/verify.yml) · [action.yml](../../../.github/actions/package-desktop/action.yml) · [action.yml](../../../.github/actions/verify-ios/action.yml)

### A20

**Build or source** · Contribution rules, PR evidence, release-only protocol numbering and handling of external dependencies.

Compared the maintainer’s Principles and Process against main, updated the stack-specific terms and kept the wire number at 38. Ran the replacement C# trace tool on Linux. Claude Code and Codex both completed a turn. The image reached the local model endpoint, a timed interrupt ended Claude's turn as interrupted, and Codex emitted steer_accepted before completing.

**Limits** · The upstream description is subject to GitHub write permissions.

Implementation · [CONTRIBUTING.md](../../../CONTRIBUTING.md) · [ProtocolVersion.cs](../../../src/Remote/ProtocolVersion.cs) · [AGENTS.md](../../../AGENTS.md) · [Program.cs](../../../tools/Probe/Program.cs)
