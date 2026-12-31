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
   over ACP gets none of this. Hosts, projects, threads and their terminals
   are Tcode's own: operating them, on one host or between the hosts of a
   group, is not a harness capability, even where a harness has something
   similar between its own sessions. A built-in plugin, a first-party unit
   shipped in the binary such as the terminal a thread's model shares with
   the user, is Tcode's own in the same way and is offered to every harness
   alike.

2. **Host and client.** A Tcode host owns all of its state: providers, threads,
   terminals, projects. A thread belongs to exactly one host at a time. A
   group is a set of hosts that trust one another, and a host may be in
   several. The hosts of a group, the devices admitted to it and the threads
   on them act at one level of trust: a device may do on each host of a group
   what it may do on one, and so may a thread, within the limits each host
   set (Principle 5). Groups stay apart: a member of one neither sees nor
   reaches another through a host the two share, and a turn uses only the
   groups it was started from. That separation orders what is shown and
   offered; it is not a defence against a host that is in both. A link
   between two hosts is a group of two. A host may hand a project
   and its threads over to another, after which they are that host's, and
   stores no copy of another host's thread, only a reference and its last
   known status. Every client — the desktop window, a phone, a
   tablet, a browser tab — is a screen for one or more hosts and speaks the
   same protocol to each, whether it runs on the same machine or across a
   network; it shows them together and never merges their state. Layers depend
   strictly downward: `app → ui/runtime/services`, `ui → runtime/core`,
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
   machine and does not use iroh. There is no automatic discovery: a device's or a
   machine's first contact with a machine, or with a group of machines, is
   always an invitation, scanned or pasted; a machine admits the devices it
   paired and those a machine in one of its groups admitted to that group,
   and no others. The machines of a
   group reach each other over the same transport, each under its own key.
   What a machine accepts — whether anyone may connect, what they may do,
   what threads may do there unasked, whether projects may be moved to it —
   is set on that machine, once as its default and, where it chooses, for
   each group. Only the machine itself, from its own window or page, changes
   that, and only it joins or leaves a group, links to another machine or
   invites to itself alone. A machine may close itself to a group and still
   reach it. A setting
   limits one thing and is the only limit; none stops what one machine owes
   another from arriving.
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

9. **A newer Tcode reads every older one.** Machines and devices are
   upgraded one at a time, so any two versions may meet. Each build states
   two numbers (`crates/protocol/src/version.rs`): `PROTOCOL_VERSION`, the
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
    pull request names the cause.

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

You need a recent Rust toolchain (edition 2024). The first build compiles GPUI
from source and takes 10–20 minutes; later builds are fast.

```sh
git clone https://github.com/Tryanks/tcode
cd tcode
cargo run
```

The `dev` profile carries line tables only (`Cargo.toml`): a backtrace keeps
its files and lines, and a debugger sees no variables. For a debugger session,
build with `CARGO_PROFILE_DEV_DEBUG=true`.

If `mbx` is installed, run cargo through it (`mbx build`, `mbx nextest run`, ...) so compiled work
is shared across worktrees; the [`mbx` skill](.agents/skills/mbx/SKILL.md)
has the detection and sandbox details.

Platform prerequisites:

- **macOS** — Xcode command-line tools.
- **Windows** — MSVC toolchain.
- **Linux** — a Vulkan driver plus the usual GPUI build deps and WebKitGTK 4.1
  with GTK 3 for the embedded preview. The Debian list is the one CI installs:

  ```sh
  # Debian / Ubuntu
  sudo apt install build-essential clang cmake pkg-config libssl-dev libzstd-dev \
    libasound2-dev libfontconfig-dev libwayland-dev libxkbcommon-dev \
    libxkbcommon-x11-dev libx11-xcb-dev libxcb1-dev libgbm-dev libvulkan-dev \
    libwebkit2gtk-4.1-dev libgtk-3-dev
  # Arch Linux (headers ship with the libraries)
  sudo pacman -S --needed base-devel clang cmake pkgconf openssl zstd alsa-lib \
    fontconfig wayland libxkbcommon libxkbcommon-x11 libx11 libxcb mesa \
    vulkan-icd-loader vulkan-headers webkit2gtk-4.1 gtk3
  ```

  On a Wayland session the preview runs GTK on a nested compositor of its
  own (experimental); `WAYLAND_DISPLAY= cargo run` embeds it into an X11
  window through XWayland instead. That compositor's tests
  (`crates/platform/wayland-nest`) start a headless `sway` to be hosted in,
  so they need `sway` installed.

  The build needs the GTK and WebKitGTK development files, but the binary does
  not link them: `crates/platform/gtk-dlopen` loads them when the preview is
  first asked for, and on a machine without them the Preview says why it is
  unavailable.

The speech engine (`crates/speech`) is transcribe.cpp. On Windows x64, Linux
and macOS Tcode does not build it: a device downloads transcribe.cpp's own build
together with the speech model, from the PyPI package or the GitHub release
`crates/speech/src/package.rs` pins, and the recognizer process loads it.
Android and Windows on Arm, for which transcribe.cpp publishes no build, compile
it in through `transcribe-cpp-sys`, which builds its C++ with CMake; on Windows
on Arm, MSVC builds it only with `TRANSCRIBE_CMAKE_ARGS=-DGGML_NATIVE=ON` set.

Provider CLIs are resolved from `PATH` (`claude`, `codex`, `pi`, `opencode`,
`cursor-agent`, `grok`, `agy`) and can be overridden in **Settings → Harnesses**.

### Before you open a pull request

CI runs on every push, with no change-scoped shortcuts. On Linux it checks
formatting, runs Clippy and runs every test in the workspace. On Windows and
macOS it runs Clippy on the whole workspace and the tests of the crates that
meet the operating system: files, processes, git, terminals, desktop
automation and the network (`cargo platform-tests`, an alias in
[`.cargo/config.toml`](.cargo/config.toml)). The crates above them run on
GPUI's test platform, which is the same on each system, so their tests run on
Linux alone; a test there that is compiled only for Windows or macOS is not
run by CI. The Linux job's commands:

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo nextest run --workspace --locked   # or: cargo test --workspace --locked
```

Work reaches `main` only through a pull request, and CI checks every push to
one, so the workspace-wide Clippy and test runs are CI's: do not run them
locally before a push. Locally, run `cargo fmt --all --check` and, for the
crates the change touches, Clippy and the tests
(`cargo clippy -p <crate> --all-targets --locked -- -D warnings`,
`cargo nextest run -p <crate> --locked`, narrowed by a test name or `-E`
while one test is the question). A workspace-wide command is run locally
only to reproduce a failure CI reported, or for a test CI does not run. Push
when a round of fixes is complete: a push to a pull request cancels the CI
run before it and starts every job again.

Clippy also enforces the process boundaries in [`clippy.toml`](clippy.toml):
child processes go through the `process` helpers in `services` and `agent`,
and blocking work goes through `Host::unblock`. A new approved site carries an
`allow(clippy::disallowed_methods)` with its reason.

CI also runs `cargo machete` to catch unused dependencies, and checks iOS, Android
and Web with `RUSTFLAGS='-D warnings'`. On Linux it also builds the browser
bundle, runs Clippy on `tcode-headless --features web` (the container image's
binary) and checks the container scripts and Compose files. On Windows it also
runs Clippy on the speech engine built in for Windows on Arm. Use the commands in
[the workflow](.github/workflows/ci.yml) and the tool versions in
[`tool.sh`](.github/scripts/tool.sh) to reproduce those checks. Fix warnings
at their source; a platform-specific lint exception needs a concrete reason at
the declaration. For a dependency imported under a different crate name, use
Cargo's `package` alias or machete's `renamed` metadata so unused imports remain
detectable. An `ignored` entry requires an explanation of the generated or
implicit use it cannot detect.

A change to the lines exchanged before the versions are known keeps their
literal-message tests in `crates/traverse/src/wire.rs` passing unchanged.
`crates/traverse/tests/integration/released.rs` meets the released v0.5.9 host.
CI downloads it. To run the check locally, set `TCODE_RELEASED_0_5_9` to that
binary's path.

New user-facing strings must be added to **every** locale file — `locales/en.yml`,
`locales/zh-CN.yml` and `locales/ja.yml` — a parity test enforces it.

If you changed something visual, look at it in the running app; compile and
unit checks alone do not establish visual correctness. Launch one instance and
look at the surface you changed. Check another state only where the change can
look different there: a colour or theme-token change in the other theme
(toggle it in the running app), a layout, wrapping or overflow change at a
narrow width (resize the window). `cargo run -p tcode-ui --example phone` opens
the shared shell at phone geometry without a device, for a change to what only
the phone shell shows. Reuse the running instance instead of relaunching, and
stop once the changed surface has been seen in the states it affects. When
something there is wrong, look at the rest of what the change affects before
editing again, so that one rebuild answers for all of it.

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
computer-use smoke phase against the live desktop. `--at-login` is what the
Windows and Linux login registrations start Tcode with (macOS marks a login
launch in its Apple event instead); with **Open at login**, the tray and
**Start in the system tray** all on, such a start opens no window.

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
crates/protocol          serializable client ↔ host contract, the protocol version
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
crates/ui                the one GPUI shell every client opens via `run_shell`;
                         owns localization (crates/ui/src/i18n.rs) and presentation
crates/app/src/main.rs   desktop binary and composition root (default `cargo run`)
crates/headless          headless host binary
crates/speech            on-device speech recognition: the speech model and engine
                         a device downloads, the recognizer process and microphone
                         capture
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
crates/terminal-mcp      MCP server through which a thread's model uses its terminals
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
after the `CI` check on the final commit passes; it requires every job of the
workflow, the mobile, Web and container checks included.

### Releasing

A release is cut by merging its notes, `docs/releases/<tag>.md`, into `main`.
The [Cut release workflow](.github/workflows/cut-release.yml) tags that merge
and starts the [Release workflow](.github/workflows/release.yml), which makes
the file's first line the release's title and the rest its body, pins its
relative links to the tag, and adds the links to
[Installing Tcode](docs/install.md) and the [Docker guide](docs/docker.md) and
the folded pull request list. The release is a draft while it is built: each
binary has a job of its own, which adds its packages to the draft as soon as
it is done, whatever the others do. Once all are there, the manifest that
lists them is signed and the release published; the AUR package follows, as it
downloads from the published release. The notes are words only, and that file is all a
release adds to the repository. A pull request that adds only that file is
merged without waiting for its checks, on a `main` whose own checks passed.
Pushing a tag by hand still starts a release; it fails in its first step when
the tag carries no notes, which only a prerelease may go without. Started by
hand on a branch with no tag given, the Release workflow builds, signs and
packages that branch as a trial and publishes nothing. The
[`release` skill](.agents/skills/release/SKILL.md) has the steps and says how
the notes are chosen and written.

### Release signing

The [release workflow](.github/workflows/release.yml) signs and notarizes the
macOS app and DMG when all six `MACOS_*` secrets are configured, publishes
unsigned builds when none are, and fails naming the missing ones when the set is
partial. The credentials must come from the maintainer's Apple Developer
account; the secret names, how to obtain each value and how to verify a signed
build are documented in
[`package-macos.sh`](.github/scripts/package-macos.sh). Windows builds
ship unsigned. The Android APK is a release build signed with Gradle's debug
keystore until a release key exists.
