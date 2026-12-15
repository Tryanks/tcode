# Remote access

[Original behavior and acceptance steps](../access-map.md) · [Environments and status definitions](README.md) · [Gallery](../../fuju-comparison/README.md)

### R01

**Live exercise** · Hosting has its own switch, editable machine name and Traverse selection. Accepting devices is separate. Bind errors report the reason.

Occupied a UDP port from another Linux process, confirmed the port in the CLI error and host snapshot, released it, re-enabled hosting and renamed the running host. The endpoint key and separate closed pairing policy survived the restart.

Implementation · [NativeHosting.cs](../../../src/Host/Remote/NativeHosting.cs) · [RemoteRegistry.cs](../../../src/Host/Remote/RemoteRegistry.cs) · [SettingsRemote.cs](../../../src/Tcode/SettingsRemote.cs)

Checks · [NativeHostingTests.cs](../../../tests/Host/Remote/NativeHostingTests.cs) · [HostingFormsTests.cs](../../../tests/UI/HostingFormsTests.cs)

### R02

**Live exercise** · Host records retain keys, grants, spaces and group settings. Read v3–6 and upgrade v2 devices to full access. Invalid grants fail closed. Device identity persists separately.

Read a v2 record and malformed v3 grant. Upgraded a profile written by the official Linux v0.5.8 host and reconnected with the same saved device. Checked key retention and refused malformed grants.

**Limits** · Only v0.5.8 supplied a release binary for the live upgrade. Intermediate formats used records.

Implementation · [RemoteRegistry.cs](../../../src/Host/Remote/RemoteRegistry.cs) · [RemoteDirectory.cs](../../../src/Remote/RemoteDirectory.cs) · [SpacePolicy.cs](../../../src/Host/Remote/SpacePolicy.cs)

Checks · [RemoteRegistryTests.cs](../../../tests/Host/Remote/RemoteRegistryTests.cs) · [PreviousReleaseTests.cs](../../../tests/UI/PreviousReleaseTests.cs) · [RemoteClientTests.cs](../../../tests/Host/Remote/RemoteClientTests.cs)

### R03

**Live exercise** · Invitation cards support QR, copy, countdown, group notice and renewal. A single-use invite has a five-minute expiry and a limit of five failed attempts.

Rendered a group invitation, checked the countdown and replaced the link. Used a one-use link with the installed client. A second unused link was available at 293 seconds and rejected by the host at 304 seconds.

**Limits** · No physical camera decoded the QR image.

Implementation · [SettingsInvitation.cs](../../../src/Tcode/SettingsInvitation.cs) · [RemoteRegistry.cs](../../../src/Host/Remote/RemoteRegistry.cs) · [SettingsBrowserRemote.cs](../../../src/Tcode/SettingsBrowserRemote.cs)

Checks · [HostingFormsTests.cs](../../../tests/UI/HostingFormsTests.cs) · [RemoteRegistryTests.cs](../../../tests/Host/Remote/RemoteRegistryTests.cs) · [CommandTests.cs](../../../tests/Published/CommandTests.cs)

### R04

**Live exercise** · Version 3 links identify the endpoint and port, optional space or group, relay and Traverse sources. Paste or scan handles cancellation, invalid links and save errors. A superseded attempt cannot replace the new machine.

Paused a live manifest request and delivered another deep link. The first socket closed, the original invitation remained valid and only the selected host opened. Checked cancellation before committing the roster. Android emulator and iOS simulator exercised URL delivery and invalid links. Cancelled a completed pairing before attaching the view, then claimed a second endpoint only from its matching workspace. Ran all eight machine and invitation checks six times.

**Limits** · Physical camera permissions and scanning have not been exercised.

Implementation · [RemoteProtocol.cs](../../../src/Remote/RemoteProtocol.cs) · [RemoteClient.cs](../../../src/Remote/RemoteClient.cs) · [PairLinks.cs](../../../src/Tcode/PairLinks.cs) · [Machines.cs](../../../src/Tcode/Machines.cs) · [MachinesCompact.cs](../../../src/Tcode/MachinesCompact.cs) · [ConnectionCamera.cs](../../../src/Tcode/ConnectionCamera.cs) · [PairingCamera.cs](../../../src/Mobile/Android/PairingCamera.cs) · [PairingCamera.cs](../../../src/Mobile/iOS/PairingCamera.cs)

Checks · [PairLinksTests.cs](../../../tests/UI/PairLinksTests.cs) · [PairInviteTests.cs](../../../tests/UI/PairInviteTests.cs) · [MachineConnectionTests.cs](../../../tests/UI/MachineConnectionTests.cs) · [NativeHostingTests.cs](../../../tests/Host/Remote/NativeHostingTests.cs)

### R05

**Live exercise** · No path prompts for a typed IP using the invite port. Pair again replaces one saved endpoint and retains identity and hints without the invite secret. Older single-source records load.

Paired through an explicit address, saved a route, changed the listening port and paired the same identity again. Checked the roster still had one row per key. Loaded a single-source record and forgot one machine.

Implementation · [RemoteClient.cs](../../../src/Remote/RemoteClient.cs) · [RemoteDirectory.cs](../../../src/Remote/RemoteDirectory.cs) · [MachinesCompact.cs](../../../src/Tcode/MachinesCompact.cs) · [Machines.cs](../../../src/Tcode/Machines.cs)

Checks · [RemoteClientTests.cs](../../../tests/Host/Remote/RemoteClientTests.cs) · [NativeHostingTests.cs](../../../tests/Host/Remote/NativeHostingTests.cs) · [MachineConnectionTests.cs](../../../tests/UI/MachineConnectionTests.cs) · [CommandTests.cs](../../../tests/Published/CommandTests.cs)

### R06

**Live exercise** · The desktop supports command-line pairing and opening by saved ID. Pending data relocation blocks pairing. Fixed-host clients cannot add machines and unreadable lists report failure.

Ran --pair, --list-hosts, --connect and --forget. Interrupted relocation blocked pairing. Four corrupt roster shapes could neither spend an invitation nor rewrite the file. Browser clients stayed attached to their serving host.

Implementation · [DesktopCommands.cs](../../../src/Tcode/DesktopCommands.cs) · [ConnectionNative.cs](../../../src/Tcode/ConnectionNative.cs) · [ProfileRelocation.cs](../../../src/Host/Storage/ProfileRelocation.cs) · [RemoteDirectory.cs](../../../src/Remote/RemoteDirectory.cs)

Checks · [CommandTests.cs](../../../tests/Published/CommandTests.cs) · [MachineConnectionTests.cs](../../../tests/UI/MachineConnectionTests.cs) · [ProfileRelocationTests.cs](../../../tests/Host/Storage/ProfileRelocationTests.cs) · [NativeHostingTests.cs](../../../tests/Host/Remote/NativeHostingTests.cs)

### R07

**Live exercise** · Native iroh connections separate pairing and main protocols. Peer admission binds one main stream to a versioned device hello and host-selected principal. Framing streams compressed lines within bounds.

Connected the released GPUI client to the new host and Fuju to the released host over LAN. Reopened history, issued terminal commands and edited a thread. Checked independent compressed streams, large transfers and rejection paths.

Implementation · [IrohEndpoint.cs](../../../src/Remote/IrohEndpoint.cs) · [RemoteListener.cs](../../../src/Host/Remote/RemoteListener.cs) · [RemoteStreams.cs](../../../src/Host/Remote/RemoteStreams.cs) · [RemoteConnection.cs](../../../src/Remote/RemoteConnection.cs)

Checks · [NativeHostingTests.cs](../../../tests/Host/Remote/NativeHostingTests.cs) · [PreviousReleaseTests.cs](../../../tests/UI/PreviousReleaseTests.cs) · [RemoteClientTests.cs](../../../tests/Host/Remote/RemoteClientTests.cs)

### R08

**Live exercise** · Hosting followers receive changes made elsewhere. Device rows expose identity, platform, path and revocation. Revocation closes live connections and survives restart.

Paired and revoked devices on live endpoints. An open client saw access rejected and recovered only after fresh pairing. Checked the same host policy across browser sessions and native side streams.

Implementation · [NativeHosting.cs](../../../src/Host/Remote/NativeHosting.cs) · [RemoteRegistry.cs](../../../src/Host/Remote/RemoteRegistry.cs) · [RemoteListener.cs](../../../src/Host/Remote/RemoteListener.cs) · [SettingsBrowserRemote.cs](../../../src/Tcode/SettingsBrowserRemote.cs)

Checks · [NativeHostingTests.cs](../../../tests/Host/Remote/NativeHostingTests.cs) · [MachineConnectionTests.cs](../../../tests/UI/MachineConnectionTests.cs) · [BrowserServerTests.cs](../../../tests/Host/Web/BrowserServerTests.cs)

### R09

**Live exercise** · Path updates distinguish reconnecting, syncing and connected. Status text distinguishes LAN, tunnel, probing, relay region, timeout, unreachable, version mismatch, closed access and re-pairing.

Observed actual LAN and offline transitions and an isolated relay connection. Drove path and error labels with captured shapes including probing, region and protocol failure.

**Limits** · No physical phone moved from Wi-Fi to cellular.

Implementation · [MachineConnection.cs](../../../src/Tcode/MachineConnection.cs) · [WorkspaceConnection.cs](../../../src/Tcode/WorkspaceConnection.cs) · [RemoteConnection.cs](../../../src/Remote/RemoteConnection.cs)

Checks · [MachineConnectionTests.cs](../../../tests/UI/MachineConnectionTests.cs) · [MobileLifecycleTests.cs](../../../tests/UI/MobileLifecycleTests.cs) · [RelayTests.cs](../../../tests/Traverse/RelayTests.cs)

### R10

**Live exercise** · Network changes trigger probing. Park and return release an inactive endpoint and deliver eligible pending work after resuming. Successful paths update address and roster hints.

Parked endpoints, resumed two independent workspaces and checked exactly one receipt for each pending edit. Exercised Android emulator and iOS simulator foreground restoration and reconnection to a host on a different LAN port. Forwarded iroh through a loopback UDP gateway allowing only the original source mapping. The former connection switched ports and failed. The corrected handoff completed a ping. Ran that test and ten cold reconnects in each of 12 passes.

**Limits** · Emulators do not exercise physical network handover.

Implementation · [RemoteClient.cs](../../../src/Remote/RemoteClient.cs) · [IrohEndpoint.cs](../../../src/Remote/IrohEndpoint.cs) · [ConnectionNative.cs](../../../src/Tcode/ConnectionNative.cs) · [WorkspaceLifecycle.cs](../../../src/Tcode/WorkspaceLifecycle.cs)

Checks · [NativeHostingTests.cs](../../../tests/Host/Remote/NativeHostingTests.cs) · [MobileLifecycleTests.cs](../../../tests/UI/MobileLifecycleTests.cs) · [MachineConnectionTests.cs](../../../tests/UI/MachineConnectionTests.cs)

### R11

**Live exercise** · Workspace scope distinguishes empty, local, standalone, space and group choices. Machine actions include label, order, disconnect, include again and forget. Device preferences remember arrangement and collapse.

Paired two standalone hosts, forgot one, created a group, checked membership and restored grouped sidebar state. Exercised saved arrangement, hidden members and device preferences through mounted controls.

**Limits** · Group changes used isolated profiles on one machine.

Implementation · [Machines.cs](../../../src/Tcode/Machines.cs) · [MachinesCompact.cs](../../../src/Tcode/MachinesCompact.cs) · [SettingsGroup.cs](../../../src/Tcode/SettingsGroup.cs) · [DevicePreferences.cs](../../../src/Tcode/DevicePreferences.cs)

Checks · [SidebarIntegrationTests.cs](../../../tests/UI/SidebarIntegrationTests.cs) · [HostingFormsTests.cs](../../../tests/UI/HostingFormsTests.cs) · [MobileLifecycleTests.cs](../../../tests/UI/MobileLifecycleTests.cs) · [RemoteRegistryTests.cs](../../../tests/Host/Remote/RemoteRegistryTests.cs)

### R12

**Live exercise** · Host navigation restores machine-specific panes and pending threads. Changing the roster reconciles open links. Drafts follow the column’s machine.

Ran two real hosts with the same thread ID, parked and resumed the views and verified each host retained its own edit. Mounted grouped and split navigation and draft search.

Implementation · [Machines.cs](../../../src/Tcode/Machines.cs) · [WorkspaceLifecycle.cs](../../../src/Tcode/WorkspaceLifecycle.cs) · [DevicePreferences.cs](../../../src/Tcode/DevicePreferences.cs)

Checks · [MobileLifecycleTests.cs](../../../tests/UI/MobileLifecycleTests.cs) · [SidebarIntegrationTests.cs](../../../tests/UI/SidebarIntegrationTests.cs) · [DraftProjectPaletteTests.cs](../../../tests/UI/DraftProjectPaletteTests.cs)

### R13

**Live exercise** · DNS-SD advertises endpoint identity and display name on the bound UDP port. Browsing resolves the paired ID and releases a cancelled lookup. LAN remains usable when the manifest is unreachable.

Ran eight pairs of equal-name Linux servers with Traverse disabled. All 16 address-free pairings selected the requested key. The same saved client received a pong after restart on another port. The earlier single-query implementation failed at gaps below one second.

**Limits** · Multicast ran on one cloud LAN interface.

Implementation · [LocalDiscovery.cs](../../../src/Remote/LocalDiscovery.cs) · [RemoteListener.cs](../../../src/Host/Remote/RemoteListener.cs) · [RemoteClient.cs](../../../src/Remote/RemoteClient.cs)

Checks · [NativeHostingTests.cs](../../../tests/Host/Remote/NativeHostingTests.cs) · [RemoteClientTests.cs](../../../tests/Host/Remote/RemoteClientTests.cs)

### R14

**Live exercise** · Traverse settings edit, add, enable, disable and remove custom sources alongside the official source. Invitation sources distinguish omitted, explicitly off and deduplicated lists.

In Fuju, added two HTTP base addresses, rejected a duplicate, edited one, disabled and removed it, then switched the other off. Read traverse=off from the newly generated invitation.

Implementation · [SettingsTraverse.cs](../../../src/Tcode/SettingsTraverse.cs) · [HostSettings.cs](../../../src/Host/Preferences/HostSettings.cs) · [Traverse.cs](../../../src/Remote/Traverse.cs)

Checks · [TraverseSettingsTests.cs](../../../tests/UI/TraverseSettingsTests.cs) · [RemoteClientTests.cs](../../../tests/Host/Remote/RemoteClientTests.cs)

### R15

**Live exercise** · Manifest selection handles official bundled and cached revisions, separate custom caches and invalid downloads. Live refresh combines relay maps and lookup services. Device relays follow paired machines.

Exercised official revision selection, isolated custom caches, successful HTTP downloads, a bad manifest, live reconfiguration and cached fallback in the running client. Used an actual iroh relay for a separate transport check.

**Limits** · No public manifest was changed.

Implementation · [Traverse.cs](../../../src/Remote/Traverse.cs) · [RemoteDirectory.cs](../../../src/Remote/RemoteDirectory.cs) · [RemoteClient.cs](../../../src/Remote/RemoteClient.cs) · [RemoteListener.cs](../../../src/Host/Remote/RemoteListener.cs)

Checks · [RemoteClientTests.cs](../../../tests/Host/Remote/RemoteClientTests.cs) · [TraverseSettingsTests.cs](../../../tests/UI/TraverseSettingsTests.cs) · [NativeHostingTests.cs](../../../tests/Host/Remote/NativeHostingTests.cs)

### R16

**Live exercise** · Source details expose live, cached, bundled and failed states, last fetch and errors, home relay, region, latency and lookup checks. Publication checks read back published addresses.

Expanded independent rows from live HTTP responses, observed live, cached, lookup pending and unsupported-manifest states. Edited the failing source to a working URL. The unaffected row retained its expansion and cached timestamp.

**Limits** · The loopback UI run did not publish to a public relay.

Implementation · [SettingsTraverse.cs](../../../src/Tcode/SettingsTraverse.cs) · [Traverse.cs](../../../src/Remote/Traverse.cs) · [NativeHosting.cs](../../../src/Host/Remote/NativeHosting.cs)

Checks · [TraverseSettingsTests.cs](../../../tests/UI/TraverseSettingsTests.cs) · [RemoteClientTests.cs](../../../tests/Host/Remote/RemoteClientTests.cs)

### R17

**Live exercise** · Standalone Traverse loads TOML, prints a template or serves a development HTTP instance. Public manifests include peers, public host and port, region, pkarr and optional QUIC discovery.

Ran the standalone template and dev server on Linux loopback. Loaded TOML, inspected the generated manifest and tested explicit public names, peer ports and strict parsing.

Implementation · [Program.cs](../../../src/Traverse/Program.cs) · [Config.cs](../../../src/Traverse/Config.cs) · [Instance.cs](../../../src/Traverse/Instance.cs)

Checks · [InstanceTests.cs](../../../tests/Traverse/InstanceTests.cs)

### R18

**Live exercise** · TLS modes cover ACME, manual and reloaded certificates, or a TLS-terminating proxy. Service startup coordinates relay limits, QUIC and an optional metrics listener. Region policy accounts for active clients.

Ran TLS-ALPN-01 against Pebble 2.10.3 with a private CA, then checked the cached certificate. Ran manual TLS and the native relay. Exercised proxy header trust, region limits and shutdown releasing sockets.

**Limits** · No public CA account or DNS zone was used.

Implementation · [Certificates.cs](../../../src/Traverse/Certificates.cs) · [RelayWorker.cs](../../../src/Traverse/RelayWorker.cs) · [RelayProxy.cs](../../../src/Traverse/RelayProxy.cs) · [Instance.cs](../../../src/Traverse/Instance.cs)

Checks · [InstanceTests.cs](../../../tests/Traverse/InstanceTests.cs) · [RelayTests.cs](../../../tests/Traverse/RelayTests.cs)

### R19

**Live exercise** · Signed pkarr records use bounded reads and writes, durable storage and eviction. Endpoint discovery works through the self-hosted relay.

The old Traverse binary accepted 75 signed records from C#. Imported its redb file and compared all 75 byte-for-byte. Tested eviction and throttling. Two endpoints exchanged data using signed lookup and a private iroh-relay 1.7.0.

Implementation · [Pkarr.cs](../../../src/Remote/Pkarr.cs) · [PacketService.cs](../../../src/Traverse/PacketService.cs) · [PacketStore.cs](../../../src/Traverse/PacketStore.cs) · [LegacyPkarr.cs](../../../src/Traverse/LegacyPkarr.cs)

Checks · [InstanceTests.cs](../../../tests/Traverse/InstanceTests.cs) · [LegacyTests.cs](../../../tests/Traverse/LegacyTests.cs)

### R20

**Live exercise** · Space management starts empty. Rename, delete and project membership update affected members. Share from a project supports existing or new spaces and a shared badge.

In a mounted Fuju workspace, opened the project menu, changed a thread while it was open, then created a space and shared the project. Shared with a second space, renamed it, checked both names on the badge, unshared the first and deleted each independently.

Implementation · [Sidebar.cs](../../../src/Tcode/Sidebar.cs) · [SidebarProjectActions.cs](../../../src/Tcode/SidebarProjectActions.cs) · [SettingsHostingForms.cs](../../../src/Tcode/SettingsHostingForms.cs) · [SettingsRemote.cs](../../../src/Tcode/SettingsRemote.cs) · [RemoteRegistry.cs](../../../src/Host/Remote/RemoteRegistry.cs)

Checks · [SharedProjectVisibilityTests.cs](../../../tests/UI/SharedProjectVisibilityTests.cs) · [HostingFormsTests.cs](../../../tests/UI/HostingFormsTests.cs) · [SpaceMembershipTests.cs](../../../tests/UI/SpaceMembershipTests.cs)

### R21

**Live exercise** · Space links have independent QR, copy, enable, disable and regenerate actions. Availability also depends on pairing and link validity. Existing members can remain connected through link changes.

Displayed a generated QR, copied the invitation, regenerated it, and paired a second profile from the new copy. Used iroh to check a disabled link, the stale link after rotation and uninterrupted member access.

**Limits** · The copied invitation was redeemed directly. No physical camera was used.

Implementation · [SettingsRemote.cs](../../../src/Tcode/SettingsRemote.cs) · [SettingsInvitation.cs](../../../src/Tcode/SettingsInvitation.cs) · [RemoteRegistry.cs](../../../src/Host/Remote/RemoteRegistry.cs)

Checks · [SharedProjectVisibilityTests.cs](../../../tests/UI/SharedProjectVisibilityTests.cs) · [SpaceMembershipTests.cs](../../../tests/UI/SpaceMembershipTests.cs) · [RemoteRegistryTests.cs](../../../tests/Host/Remote/RemoteRegistryTests.cs)

### R22

**Live exercise** · Move a member to another space or remove it, with regeneration selected by default. One space per device grant carries member identity and policy revision.

Moved a live reader between two spaces over iroh. The old stream closed. Reconnected, read the new project and rejected a subscription to the old space. A rename updated the saved machine. Removal rotated its link and refused reconnect. A second device kept its independent grant.

**Limits** · The test drove the owner protocol. The remove dialog starts with rotation selected.

Implementation · [RemoteRegistry.cs](../../../src/Host/Remote/RemoteRegistry.cs) · [RemoteListener.cs](../../../src/Host/Remote/RemoteListener.cs) · [RemoteClient.cs](../../../src/Remote/RemoteClient.cs) · [Connection.cs](../../../src/Tcode/Connection.cs) · [SettingsRemote.cs](../../../src/Tcode/SettingsRemote.cs)

Checks · [SpaceMembershipTests.cs](../../../tests/UI/SpaceMembershipTests.cs) · [RemoteRegistryTests.cs](../../../tests/Host/Remote/RemoteRegistryTests.cs)

### R23

**Live exercise** · Hide from Threads controls the sidebar projection independently of grants. Scoped index and home expose the host home and allowed projects.

Hid one of two memberships. Pinned, active and settled counts changed only in the combined list. Both shelves remained available by project. Verified that a device retained its space index and received its host home, including a Windows-style home in the client.

**Limits** · The Windows-style path check uses a controlled snapshot.

Implementation · [Sidebar.cs](../../../src/Tcode/Sidebar.cs) · [ThreadBrowser.cs](../../../src/Tcode/ThreadBrowser.cs) · [ArrangeThreads.cs](../../../src/Tcode/ArrangeThreads.cs) · [PreferencesModule.cs](../../../src/Host/Preferences/PreferencesModule.cs) · [Replica.cs](../../../src/Tcode/Replica.cs)

Checks · [SharedProjectVisibilityTests.cs](../../../tests/UI/SharedProjectVisibilityTests.cs) · [SpaceMembershipTests.cs](../../../tests/UI/SpaceMembershipTests.cs) · [ReplicaTests.cs](../../../tests/UI/ReplicaTests.cs)

### R24

**Live exercise** · New spaces start with no agent grants, no unrestricted modes and optional tools disabled. Provider, profile, model and ACP rules apply to both selected and live setups. Draft choices adapt to allowed defaults.

Opened a fresh space from two independently paired Linux clients. Confirmed an empty grant blocks sends. A grant for one custom model selected it for the draft and refused the other. Switched between accounts using the same model. Revoking the first interrupted the process before a new launch under the second account. Checked the named ACP grant in a scoped subscription.

**Limits** · The running Codex child was a C# protocol fixture. The ACP grant check used a controlled catalog.

Implementation · [SpacePolicy.cs](../../../src/Host/Remote/SpacePolicy.cs) · [RemoteAccess.cs](../../../src/Host/Remote/RemoteAccess.cs) · [SessionModule.cs](../../../src/Host/Sessions/SessionModule.cs) · [SessionSelection.cs](../../../src/Host/Sessions/SessionSelection.cs) · [Protocol.cs](../../../src/Host/Protocol.cs)

Checks · [SpaceSessionTests.cs](../../../tests/Host/Remote/SpaceSessionTests.cs) · [RemoteRegistryTests.cs](../../../tests/Host/Remote/RemoteRegistryTests.cs) · [ScopedProviderTests.cs](../../../tests/Host/Protocol/ScopedProviderTests.cs)

### R25

**Live exercise** · Any, no unrestricted and reviewed-only modes filter permissions. Reviewed-only turns decline non-plan approvals, preserving plan decisions. Queue holds preserve blocked input.

Held a turn open on one iroh device and enqueued a message from the second. Removed the grant, saw interruption and one blocked entry, then restored the grant. The provider received it exactly once. Its command approval was declined. A Claude plan remained pending across three policy edits until a second device approved it.

**Limits** · Controlled Codex and Claude subprocesses issued the approval requests.

Implementation · [SpacePolicy.cs](../../../src/Host/Remote/SpacePolicy.cs) · [SessionEvents.cs](../../../src/Host/Sessions/SessionEvents.cs) · [ProviderLifecycle.cs](../../../src/Host/Sessions/ProviderLifecycle.cs) · [TurnCommands.cs](../../../src/Host/Sessions/TurnCommands.cs) · [TurnQueue.cs](../../../src/Host/Sessions/TurnQueue.cs)

Checks · [SpaceSessionTests.cs](../../../tests/Host/Remote/SpaceSessionTests.cs) · [RemoteRegistryTests.cs](../../../tests/Host/Remote/RemoteRegistryTests.cs)

### R26

**Live exercise** · Scoped topics and terminals require the right session and terminal owner. Remote Git and PR actions have a separate permission. Preview and Computer Use follow the current turn.

A real shell created a file after its draft owner enabled terminals. Another device could not read the tab, a different draft could not close it and a later revocation blocked resubscription. Read an untracked Git diff with remote operations off. Push and PR queries were refused. Toggled Preview, Computer Use and PR access one at a time and checked the HTTP result of each tool listing during a turn.

**Limits** · A controlled Claude process kept the turn open. This check did not grant any external account access.

Implementation · [RemoteAccess.cs](../../../src/Host/Remote/RemoteAccess.cs) · [TerminalWorkspaces.cs](../../../src/Host/Tools/Terminals/TerminalWorkspaces.cs) · [McpServer.cs](../../../src/Host/Tools/Mcp/McpServer.cs) · [McpGateway.cs](../../../src/Host/Tools/Mcp/McpGateway.cs) · [ToolValues.cs](../../../src/Host/Tools/ToolValues.cs)

Checks · [SpaceSessionTests.cs](../../../tests/Host/Remote/SpaceSessionTests.cs) · [TerminalTests.cs](../../../tests/Host/Tools/TerminalTests.cs) · [McpTests.cs](../../../tests/Host/Tools/McpTests.cs)

### R27

**Live exercise** · Draft location and ownership follow device and workspace. Search filters before limiting. Allowed paths distinguish workspace, descendants and attachments. Sender attribution survives queueing.

Two clients received different drafts for the same checkout. One could not change the other's text. Queued input kept its name through interruption and the committed transcript had both authors in order. Queried the index over iroh with a one-hit limit. Separate local storage checks covered visibility before limiting, workspace descendants, symlinks and per-thread upload ownership.

**Limits** · The provider acknowledgement came from a controlled subprocess.

Implementation · [SessionProjects.cs](../../../src/Host/Sessions/SessionProjects.cs) · [TurnQueue.cs](../../../src/Host/Sessions/TurnQueue.cs) · [TurnInput.cs](../../../src/Host/Sessions/TurnInput.cs) · [WorkspaceAccess.cs](../../../src/Host/SourceControl/WorkspaceAccess.cs) · [SessionSearch.cs](../../../src/Host/History/SessionSearch.cs)

Checks · [SpaceSessionTests.cs](../../../tests/Host/Remote/SpaceSessionTests.cs) · [HostFilesTests.cs](../../../tests/Host/SourceControl/HostFilesTests.cs) · [SessionSearchTests.cs](../../../tests/Host/Sessions/SessionSearchTests.cs) · [OriginalStreamTests.cs](../../../tests/UI/OriginalStreamTests.cs)

### R28

**Live exercise** · Create or join a named group by invitation and optional address. Warn about devices brought along. Full devices and the local client enter the roster. Pairing with one member reaches others and survives its departure.

Formed a group with fresh desktop profiles and opened the destination over iroh without a second pairing step. Verified the grant including the local client and a full phone, excluding a space-only guest, and checked both identities after reload.

**Limits** · One physical phone using an independent internet connection remains untested.

Implementation · [SettingsHostingForms.cs](../../../src/Tcode/SettingsHostingForms.cs) · [MachineRoster.cs](../../../src/Host/Remote/MachineRoster.cs) · [RemoteRegistry.cs](../../../src/Host/Remote/RemoteRegistry.cs) · [Machines.cs](../../../src/Tcode/Machines.cs)

Checks · [HostingFormsTests.cs](../../../tests/UI/HostingFormsTests.cs) · [RemoteRegistryTests.cs](../../../tests/Host/Remote/RemoteRegistryTests.cs) · [ProjectMoveTests.cs](../../../tests/UI/ProjectMoveTests.cs)

### R29

**Live exercise** · Roster synchronization reconciles membership and address hints. Concurrent changes preserve removals and later re-pairing, labels and clearing labels. Leave preserves direct pairing.

Stopped Studio, labelled it from a second host and revoked its paired client. Reopened the same profile on its UDP port. Both changes arrived, and reconnect failed until a fresh pairing. Cleared the label from Studio, connected back to the other machine and successfully pinged Studio directly after group removal.

**Limits** · Both machines used Linux loopback. Concurrent ledger merges were also checked against controlled roster revisions.

Implementation · [MachineRoster.cs](../../../src/Host/Remote/MachineRoster.cs) · [MachineTransport.cs](../../../src/Host/Remote/MachineTransport.cs) · [NativeHosting.cs](../../../src/Host/Remote/NativeHosting.cs) · [RemoteDirectory.cs](../../../src/Remote/RemoteDirectory.cs)

Checks · [NativeHostingTests.cs](../../../tests/Host/Remote/NativeHostingTests.cs) · [RemoteRegistryTests.cs](../../../tests/Host/Remote/RemoteRegistryTests.cs)

### R30

**Live exercise** · New group devices declined while pairing is off retain the membership version and can be admitted individually. Group device access can be Operate, View or None with confirmation for reductions.

Paired a new client on Studio while its peer had pairing disabled. Enabling pairing alone did not admit the client. Admitted it by device ID, renamed a real thread, then reduced access to View and None. The old streams closed on each change and the reconnect reflected the new role.

**Limits** · Confirmation UI was checked separately from transport enforcement.

Implementation · [MachineRoster.cs](../../../src/Host/Remote/MachineRoster.cs) · [NativeHosting.cs](../../../src/Host/Remote/NativeHosting.cs) · [SettingsHostingForms.cs](../../../src/Tcode/SettingsHostingForms.cs) · [RemoteRegistry.cs](../../../src/Host/Remote/RemoteRegistry.cs)

Checks · [SpaceSessionTests.cs](../../../tests/Host/Remote/SpaceSessionTests.cs) · [RemoteRegistryTests.cs](../../../tests/Host/Remote/RemoteRegistryTests.cs) · [HostingFormsTests.cs](../../../tests/UI/HostingFormsTests.cs)

### R31

**Live exercise** · Viewers can read supported topics and history. Mutations, terminal subscriptions, uploads and hosting controls are refused. Closed group access is distinct from a space grant.

A group viewer could subscribe to scope and read earlier messages. Renames, terminal subscriptions, uploads and hosting actions were refused. With group access closed, the independently paired space client still renamed a thread and its sibling reconnected with space scope. Checked the read-only Settings surface.

Implementation · [RemoteAccess.cs](../../../src/Host/Remote/RemoteAccess.cs) · [HostRuntime.cs](../../../src/Host/HostRuntime.cs) · [MachineRoster.cs](../../../src/Host/Remote/MachineRoster.cs) · [SettingsAccess.cs](../../../src/Tcode/SettingsAccess.cs)

Checks · [SpaceSessionTests.cs](../../../tests/Host/Remote/SpaceSessionTests.cs) · [SettingsAccessTests.cs](../../../tests/UI/SettingsAccessTests.cs) · [NativeHostingTests.cs](../../../tests/Host/Remote/NativeHostingTests.cs)

### R32

**Live exercise** · Thread and project acceptance default to on and off respectively. Only Operate enables them. Machine streams require membership and keep ping and replies available independently.

A new group accepted threads and refused project handoff by default. View disabled both. Switched off new work on Studio with a child running. The lead could no longer list projects there. The existing report and watch still reached the lead. A real project offer changed from blocked to accepted only after opt-in.

**Limits** · The child ran a controlled Codex process.

Implementation · [MachineTransport.cs](../../../src/Host/Remote/MachineTransport.cs) · [MachineRoster.cs](../../../src/Host/Remote/MachineRoster.cs) · [MachineControl.cs](../../../src/Host/Remote/MachineControl.cs) · [MachineCallbacks.cs](../../../src/Host/Remote/MachineCallbacks.cs) · [ProjectMoves.cs](../../../src/Host/Remote/Moves/ProjectMoves.cs)

Checks · [NativeHostingTests.cs](../../../tests/Host/Remote/NativeHostingTests.cs) · [SpaceSessionTests.cs](../../../tests/Host/Remote/SpaceSessionTests.cs) · [MachineDeliveryTests.cs](../../../tests/Host/Tools/MachineDeliveryTests.cs) · [ProjectTransferTests.cs](../../../tests/Host/Remote/ProjectTransferTests.cs)

### R33

**Live exercise** · Control → Machines gates outbound calls and excludes space turns. Machine listing reports label, actual name, local flag, reachability, acceptance and version match. Receiving Control checks its own settings.

Disabled outgoing machine control on the lead and incoming Control on its peer separately. A space turn was refused. Compared the Lab label with the Studio host name and live status. Offline returned unreachable. A separate pair of Linux processes built with protocol constants 38 and 37 reported the peer as reachable with a different version. Listing its projects returned protocol_mismatch.

**Limits** · The v37 process was a local build of the C# host with a changed constant. Published v38 interoperability is covered separately.

Implementation · [MachineControl.cs](../../../src/Host/Remote/MachineControl.cs) · [MachineTransport.cs](../../../src/Host/Remote/MachineTransport.cs) · [ControlDispatch.cs](../../../src/Host/Tools/Control/ControlDispatch.cs)

Checks · [MachineDeliveryTests.cs](../../../tests/Host/Tools/MachineDeliveryTests.cs) · [NativeHostingTests.cs](../../../tests/Host/Remote/NativeHostingTests.cs)

### R34

**Live exercise** · Remote Control operations include listings, thread reads, outlines, item search, messages, input, watches and limited queue controls. Approval and settlement require an owned subagent. Local-only tools stay local.

Read the remote outline, command output and matching line over HTTP MCP and iroh. Answered an input question, queued the same message twice with one request ID, confirmed one entry, steered it once and declined the child's tool request. Verified the lead boundary separately in Control checks.

**Limits** · The process generated controlled Codex events. It wrote the selected format and decision to the disposable checkout.

Implementation · [ControlDispatch.cs](../../../src/Host/Tools/Control/ControlDispatch.cs) · [ControlRespond.cs](../../../src/Host/Tools/Control/ControlRespond.cs) · [ControlOperate.cs](../../../src/Host/Tools/Control/ControlOperate.cs) · [ControlHistory.cs](../../../src/Host/Tools/Control/ControlHistory.cs) · [MachineControl.cs](../../../src/Host/Remote/MachineControl.cs)

Checks · [MachineDeliveryTests.cs](../../../tests/Host/Tools/MachineDeliveryTests.cs) · [ControlTests.cs](../../../tests/Host/Tools/ControlTests.cs)

### R35

**Live exercise** · Starting work elsewhere returns a machine-qualified link, title, directory, branch and creation status. One target root thread per request is retained. A collaboration keeps its subagents local.

Started a remote review under a named lead. Repeating the start returned the same qualified link with created false, and the lead kept one child reference. Read the child through Control. Verified parsing and activation of links with a machine and position.

**Limits** · Link activation used a separate mounted client with a real project handoff. A collaboration attempting a remote subagent was checked in the dispatch code.

Implementation · [ControlOperate.cs](../../../src/Host/Tools/Control/ControlOperate.cs) · [MachineControl.cs](../../../src/Host/Remote/MachineControl.cs) · [AgentPanel.cs](../../../src/Tcode/AgentPanel.cs) · [MarkdownTarget.cs](../../../src/Tcode/MarkdownTarget.cs)

Checks · [ControlTests.cs](../../../tests/Host/Tools/ControlTests.cs) · [MachineDeliveryTests.cs](../../../tests/Host/Tools/MachineDeliveryTests.cs) · [ToolCardTests.cs](../../../tests/UI/ToolCardTests.cs) · [ProjectMoveTests.cs](../../../tests/UI/ProjectMoveTests.cs)

### R36

**Live exercise** · Remote report delivery retries when the lead returns. Report receipts resolve against the originating machine. Child removal and watch firings send separate callbacks.

Disconnected the lead host after the child asked for approval. The child finished offline and retained a pending report. Once the lead came back it received one report and one completion notification, each qualified with the source machine. The remote report and both watches cleared after acknowledgement.

**Limits** · A controlled Codex process accepted the callbacks. The network interruption used host settings on Linux loopback.

Implementation · [MachineCallbacks.cs](../../../src/Host/Remote/MachineCallbacks.cs) · [AgentReports.cs](../../../src/Host/Sessions/AgentReports.cs) · [TurnQueue.cs](../../../src/Host/Sessions/TurnQueue.cs) · [ControlDispatch.cs](../../../src/Host/Tools/Control/ControlDispatch.cs)

Checks · [MachineDeliveryTests.cs](../../../tests/Host/Tools/MachineDeliveryTests.cs) · [ControlTests.cs](../../../tests/Host/Tools/ControlTests.cs)

### R37

**Live exercise** · Pending remote actions preserve interrupt or cancel while unreachable. Agents controls prioritize cancel and allow settlement after a report or failure. Watch cancellation is machine-specific.

Disabled the destination, sent an interrupt and a queue edit, then cancelled. Only the interrupt was eligible for deferred delivery. A later interrupt did not replace the cancellation. On reconnect the child stopped and the pending marker cleared. Settled a reported child and checked targeted watch cancellation on both machines.

**Limits** · Agent output came from a controlled process.

Implementation · [MachineOperations.cs](../../../src/Host/Remote/MachineOperations.cs) · [MachineControl.cs](../../../src/Host/Remote/MachineControl.cs) · [MachineTransport.cs](../../../src/Host/Remote/MachineTransport.cs) · [AgentPanel.cs](../../../src/Tcode/AgentPanel.cs) · [AgentRoster.cs](../../../src/Tcode/AgentRoster.cs)

Checks · [MachineDeliveryTests.cs](../../../tests/Host/Tools/MachineDeliveryTests.cs) · [ControlTests.cs](../../../tests/Host/Tools/ControlTests.cs)

### R38

**Live exercise** · Preview and SSH use separate permissions on an authenticated connection. Bounded native tunnels report unavailability. Duplex traffic preserves half-close and reconnect failures.

Transferred data in both directions through a TCP listener and encrypted native stream. Closed the write half before reading the reply. Refused ungranted preview and editor streams while the primary client kept responding.

**Limits** · No public service was exposed.

Implementation · [RemoteConnection.cs](../../../src/Remote/RemoteConnection.cs) · [RemoteStreams.cs](../../../src/Host/Remote/RemoteStreams.cs) · [RemotePreview.cs](../../../src/Remote/RemotePreview.cs)

Checks · [NativeHostingTests.cs](../../../tests/Host/Remote/NativeHostingTests.cs) · [RemotePreviewTests.cs](../../../tests/Host/Remote/RemotePreviewTests.cs)

### R39

**Live exercise** · Logical preview URLs map remote loopback services. Proxy and mapped routes support CONNECT, WebSocket upgrades, unreachable-target errors and cleanup on close.

Mapped loopback addresses round trip. Relayed chunked HTTP, CONNECT and a 101 upgrade carrying data. Verified half-close, dropping hop-by-hop headers and refusal after disposing the mapping.

**Limits** · The WebSocket service was local. A framework hot-reload server was not used.

Implementation · [RemotePreview.cs](../../../src/Remote/RemotePreview.cs) · [PreviewRequest.cs](../../../src/Remote/PreviewRequest.cs) · [ConnectionPreview.cs](../../../src/Tcode/ConnectionPreview.cs)

Checks · [RemotePreviewTests.cs](../../../tests/Host/Remote/RemotePreviewTests.cs) · [PreviewTests.cs](../../../tests/Host/Tools/PreviewTests.cs)

### R40

**Live exercise** · When available, in-process SSH retains a host key and serves over the existing stream. Shell, execution, PTY, environment and resize include exit status and process lifecycle.

Verified the persistent Ed25519 identity on an actual inner SSH connection. Requested an interactive terminal and resize. On Linux the command saw 40 rows and 110 columns and returned exit status 7. Zed 1.32.0 stalled when logs entered its framed stream. Reproduced 2,097,200 mixed bytes, then verified 1,048,607 binary bytes and 1,048,593 diagnostics separately across SSH window adjustments in eight runs.

Implementation · [EditorHostKey.cs](../../../src/Host/Remote/EditorHostKey.cs) · [EditorServer.cs](../../../src/Host/Remote/EditorServer.cs) · [RemoteStreams.cs](../../../src/Host/Remote/RemoteStreams.cs) · [EditorOutput.cs](../../../src/Host/Remote/EditorOutput.cs)

Checks · [NativeHostingTests.cs](../../../tests/Host/Remote/NativeHostingTests.cs) · [EditorSessionTests.cs](../../../tests/Host/Remote/EditorSessionTests.cs)

### R41

**Live exercise** · SFTP paths support Windows and Unix. Operations include file access, directory listing, attributes, rename, remove, realpath and readlink.

An SFTP v3 client created, wrote, closed, renamed, listed, resolved and deleted a Unicode file inside the authenticated session. The Windows runner also uses a drive-qualified path.

**Limits** · The SFTP test uses a protocol client. The Linux graphical editor below uses its own remote server for edits.

Implementation · [EditorServer.cs](../../../src/Host/Remote/EditorServer.cs)

Checks · [EditorSessionTests.cs](../../../tests/Host/Remote/EditorSessionTests.cs)

### R42

**Live exercise** · Open in Zed follows the pane’s machine and editor grant. Windows paths use the home from scope and report outside-home paths. The notice can be suppressed per device.

Checked home-relative Windows paths, refused an outside-home path, read host home on a real scope and replaced a private replica with a restricted one. In [Zed on Linux](../../fuju-comparison/additional.md#opening-remote-projects-in-zed) opened notes/Agenda.md on Atlas and Boreal via the Fuju header, saved a different line on each, compared files on disk, then read Atlas from a second device profile. Suppressing the notice on the first left it visible on the second.

**Limits** · The Windows path checks ran in code. Did not open the Windows Zed GUI or use a real Windows space member.

Implementation · [Editor.cs](../../../src/Tcode/Editor.cs) · [EditorBridge.cs](../../../src/Remote/Editor/EditorBridge.cs) · [PreferencesModule.cs](../../../src/Host/Preferences/PreferencesModule.cs)

Checks · [EditorBridgeTests.cs](../../../tests/Host/Remote/EditorBridgeTests.cs) · [SpaceMembershipTests.cs](../../../tests/UI/SpaceMembershipTests.cs) · [ReplicaTests.cs](../../../tests/UI/ReplicaTests.cs)

### R43

**Live exercise** · Editor setup checks the CLI, writes Tcode’s SSH configuration, updates existing Zed JSON with comments and opens a machine-specific grant for the intended editor.

Checked named pipe peer identity, SSH argument parsing, isolation of known hosts, comment-preserving settings edits, stable nicknames and independent entries. Ran a real authenticated SSH command. Reopened a project with the official Linux Zed already running. The fixture comment, telemetry options and existing connection survived. Found exactly two generated entries and two known hosts after switching machines. Also tested a cold editor launch.

**Limits** · Zed’s release service was unreachable. Preinstalled the matching SHA-256-verified remote server in both isolated host homes.

Implementation · [EditorBridge.cs](../../../src/Remote/Editor/EditorBridge.cs) · [EditorServer.cs](../../../src/Host/Remote/EditorServer.cs)

Checks · [EditorBridgeTests.cs](../../../tests/Host/Remote/EditorBridgeTests.cs) · [NativeHostingTests.cs](../../../tests/Host/Remote/NativeHostingTests.cs)

### R44

**Live exercise** · Original files, item images and withheld history records carry length, optional MIME and dimensions. Native readers and browser readers stream separately. Native viewers cannot open this side stream. Final checks revisit source identity and permission.

Cancelled a PDF after its first block, retried, compared every byte and read a PNG with MIME and dimensions plus its original history record. Paused a separate stream, got a simultaneous pong, removed the project, then confirmed the stream and all three reads after reconnect failed. Opened a paired workspace with a history record larger than the 16 MiB frame limit. Cancelled a pending load, retried and read the full message. Verified a superseded placeholder at the same row cannot accept the old result.

**Limits** · Revocation used a paused native stream on loopback.

Implementation · [ConnectionOriginal.cs](../../../src/Tcode/ConnectionOriginal.cs) · [RemoteConnection.cs](../../../src/Remote/RemoteConnection.cs) · [RemoteStreams.cs](../../../src/Host/Remote/RemoteStreams.cs) · [HistoryModule.cs](../../../src/Host/History/HistoryModule.cs) · [ConversationWithheld.cs](../../../src/Tcode/ConversationWithheld.cs) · [ImageViewer.cs](../../../src/Tcode/ImageViewer.cs)

Checks · [OriginalStreamTests.cs](../../../tests/UI/OriginalStreamTests.cs) · [TimelineProjectionTests.cs](../../../tests/UI/TimelineProjectionTests.cs) · [ImageViewerTests.cs](../../../tests/UI/ImageViewerTests.cs) · [NativeHostingTests.cs](../../../tests/Host/Remote/NativeHostingTests.cs) · [IncompleteSessionTests.cs](../../../tests/Host/Storage/IncompleteSessionTests.cs)

### R45

**Live exercise** · The resettable device threshold defaults to 2 MiB. Larger files and images require confirmation through a tunnel and are refused on a relay or unknown path. Local and LAN transfers skip this threshold.

Sent and removed a 2,097,169-byte attachment from Chromium over HTTPS. Confirmed LAN classification on iroh, exercised threshold changes and refusal or confirmation for tunnel, relay and unknown paths in the decision tests.

**Limits** · Real traffic over a metered tunnel and a public relay was not used.

Implementation · [AttachmentUpload.cs](../../../src/Tcode/AttachmentUpload.cs) · [ConversationAttachments.cs](../../../src/Tcode/ConversationAttachments.cs) · [DevicePreferences.cs](../../../src/Tcode/DevicePreferences.cs) · [SettingsDevice.cs](../../../src/Tcode/SettingsDevice.cs) · [ConnectionNative.cs](../../../src/Tcode/ConnectionNative.cs) · [ConnectionBrowser.cs](../../../src/Tcode/ConnectionBrowser.cs) · [BrowserServer.cs](../../../src/Host/Web/BrowserServer.cs)

Checks · [DeviceSettingsTests.cs](../../../tests/UI/DeviceSettingsTests.cs) · [OriginalStreamTests.cs](../../../tests/UI/OriginalStreamTests.cs) · [AttachmentUploadTests.cs](../../../tests/UI/AttachmentUploadTests.cs) · [BrowserTests.cs](../../../tests/Published/BrowserTests.cs)

### R46

**Live exercise** · Choose another machine and edit its suggested destination. Preview reports branches, size, dirty checkouts, active and archived counts, optional ignored files, relay use and target readiness.

Used the sidebar to inspect two branches, a dirty checkout, live and archived counts, and an opted-in ignored file. Changed the suggested folder, fixed a conflict without losing the selection, moved the repository over iroh and inspected the result.

**Limits** · The relay warning used controlled input. The actual transfer was over LAN.

Implementation · [ProjectMoveDialog.cs](../../../src/Tcode/ProjectMoveDialog.cs) · [ProjectMovePreview.cs](../../../src/Tcode/ProjectMovePreview.cs) · [ProjectMoves.cs](../../../src/Host/Remote/Moves/ProjectMoves.cs) · [MoveGit.cs](../../../src/Host/Remote/Moves/MoveGit.cs)

Checks · [ProjectMoveTests.cs](../../../tests/UI/ProjectMoveTests.cs) · [ProjectTransferTests.cs](../../../tests/Host/Remote/ProjectTransferTests.cs) · [ProjectArchiveTests.cs](../../../tests/Host/Remote/ProjectArchiveTests.cs)

### R47

**Live exercise** · Blockers include Quick Chat, nested checkout, running work, approvals, queued input, open terminals, merge, missing checkout and incompatible or unavailable targets. Destination checks reject existing thread IDs, nested paths and occupied directories.

Checked an occupied target, project receipt disabled at the destination and a missing history attachment on a disposable project. Held a terminal open with a missing checkout. Closing the terminal left the checkout blocker and returning the thread to its original folder unblocked the move. Checked singular, plural and path labels for every blocker in English, Japanese and Chinese.

**Limits** · Incompatible versions and every concurrent harness state were not each exercised during a live transfer.

Implementation · [MoveHolds.cs](../../../src/Host/Remote/Moves/MoveHolds.cs) · [MovePlacement.cs](../../../src/Host/Remote/Moves/MovePlacement.cs) · [ProjectMoves.cs](../../../src/Host/Remote/Moves/ProjectMoves.cs) · [SettingsProjectMoves.cs](../../../src/Tcode/SettingsProjectMoves.cs) · [ProjectMovePreview.cs](../../../src/Tcode/ProjectMovePreview.cs)

Checks · [ProjectTransferTests.cs](../../../tests/Host/Remote/ProjectTransferTests.cs) · [ProjectArchiveTests.cs](../../../tests/Host/Remote/ProjectArchiveTests.cs) · [ProjectMoveTests.cs](../../../tests/UI/ProjectMoveTests.cs)

### R48

**Live exercise** · In-flight moves restrict conflicting project and thread changes while retaining read marks and panel state. Progress distinguishes preparation, code, threads, commit, pause, cancellation and end states.

Observed preparing, code, threads and commit progress. A read mark survived during transfer and a concurrent rename was rejected.

**Limits** · The second observer used host events.

Implementation · [MoveHolds.cs](../../../src/Host/Remote/Moves/MoveHolds.cs) · [TransferDriver.cs](../../../src/Host/Remote/Moves/TransferDriver.cs) · [SettingsProjectMoves.cs](../../../src/Tcode/SettingsProjectMoves.cs)

Checks · [ProjectTransferTests.cs](../../../tests/Host/Remote/ProjectTransferTests.cs) · [ProjectMoveTests.cs](../../../tests/UI/ProjectMoveTests.cs)

### R49

**Live exercise** · Git snapshots and plain directories travel as different archives. Checkout restoration covers dirty states, linked and detached worktrees and remotes. Ignored-file selection follows worktree inclusion rules.

Compared plain and Git projects. Preserved empty directories, staged and unstaged changes, untracked and selected ignored files, branch and detached worktrees, remotes and original refs. Checked the separate index blob and working copy after a sidebar transfer to a second host.

Implementation · [MoveArchives.cs](../../../src/Host/Remote/Moves/MoveArchives.cs) · [MoveTar.cs](../../../src/Host/Remote/Moves/MoveTar.cs) · [MoveGit.cs](../../../src/Host/Remote/Moves/MoveGit.cs) · [MoveArrival.cs](../../../src/Host/Remote/Moves/MoveArrival.cs)

Checks · [ProjectArchiveTests.cs](../../../tests/Host/Remote/ProjectArchiveTests.cs) · [ProjectTransferTests.cs](../../../tests/Host/Remote/ProjectTransferTests.cs) · [ProjectMoveTests.cs](../../../tests/UI/ProjectMoveTests.cs)

### R50

**Live exercise** · Parts carry length and SHA-256. Chunk writes return the stored offset when progress differs. Journals restore outstanding work after restart.

Stopped a sender with a partially staged 5 MiB part. Reopened the sender alone and both hosts with the same endpoint in separate runs. Verified the retained offset and final bytes, move ID and thread count in six consecutive runs. Checked rejection of a damaged archive by SHA-256.

**Limits** · A port change during a move was not exercised.

Implementation · [MoveArchives.cs](../../../src/Host/Remote/Moves/MoveArchives.cs) · [MoveStage.cs](../../../src/Host/Remote/Moves/MoveStage.cs) · [MoveState.cs](../../../src/Host/Remote/Moves/MoveState.cs) · [TransferDriver.cs](../../../src/Host/Remote/Moves/TransferDriver.cs)

Checks · [ProjectTransferTests.cs](../../../tests/Host/Remote/ProjectTransferTests.cs) · [ProjectArchiveTests.cs](../../../tests/Host/Remote/ProjectArchiveTests.cs)

### R51

**Live exercise** · Destination commit recognizes an existing move ID and assigns a new project ID. Arrival preserves thread IDs, attachments, write journals and history, records the move, remaps roots and compatible profiles and clears host-specific resume state.

Reopened both SQLite profiles. The destination kept the original thread IDs, archived state, events, attached data and write journal. Checked a fresh project ID and target root. A repeated acknowledgement did not import twice. Opened the destination client and verified the original message and move notice.

Implementation · [MoveArrival.cs](../../../src/Host/Remote/Moves/MoveArrival.cs) · [MovePlacement.cs](../../../src/Host/Remote/Moves/MovePlacement.cs) · [MoveState.cs](../../../src/Host/Remote/Moves/MoveState.cs)

Checks · [ProjectTransferTests.cs](../../../tests/Host/Remote/ProjectTransferTests.cs) · [ProjectMoveTests.cs](../../../tests/UI/ProjectMoveTests.cs)

### R52

**Live exercise** · Lost commit replies trigger a target status check for committed, staged or unknown work. Cancellation distinguishes a normal abort, deferred cleanup and explicit acceptance of uncertainty. The dialog separates retry and force confirmation.

Restored a pre-reply journal against a live destination and verified the existing committed move. Cancelled before commit and separately required explicit acknowledgement on an uncertain result.

**Limits** · The lost reply was recreated by restoring a journal.

Implementation · [TransferDriver.cs](../../../src/Host/Remote/Moves/TransferDriver.cs) · [MoveArrival.cs](../../../src/Host/Remote/Moves/MoveArrival.cs) · [MoveState.cs](../../../src/Host/Remote/Moves/MoveState.cs)

Checks · [ProjectTransferTests.cs](../../../tests/Host/Remote/ProjectTransferTests.cs)

### R53

**Live exercise** · After confirmation the source records redirects and removes its Tcode project after handoff. Source files remain. Moved links and anchors follow the thread across machines.

Inspected the restored redirect in storage and both staging directories. Opened Studio from a completed move on Notebook and read the original message and source name. Requested the old thread at position 42 and verified that both the destination and position reached the navigation callback.

**Limits** · The position check observes navigation to the original offset. It does not measure final scroll alignment.

Implementation · [ProjectMoves.cs](../../../src/Host/Remote/Moves/ProjectMoves.cs) · [MoveState.cs](../../../src/Host/Remote/Moves/MoveState.cs) · [SettingsProjectMoves.cs](../../../src/Tcode/SettingsProjectMoves.cs) · [Machines.cs](../../../src/Tcode/Machines.cs) · [ConversationMarkdown.cs](../../../src/Tcode/ConversationMarkdown.cs) · [Workspace.cs](../../../src/Tcode/Workspace.cs)

Checks · [ProjectTransferTests.cs](../../../tests/Host/Remote/ProjectTransferTests.cs) · [ProjectMoveTests.cs](../../../tests/UI/ProjectMoveTests.cs) · [MarkdownNavigationTests.cs](../../../tests/UI/MarkdownNavigationTests.cs)
