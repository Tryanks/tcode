# Contributing to Tcode

Thanks for taking the time. Tcode is a small project — bug reports, UI polish and
provider work are all welcome. By participating you agree to the
[Code of Conduct](CODE_OF_CONDUCT.md).

This file has two parts. **Principles** is the one text the maintainer has
personally reviewed; every other document, comment and issue in this repository
is derived from it. **Process** is how to build, check and submit work.

## Principles

1. **Tcode is a native GUI proxy for TUI coding agents.** Tcode stays a thin
   wrapper over a harness. When a native harness already has a capability,
   Tcode surfaces it as it is instead of building its own equivalent. Tcode
   never hides, alters or replaces what the model would see or do through the
   native CLI. Anything Tcode injects into a model — MCP tools, prompts,
   transcripts — is visible to the user. Capabilities a harness does not have
   are not synthesized, with one exception: a harness maintained natively
   (Principle 3) whose only protocol is standard ACP, which today is
   Antigravity alone. For such a harness Tcode synthesizes the features it
   lacks instead of staying a thin wrapper. An agent that merely connects
   over ACP gets none of this. Hosts, projects and threads are Tcode's own:
   operating them, on one host or between the hosts of a group, is not a
   harness capability, even where a harness has something similar between its
   own sessions.

2. **Host and client.** A Tcode host owns all of its state: providers, threads,
   terminals, projects. A thread belongs to exactly one host at a time. The
   hosts of a group work with each other directly: a thread on one may start a
   thread on another and hear back from it, and a host may hand a project and
   its threads over to another, after which they are that host's. What a host
   keeps of another host's thread is a reference and its last known status,
   never its content. Every client — the desktop window, a phone, a tablet, a
   browser tab — is a screen for one or more hosts and speaks the same protocol
   to each, whether it runs on the same machine or across a network; it shows
   their state side by side and never merges it. Layers depend strictly
   downward. The desktop composes the host and the UI. The UI depends on
   the client protocol. The host depends on provider and platform services.
   Both use shared contracts. Neither the UI nor a provider owns host state.

3. **Seven native providers, then ACP.** Claude Code, Codex, pi, OpenCode,
   Cursor, Grok and Antigravity are maintained natively, permanently, over each
   CLI's own protocol. No eighth native integration is planned; every other
   agent connects over ACP, and ACP registry entries that duplicate a native
   integration are hidden.

4. **One canonical event stream.** Every provider normalizes into one
   `AgentEvent` stream and accepts one `SessionCommand` set
   (`src/Host/Agents.cs`). The stream is the union of what all providers
   can emit: an event only one provider produces still enters the union and is
   handled uniformly, so a provider that never emits it simply appears not to
   have it. The UI never branches on the provider kind.

5. **Remote access.** Remote native clients and hosts use only iroh,
   with end-to-end encryption. A browser connects to the same host through
   Tcode's own HTTPS and secure WebSocket endpoint. Require authenticated
   access and a verified certificate, with a revocable grant for each browser.
   Never put credentials in an address. There is no automatic discovery of
   unpaired machines. A native device's first contact with a machine,
   or with a group of machines, is always an invitation, scanned or pasted.
   A machine admits only devices it paired or that a machine in its
   group admitted. The machines of a group reach each other over the same
   transport, each under its own key. A machine's user
   decides, by a switch for each, whether its threads may start threads on the
   machines of its group, whether it takes the threads they start on it, and
   whether it takes the projects they move to it; the last is off until
   switched on. What a machine itself sent out comes back to it whatever those
   switches say. A fourth switch, on until switched off, decides whether the
   machines of its group may ask it to update itself; a device paired with
   full access may always ask.
   An official service, **Traverse**,
   provides lookup and relay fallback: no accounts, on by default,
   self-hostable, sees only ciphertext, and never required — on a LAN, direct
   connections give the full product without it. Abuse is limited without
   accounts: the relay forwards by destination id and the machine rejects
   every peer it has not admitted; lookup and relay bandwidth are rate-limited
   per node and per IP; an invitation secret dies after five failures on the
   machine, which is the only place it is ever checked — the service never
   sees it; and no SLA is promised. Current status
   and plan: [#376](https://github.com/Tryanks/tcode/issues/376).

6. **Upstream for behaviour; the look is Tcode's own.** Fuju and Fuju.Fluent
   are the infrastructure for behaviour. Use the capabilities they provide
   — selection, scrolling, positioning, dismissal, focus, motion,
   virtual lists, form controls — before writing anything of the kind in
   Tcode. Never re-derive a primitive's rules locally. Where Fuju
   demonstrably cannot meet the need, Tcode builds
   what is missing — a primitive reimplemented, a behaviour default
   overridden, or an element Fuju does not have — and the site carries
   an upstream marker naming that gap: a one-line `// upstream: #<issue>`
   comment pointing at an issue in this repository that describes it. A site
   without one gets one when it is next touched. The site and its marker are
   removed once Fuju closes the gap. How the interface looks
   is Tcode's to design and develop. This covers its type
   scale, spacing, radii, elevation, colours and motion timing, the
   components it composes from those primitives, and which form each kind of
   information takes. Tcode gives Fuju's theme tokens its own values so
   upstream components follow them without per-use restyling. What the
   interface does and how it looks is the maintainer's call, and a primitive
   Fuju lacks is never a reason to leave an effect out, make it instant,
   or settle for less.

7. **Code and tests are the only source of truth.** This section is the only
   maintainer-authored text; comments, issues and other documents are derived
   from it and are corrected when they disagree with it or with the code. Code
   carries four kinds of comment and no others: a `SAFETY` note (or `# Safety`
   doc) for an `unsafe` block or function, a licence or attribution notice,
   text that becomes part of what a model sees (a tool or schema
   description), and an upstream marker (Principle 6, and step 5 of handling
   a dependency's problem). What else a comment would say is said by names,
   types and tests, or in the pull request; any other comment is deleted when
   touched. A constraint drafted by an AI is
   not a requirement until it appears here. Rules and conventions written into
   audits, hand-offs, briefs or agent instructions bind no one: they are
   notes, never cited as requirements or used to send work back, and where
   one would narrow what the maintainer asked for, the maintainer's request
   wins. A test, whatever its form, is
   truth only for a contract real use needs, and only while it is the test
   that proves it by driving the code the way the running app does. The suite
   is larger than its contracts: a test met while working on its area is
   judged on those terms, not left until it fails, and a failing one is first
   a question about the test and only then a verdict on the code. A test
   that proves no such contract is deleted, with whatever code existed only
   to satisfy it; a test is never edited into passing.

8. **Adopt upstream early; fix what is Tcode's, carry what is upstream's.**
   Prefer an upstream's experimental feature over waiting for it to mature,
   and never fork a dependency. A problem whose cause lies within Tcode — its
   code, its tests, or the way it uses a dependency — is fixed in Tcode where
   it is found, as part of the work at hand; it is not carried, reported or
   left for later. Only a problem whose cause lies in the upstream itself is
   carried and reported. Such a problem may be investigated freely — reading
   its source, building it, patching a local copy to confirm a cause — and is
   judged by its effect on Tcode's real use. Findings are reported to the
   maintainer or as an issue in this repository; diagnostic patches stay local
   and are discarded, and Tcode carries the bug until upstream changes on its
   own. Acting on an upstream — an issue, pull request, comment or patch there
   — is never a recommendation or an option to offer: it happens only when the
   maintainer explicitly asks for it, with the maintainer taking part
   throughout.

9. **A newer Tcode reads every older one.** Machines and devices are
   upgraded one at a time, so any two versions may meet. Each build states
   two numbers (`src/Remote/ProtocolVersion.cs`): `PROTOCOL_VERSION`, the
   wire it speaks, and `MIN_PROTOCOL_VERSION`, the oldest wire it still
   talks to. Two builds connect when each one's version is no lower than the
   other's minimum. The duty of compatibility is the newer side's: a build
   connects to, and shows in full, every release back to its minimum, and
   decides by the other side's number what it may send it. An older build
   reads a newer one as far as it can: what it cannot read it shows as
   unreadable or refuses as unsupported under the request that asked, and it
   neither drops it silently nor stops reading what follows. The wire
   therefore only grows: nothing sent is removed, renamed or given another
   meaning, and a field that is absent means none, or the least privilege.
   The lines the two sides exchange before either knows the other's version
   — pairing, the hello and its answers, the request to update, and the
   version a group's roster carries — keep their shape for good and gain
   only optional fields, so that a build of any age can tell the user which
   side to update and can ask the other to update itself.
   The first pull request after a release that changes the wire adds one to
   `PROTOCOL_VERSION` and says so in its description; later ones before the
   next release share that number, and cutting a release does not touch it.
   `MIN_PROTOCOL_VERSION` rises only when the maintainer decides a rewrite
   of most of the protocol is worth cutting older versions off; it is 40,
   the wire of 0.6.0, the first release under this principle.

10. **An intermittently failing test is historical debt.** A test that both
    passes and fails on the same code is deleted as soon as it is met,
    wherever that is; it is not fixed, retried, quarantined or ignored. The
    deletion follows the other principles: whatever code existed only to
    satisfy that test goes with it, and the pull request names the test and
    where its contract is still covered, or that none is. The one exception
    is a cause shown to lie in the test's own driver — a race in how the
    harness waits, not in the code under test: the driver is fixed, and the
    pull request names the cause and shows it gone with a stress run on the
    platform where the test failed.

11. **A feature is delivered whole, in one pull request.** Work is not
    planned in stages or carried out step by step. When a goal names ten
    features, the goal from the start is all ten, delivered together and
    merged as a single pull request; it is never the first one or two with
    the rest to follow.

## Process

### Reporting bugs and asking for features

Open an [issue](https://github.com/Tryanks/tcode/issues). For a bug, include
your OS, which agent (Claude Code, Codex, pi, OpenCode, Cursor, Grok,
Antigravity, or which ACP agent), what you did, what happened and what you
expected. A screenshot
beats a paragraph for anything visual. If you are unsure whether something is a
bug or intended, open an issue anyway — the answer is worth writing down either
way.

### Building

Install the [.NET 11 SDK](https://dotnet.microsoft.com/download/dotnet/11.0)
and an agent CLI. The first build restores Fuju and the host's native
dependencies. Start the desktop and its local host from the repository root.

```sh
dotnet run --project src/Tcode -- . --open-latest
```

For browser access install the `wasm-tools` workload and follow the
[HTTPS setup](README.md). The same executable runs the host without a
window with `Tcode serve`. A browser is a client of that host.

Platform prerequisites

- **macOS** — Apple silicon, macOS 27 or later and the Xcode command-line
  tools. Use Xcode 27 with the iOS workload to build the phone client.
- **Windows** — Windows 11 and the MSVC toolchain. For ARM64 also install
  the ARM64 build tools, Git for Windows and Rustup. Run
  `dotnet run --project tools/Package -- windows-arm64` to prepare the
  pinned upstream native libraries and relay.
- **Linux** — a Vulkan driver, a C toolchain and the X11 or Wayland libraries
  listed in [Run from source](README.md#run-from-source). Preview uses
  WebKitGTK 4.1 on X11. On Wayland it uses the bundled WPE WebKit runtime
  with glibc 2.38 or later, `bubblewrap` and `xdg-dbus-proxy`.

Provider CLIs are resolved from `PATH` (`claude`, `codex`, `pi`, `opencode`,
`cursor-agent`, `grok`, `agy`) and can be overridden in **Settings → Harnesses**.

### Before you open a pull request

CI builds with warnings as errors and runs the host, Traverse and UI tests
on macOS, Windows and Linux on every push. Run the solution checks locally.

```sh
dotnet build Tcode.slnx -c Release -warnaserror
dotnet test --solution Tcode.slnx -c Release --no-build
```

Review process and threading boundaries as well. Use the host's process
helpers. Keep blocking work off the host loop and the UI thread. Marshal
state changes back to the owner before reading or updating state.

CI checks iOS, Android and the Web client separately. Follow the tool
versions and exact commands in [the workflow](.github/workflows/verify.yml)
to reproduce each platform job. For the browser bundle run the following commands.

```sh
dotnet workload install wasm-tools
dotnet publish src/Web -c Release -warnaserror
```

Run `dotnet test --project tests/Published` with `TCODE_PUBLISHED` set to
the published desktop directory. To test sign-in and reconnection in Chrome
set `TCODE_CHROMIUM` to the browser executable and pass `-p:TestBrowser=true`.
Linux also exercises the native preview backends, the previous release,
the container image, Compose and a separate Traverse instance.

Fix warnings at their source. A platform-specific exception needs a reason
at the declaration. Review new and unused dependencies, including transitive
assets shipped in a publish. Explain generated and implicit uses that a
source search cannot find.

Keep literal pre-negotiation messages readable. Exercise released hosts with
the interoperability checks in `tests/UI/PreviousReleaseTests.cs`.

New user-facing strings must be added to **every** locale file — `locales/en.yml`,
`locales/zh-CN.yml` and `locales/ja.yml` — a parity test enforces it.

If you changed something visual, look at it in the running app; compile and
unit checks alone do not establish visual correctness. Launch one instance and
look at the surface you changed. Check another state only where the change can
look different there: a colour or theme-token change in the other theme
(toggle it in the running app), a layout, wrapping or overflow change at a
narrow width (resize the window). Use the phone geometry command below
for a change to what only the phone shell shows. Reuse the running
instance instead of relaunching, and
stop once the changed surface has been seen in the states it affects.

### Verifying real behaviour

**Provider-layer probes** print the canonical event stream as JSON lines.
Use an existing disposable workspace and a signed-in CLI on your path.
These calls use the real agent, may consume quota and can change files.
The probe never approves tools or answers questions. It stops if the CLI
asks for input. Inspect traces before sharing them, as events can contain
project data. Use a real image for the last example.

```sh
dotnet run --project tools/Probe -- claude "Reply with exactly PONG" /tmp/smoke
dotnet run --project tools/Probe -- claude "Count slowly up to fifty" /tmp/smoke --interrupt-after 2
dotnet run --project tools/Probe -- codex "List twenty cities" /tmp/smoke --steer "Stop and reply PONG"
dotnet run --project tools/Probe -- claude \
    "What color is this image? Reply with just the color." /tmp/smoke --image /tmp/blue.png
```

`TCODE_DATA_DIR` points Tcode at a throwaway profile (its own sessions, settings
and installed ACP agents) — useful for demos, screenshots and trying a change
without touching your real threads. The data directory is otherwise `~/.tcode`.
`LEGACY_TCODE_DATA_DIR` points to an older profile. With the default
location Tcode also checks the earlier platform app-data directory. On the
first start it copies the old files to the empty destination, preserving
the originals. Close the older host and set both variables to try an upgrade
on a copy of real data.

**Launch flags**: `--open-latest` reopens the most recent thread,
`--connect <host_id>` starts attached to a paired host, `--pair <invite-url>`
pairs from the command line with the `tcode://pair?…` link a machine shows, and `--cu-smoke` runs the
computer-use smoke phase against the live desktop.

**Phone geometry without pairing.** Run
`TCODE_DATA_DIR=$(mktemp -d) dotnet run --project src/Tcode -p:TcodeVisualPhone=true`
and narrow the window to phone width. This attaches the compact shell to
a local host with an isolated profile, for screenshots from synthetic data
([#649](https://github.com/Tryanks/tcode/issues/649)).

Native platform behaviour — macOS permission grants, input delivery, camera
pairing on a phone — is only established by exercising it on that platform.
Ignored tests that need a desktop slot or credentials say so in their reason;
run them deliberately, never report an early return as a pass.

### Problems that may be a dependency's

Work through these in order; each step ends before the next begins.

1. **Localize.** Establish whether the cause is Tcode's code, a Tcode test, or
   the dependency. A test counts only once it drives the dependency the way
   the running app does (frames, clocks, input); a test that departs from that
   is Tcode's to fix. A failing test is a lead, not a verdict. When the cause
   is Tcode's, fix it now as part of the work at hand and stop here; the
   remaining steps are only for a cause in the dependency.
2. **Weigh the impact.** Name the builds, platforms and user paths the problem
   reaches in real use, and how it shows there. Where nothing real is reached,
   say so; that ends the matter apart from the report.
3. **Confirm the cause.** Read the dependency's source, check it out, and patch
   or instrument a local copy until the cause is shown rather than inferred.
   The copy lives outside this repository and is deleted afterwards.
4. **Report.** Give the maintainer — in the session, or as an issue in this
   repository when it outlives one — the cause, the evidence and the impact
   from step 2. Principle 8 governs anything beyond this repository.
5. **Carry it.** Handle the problem inside Tcode at the owner of the affected
   behaviour, with an upstream marker (Principle 6) pointing at the issue from
   step 4, or leave it in place when step 2 found no real impact.

### When a test fails, or is met on the way

Work through these in order for a failure met while developing, in CI, or
intermittently, and for every test in the area a change touches, whether or
not it fails; the suite predates this bar and is far larger than its
contracts, and the form of a test — unit, headless UI, probe, replay, or one
not seen before — changes none of the questions. "Make it pass" is not a
step: an assertion is never loosened or rewritten to the new output, a run is
never retried into green, and no seam is added to production for the test's
sake.

1. **Reproduce it as the app would.** For a failure, run the case alone and
   inside the suite. A test that both passes and fails on the same code is
   settled by Principle 10: deleted, unless its cause is shown to be its
   driver's race, which is fixed. A failure that reproduces
   every time but depends on the suite's timing, on the wall clock, or on a
   frame the platform would have drawn differently is the test driver's
   fault, however the assertion reads: make the driver behave like the running
   app (frames, clocks, input) and stop there if that settles it. The test
   driver change in [#555](https://github.com/Tryanks/tcode/pull/555)
   was this case for every one of its ten failures.
2. **Judge the assertion, not the diff.** Name the contract the test states
   and where it comes from: a behaviour a user path reaches, a recorded
   fixture, or a known regression; name the credible regression that would
   fail it; and name why no other test already owns that contract. If any
   answer is missing — it asserts an implementation detail, a number nothing
   depends on, an assumption inherited from an earlier dependency, a scenario
   no user path reaches, or a contract a stronger test already proves — the
   test is wrong whatever the code does, and the fact that it was written
   with care, or passes, or has peers of the same shape, is not an answer.
   Delete it, and with it every function, seam, fixture or dependency whose
   only reason to exist was that test. The
   [`slop-audit` skill](.agents/skills/slop-audit/SKILL.md) says what a test
   proves and what goes on sight.
3. **Only then treat the code as broken.** When the contract is real and the
   code no longer meets it, fix the code at the behaviour's owner and keep the
   test. A test is rewritten only to move it to the owning boundary or to
   drive the code the way the app does, never to agree with the code.
4. **Say which it was.** The pull request names each failed or removed
   test, the step that settled it, and the evidence. A deleted test names
   where the contract is still covered, or why there was none; a fixed driver
   names what the app does that the test did not. The number of tests kept or
   removed is evidence of nothing.

### Code layout

```
src/Common              contracts shared by the host and clients
src/Remote              protocol version, iroh, invitations, clients and tunnels
src/Host                host loop, state, AgentEvent, SessionCommand and protocol
  Transport             local endpoint, framing, subscriptions and delivery
  Sessions              lifecycle, queues, collaboration, recovery and rewind
  Providers             seven native adapters, ACP, discovery and accounts
  History               paging, search and export
  Import                external conversation discovery and import
  Preferences           host configuration and settings
  Storage               profile upgrade, snapshots, journals and attachments
  SourceControl         repositories, worktrees, diffs and pull requests
  Remote                native hosting, trust, admission, spaces and groups
  Web                   HTTPS, browser grants, client assets and WebSockets
  Tools/Terminals       PTY and host-side terminal state
  Tools/Mcp             authenticated computer-use, control, preview,
                        visualize and pull-request servers
src/Traverse            self-hosted Traverse lookup, manifest and relay
src/Tcode               desktop composition and shared Fuju UI, including
                        connection state, live and replay folds and Locale.cs
src/Mobile              Android and iOS clients, lifecycle and platform services
src/Web                 Tryanks.Fuju.Web bootstrap for the shared shell
src/BrowserPlatform     browser services for the shared shell
src/Wpe                 Wayland preview integration
```

The host emits semantic events. The UI owns their localization and
presentation.

**Adding a provider** means writing one client in `src/Host/Providers` that
translates its wire protocol into `AgentEvent`. If you find yourself
special-casing a provider inside `src/Tcode`, the contract is missing
something — say so in the PR. Changing `src/Host/Agents.cs` requires the
full solution build, because every client consumes it.

Use `HarnessProcess` and `WindowsLaunch` for provider processes. Preserve
`PATH` and `PATHEXT` resolution and console suppression on Windows. Pass
arguments separately through `ProcessStartInfo.ArgumentList`. Follow the
process owner for other services, including its cancellation and shutdown
rules. Do not build shell commands by interpolating user input.

### Review

**One owner per behaviour.** Before adding a type, state field, helper or
dependency, find its current owner and callers, and extend that owner when it
already represents the same concept. An abstraction should hide a real policy,
platform boundary or lifecycle; a forwarder or fallible signature needs a
responsibility beyond passing values through. Compute derived state where it is
consumed unless caching has a measured benefit and an explicit invalidation
path. Remove obsolete callers, conversions, fixtures and dependencies with the
code they supported. Keep documentation with the behaviour it describes and
link to the owner instead of copying values.

**Tests earn their maintenance.** Weigh a test before writing it: name the
observable contract or realistic failure it would catch, and check that no
existing test already catches it; extend an existing case or fixture before
adding a near-duplicate. Expected values derive from that contract, a recorded
fixture or a known regression — not from the implementation. A serialization
round trip alone cannot establish wire compatibility: assert literal messages
or older persisted inputs. Use the smallest production entry point that
exercises the behaviour, never a seam only the test uses; assertions exercise
production logic, not an algorithm recreated in the test. Library and upstream
behaviour, constant/getter wiring and repeated happy paths need a
project-specific reason to be tested. When removing or merging tests, say which
coverage was redundant and where any remaining contract is still covered. A
bug fix needs no test of its own; one is added only where the fix shows a
decision Tcode makes had none, and it fails without the fix. Test
counts and deleted line counts are not quality targets. When a test's value is
in doubt, or when auditing an area, follow the
[`slop-audit` skill](.agents/skills/slop-audit/SKILL.md); for a test that
fails or sits in the area of a change, follow
[When a test fails, or is met on the way](#when-a-test-fails-or-is-met-on-the-way).

**Evidence in the pull request.** Describe the changed behaviour, why added
abstractions are needed or removed ones redundant, and the contract protected
by changed tests. Report the checks actually run, including platform or
live-service gaps. The same criteria apply to human and AI contributions;
passing CI cannot decide whether an abstraction or a test is useful. Merge only
after all checks on the final commit pass, including dependency hygiene and the
mobile and Web checks.

### Release signing

The [release workflow](.github/workflows/release.yml) signs and notarizes the
macOS app and DMG when all six `MACOS_*` secrets are configured, publishes
unsigned builds when none are, and fails naming the missing ones when the set is
partial. The credentials must come from the maintainer's Apple Developer
account; the secret names, how to obtain each value and how to verify a signed
build are documented in the workflow next to the signing step. Windows builds
ship unsigned. The Android APK uses a release key when `ANDROID_KEYSTORE`,
`ANDROID_KEYSTORE_PASSWORD`, `ANDROID_KEY_ALIAS` and `ANDROID_KEY_PASSWORD`
are all present. A partial set fails the build. With none configured it
uses the debug keystore. The release job verifies the APK with `apksigner`.
