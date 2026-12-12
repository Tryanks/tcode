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
   downward: `app → ui/runtime/services`, `ui → runtime/core`,
   `runtime → services/core` and lower adapters, `services → core`.

3. **Seven native providers, then ACP.** Claude Code, Codex, pi, OpenCode,
   Cursor, Grok and Antigravity are maintained natively, permanently, over each
   CLI's own protocol. No eighth native integration is planned; every other
   agent connects over ACP, and ACP registry entries that duplicate a native
   integration are hidden.

4. **One canonical event stream.** Every provider normalizes into one
   `AgentEvent` stream and accepts one `SessionCommand` set
   (`crates/agent/src/lib.rs`). The stream is the union of what all providers
   can emit: an event only one provider produces still enters the union and is
   handled uniformly, so a provider that never emits it simply appears not to
   have it. The UI never branches on the provider kind.

5. **Remote access.** iroh, end to end encrypted, is the only transport for
   native clients; the browser client is a direct-access HTTP entry on the
   machine and does not use iroh. There is no automatic discovery: a device's
   first contact with a machine, or with a group of machines, is always an
   invitation, scanned or pasted; a machine admits only devices it paired or
   that a machine in its group admitted. The machines of a group reach each
   other over the same transport, each under its own key. A machine's user
   decides, by a switch for each, whether its threads may start threads on the
   machines of its group, whether it takes the threads they start on it, and
   whether it takes the projects they move to it; the last is off until
   switched on. What a machine itself sent out comes back to it whatever those
   switches say.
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

6. **Upstream for behaviour; the look is Tcode's own.** gpui-base and
   gpui-kit are the infrastructure for behaviour. Everything they provide on
   top of GPUI — selection, scrolling, positioning, dismissal, focus, motion,
   virtual lists, form controls — is used as it is before anything of the
   kind is written in Tcode, and Tcode never re-derives a primitive's rules
   locally. Where gpui-base demonstrably cannot meet the need, Tcode builds
   what is missing — a primitive reimplemented, a behaviour default
   overridden, or an element gpui-base does not have — and the site carries
   an upstream marker naming that gap: a one-line `// upstream: #<issue>`
   comment pointing at an issue in this repository that describes it. A site
   without one gets one when it is next touched. The site and its marker are
   removed once gpui-base closes the gap. How the interface looks
   is Tcode's to design and develop, not gpui-base's defaults: its type
   scale, spacing, radii, elevation, colours and motion timing, the
   components it composes from those primitives, and which form each kind of
   information takes. Tcode gives gpui-base's theme tokens its own values so
   upstream components follow them, rather than restyling each use. What the
   interface does and how it looks is the maintainer's call, and a primitive
   gpui-base lacks is never a reason to leave an effect out, make it instant,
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

9. **The protocol version follows releases, not changes.** `PROTOCOL_VERSION`
   (`crates/protocol/src/lib.rs`) is bumped once per release whose wire
   differs from the previous release's, when that release is cut, never in
   the pull request that changes the wire. Between releases, `main` may
   change the wire freely under the same number: every client and host are
   built from one tree, and compatibility is promised between releases, not
   between commits. A pull request that changes the wire says so in its
   description; cutting a release whose wire differs from the previous one
   bumps the number once and lists those changes, read from the merged pull
   requests since that release, in the release notes for that version.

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

Install the .NET 11 SDK and a current Rust toolchain (edition 2024).
The C# desktop project builds the Rust host and copies it next to the executable.
From the repository root:

```sh
cargo run
(cd fuju && dotnet test --project tests/Tcode.Tests.csproj)
```

`cargo run` starts `dotnet run --project fuju/Tcode/Tcode.csproj`. The project SDK and package
versions are pinned in `fuju/global.json`. To publish the desktop application and its Rust host,
run `dotnet publish Tcode/Tcode.csproj -c Release -p:FujuPackage=true` from `fuju`.
Use Fuju’s built-in controls, accessibility, layout and input behavior for new GUI work.
The GPUI controls remain available in the comparison target.

- **macOS** needs the Xcode command-line tools. For iOS, install the .NET iOS workload and the version of Xcode required by the release workflow.
- **Windows** needs the MSVC C++ build tools. Windows ARM64 also uses Git Bash and the ARM64 MSVC toolchain to build Fuju's native library at the revision in its published SDK.
- **Linux** needs clang, lld, cmake, pkg-config, OpenSSL, zstd, zlib, Fontconfig, an X11 or Wayland client environment and a working Vulkan or OpenGL ES driver. Install the GTK 3, Wayland and xkbcommon development headers to build the Linux preview companion. The embedded browser uses WebKitGTK 4.1 at runtime.
- **Android** needs the .NET Android workload, Android SDK/NDK, and the Rust target for the selected device ABI.
- **Browser** needs the .NET `wasm-tools` workload and the Rust `wasm32-unknown-unknown` target for the local Markdown renderer. Run `crates/web/build.sh` before `cargo run --locked -p tcode-headless --features web -- serve` to serve the browser GUI with Tcode's normal authentication.

Provider CLIs are resolved from `PATH` (`claude`, `codex`, `pi`, `opencode`,
`cursor-agent`, `grok`, `agy`) and can be overridden in **Settings → Harnesses**.

### Before you open a pull request

CI checks formatting, Clippy and the workspace tests on macOS, Windows and
Linux, on every push, with no change-scoped shortcuts. Run the same checks
locally:

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo nextest run --workspace --locked   # or: cargo test --workspace --locked
```

Clippy also enforces the process boundaries in [`clippy.toml`](clippy.toml):
child processes go through the `process` helpers in `services` and `agent`,
and blocking work goes through `Host::unblock`. A new approved site carries an
`allow(clippy::disallowed_methods)` with its reason.

CI also runs `cargo machete` to catch unused dependencies, and checks iOS, Android
and Web with `RUSTFLAGS='-D warnings'`. On Linux it also builds the browser
bundle, runs Clippy on `tcode-headless --features web` (the container image's
binary) and checks the container scripts and Compose files. Use the commands and
tool version in [the workflow](.github/workflows/ci.yml) to reproduce those
checks. Fix warnings
at their source; a platform-specific lint exception needs a concrete reason at
the declaration. For a dependency imported under a different crate name, use
Cargo's `package` alias or machete's `renamed` metadata so unused imports remain
detectable. An `ignored` entry requires an explanation of the generated or
implicit use it cannot detect.

New user-facing strings must be added to **every** locale file — `locales/en.yml`,
`locales/zh-CN.yml` and `locales/ja.yml` — a parity test enforces it.

If you changed something visual, look at it in the running app; compile and
unit checks alone do not establish visual correctness. Launch one instance and
look at the surface you changed. Check another state only where the change can
look different there: a colour or theme-token change in the other theme
(toggle it in the running app), a layout, wrapping or overflow change at a
narrow width (resize the window). The Fuju desktop window switches to the
compact layout below 900 logical pixels. Use the mobile build to check
platform-specific controls and input. Reuse the running instance instead of relaunching, and
stop once the changed surface has been seen in the states it affects.

### Verifying real behaviour

**Provider-layer probes** (no GUI — print the raw canonical event trace).
Use an existing working directory and image path in these examples.

```sh
cargo run -p agent --example probe -- claude "Reply with exactly: PONG" /tmp/smoke
cargo run -p agent --example probe -- claude "Run sleep 30, then reply DONE" /tmp/smoke --interrupt-after 5
cargo run -p agent --example probe -- codex "Run sleep 30, then reply DONE" /tmp/smoke --steer "Stop and reply PONG"
cargo run -p agent --example probe -- claude \
    "What color is this image? Reply with just the color." /tmp/smoke --image /tmp/blue.png
```

`TCODE_DATA_DIR` points Tcode at a throwaway profile (its own sessions, settings
and installed ACP agents) — useful for demos, screenshots and trying a change
without touching your real threads. The data directory is otherwise `~/.tcode`.
`LEGACY_TCODE_DATA_DIR` names an older data directory that a start moves into
the data directory (by default an earlier version's platform app-data
directory, and only when `TCODE_DATA_DIR` is unset); set both to try the move
on a copy of real data.

**Launch flags**: `--open-latest` reopens the most recent thread,
`--connect <host_id>` starts attached to a paired host, `--pair <invite-url>`
pairs from the command line with the `tcode://pair?…` link a machine shows, and `--cu-smoke` runs the
computer-use smoke phase against the live desktop.

**Phone geometry without pairing**:
`TCODE_DATA_DIR=$(mktemp -d) cargo run -p tcode-ui --example phone -- --local`
attaches the phone shell to an in-process host on that profile instead of a
paired machine, for screenshots from synthetic data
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
   app (frames, clocks, input) and stop there if that settles it. The gpui-fast
   switch (#555) was this case for every one of its ten failures.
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
crates/core              pure domain types and folds (the event → timeline fold
                         is shared by live streams and replay)
crates/protocol          serializable client ↔ host contract, PROTOCOL_VERSION
crates/client            transport-agnostic client endpoint; ClientHost is the
                         platform-capability contract
crates/services          persistence, filesystem, process, git, import, probes
crates/runtime           session and provider lifecycle, queues, orchestration,
                         terminals, semantic events; AppState is reached only
                         through serialized protocol messages
crates/traverse          tcode-traverse owns remote access: the iroh endpoint,
                         machine and device identities, invitations and the
                         allow list, the multi-client mux, Preview tunnels, the
                         Traverse manifest, and the browser listener
crates/traverse-server   tcode-traverse, the self-hostable Traverse instance
                         (relay, pkarr store, manifest)
fuju/Tcode               Fuju components, workspace replica, and desktop entry point
fuju/Mobile, fuju/Web    mobile and browser projects sharing the Fuju components
crates/fuju-host         desktop host, local runtime and authenticated remote attachments
crates/fuju-mobile       mobile bridge to native client transports
crates/app/src/dev.rs    runs the desktop Fuju project from a source checkout
crates/headless          headless host binary
crates/ios, crates/android, crates/web
                         platform bootstrap only: a ClientHost and a call into
                         `tcode_ui::run_shell`
crates/platform/*        GPUI platform backends for iOS and Android
crates/agent             provider clients (no GPUI) — claude.rs, codex.rs, pi.rs,
                         opencode.rs, cursor.rs, grok.rs, antigravity.rs, acp.rs;
                         the ACP session they share is acp_session.rs
crates/term              terminal implementation (PTY, host-side emulator)
crates/mcp-host          shared authenticated loopback host for in-process MCP servers
crates/preview-mcp       MCP server exposing the preview browser to the agent
crates/control-mcp       MCP server through which a thread observes and operates Tcode,
                         subagents included
crates/computer-use-mcp  MCP server for desktop automation (macOS, Windows)
```

Runtime emits semantic events; UI owns their localization and presentation.

**Adding a provider** means writing one client in `crates/agent` that translates
its wire protocol into `AgentEvent`, and nothing else. If you find yourself
special-casing a provider inside `crates/ui/src`, the contract is missing
something — say so in the PR. Changing `crates/agent/src/lib.rs` requires the
full-workspace build, because every client consumes it.

Never spawn a child process with `std::process::Command::new` directly: use the
process helpers in `crates/services/src/process.rs` and
`crates/agent/src/process.rs`, which suppress the console window on Windows and
resolve binaries against `PATH`/`PATHEXT`. A guard rejects direct
`Command::new` usage.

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
ship unsigned. The Android APK is a release build signed with Gradle's debug
keystore until a release key exists.
