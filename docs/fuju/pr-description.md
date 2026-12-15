## Problem and resulting behavior

The earlier rewrite lost the state-owning host, existing histories, native agent sessions and remote workflows. This revision follows [the requested changes](https://github.com/Tryanks/tcode/pull/1250#pullrequestreview-6326912375) on the same PR. **Verification is in progress. Please hold the merge.**

The desktop starts a separate host from the Tcode executable. A second window can attach to the same host. The host owns projects, transcripts, terminals, provider accounts and access control. Native devices connect over iroh. The same application can serve Tryanks.Fuju.Web over HTTPS with authenticated WebSockets, secure device cookies, expiry and revocation. Browser access also supports one-use read-only and shared-space invitations. A URL alone grants no access.

## Ownership and contracts

- The [architecture audit](https://github.com/jiayuqi7813/tcode/blob/codex/fuju-gui-migration/docs/fuju/audit.md) traced lost writes, stale responses, profile cross-talk and ownership problems in the old code and the earlier rewrite. Adapters normalize seven native harnesses and ACP into the host event stream. Clients present that stream with Fuju, Fluent and Fuju.Markdown.
- The [feature map](https://github.com/jiayuqi7813/tcode/blob/codex/fuju-gui-migration/docs/fuju/feature-map.md) tracks 355 behaviors across seven inventories, including subsequent changes on [main](https://github.com/Tryanks/tcode/tree/44cb442d9e6e4206531adb42b7e3d68de1e0090c). See also the [wire inventory](https://github.com/jiayuqi7813/tcode/blob/codex/fuju-gui-migration/docs/fuju/contract-map.md). The original contribution principles and process are restored. No user-facing feature is proposed for removal.
- The old implementation tests exercised Rust and GPUI internals that have been removed. The C# host, client, relay and installed-package suites check persistence and replay, scoped commands, provider translation, five MCP services, shell interactions, packaged startup and HTTPS and native pairing. The map distinguishes these contracts from real-world validation.

## Checks and remaining gaps

On Debian 13 x64, the v0.5.8 core, protocol, agent and client suites passed with default features. The old core build without default features failed at three process-only constructor calls. The new host read original v38 databases including a Japanese draft and a compressed image transcript. The original files retained their hashes.

The [per-feature verification record](https://github.com/jiayuqi7813/tcode/blob/codex/fuju-gui-migration/docs/fuju/verification/README.md) links each checked behavior to current code, related tests, actions and limits. This is a work in progress. See [test changes and regressions](https://github.com/jiayuqi7813/tcode/blob/codex/fuju-gui-migration/docs/fuju/verification/regressions.md) for the individual failures, fixes, retired assertions and remaining test gaps. The [screenshot gallery](https://github.com/jiayuqi7813/tcode/blob/codex/fuju-gui-migration/docs/fuju-comparison/README.md) links 409 original and Fuju pairs plus [additional views](https://github.com/jiayuqi7813/tcode/blob/codex/fuju-gui-migration/docs/fuju-comparison/additional.md), including the compact client, Android and iOS.

On Linux I exercised real Codex CLI, Claude Code, pi, OpenCode, Grok and Antigravity processes against local model endpoints, native and generic ACP paths, paired iroh hosts, SSH and SFTP, PTYs, Chromium, native Linux windows, a private Git forge and a separate Traverse instance. A signed-out Cursor reached the account requirement. Live vendor billing, physical device behavior, signed distribution and production forge writes remain unverified.

[All seven platform jobs on 025e8fa4](https://github.com/jiayuqi7813/tcode/actions/runs/49604016858) passed. The Android emulator exercised ten cold starts and ten foreground transitions. The Xcode 27 runner paired an iPhone simulator and restored its session. Subsequent local changes fixed a late settings snapshot in the project picker, a failure closing mixed imports and missing text in confirmation dialogs. These passed the full Linux client suite. See [current CI](https://github.com/jiayuqi7813/tcode/actions/workflows/verify.yml) for later pushes.

- [x] This change alters the wire protocol. The next release needs a `PROTOCOL_VERSION` bump. The [Unreleased note](https://github.com/jiayuqi7813/tcode/blob/codex/fuju-gui-migration/src/Remote/ProtocolVersion.cs) records the additions. The version stays at 38 until release.
