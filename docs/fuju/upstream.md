# Changes after the feature inventory

The [355 checks](verification/README.md) cover the branch through 44cb442d9. This independent list follows the first-parent history through f42ce1172. An open row requires comparison against the upstream change and a check of the affected clients before integration.

PR | Upstream change | C# status
---|---|---
[#1261](https://github.com/Tryanks/tcode/pull/1261) | HTML: keep visualizations aligned across desktop and phone widths | Open
[#1262](https://github.com/Tryanks/tcode/pull/1262) | Codex: stop duplicating Tcode instructions after context compaction | Removed the extra injection. [CodexItemTests](../../tests/Host/Providers/CodexItemTests.cs) reproduced the outbound request before the fix and passed afterwards.
[#1263](https://github.com/Tryanks/tcode/pull/1263) | Chat: group and count preview actions separately from computer use | Open
[#1264](https://github.com/Tryanks/tcode/pull/1264) | Cut v0.5.9: PROTOCOL_VERSION 39 | Open. Include v0.5.9 in release interoperability tests.
[#1266](https://github.com/Tryanks/tcode/pull/1266) | Protocol 40: any two versions from 0.6.0 on connect, and the newer one reads the older | Open. Preserve legacy release handshakes alongside range negotiation.
[#1268](https://github.com/Tryanks/tcode/pull/1268) | Self-update: signed releases, in-place install, group and Android updates | Open
[#1269](https://github.com/Tryanks/tcode/pull/1269) | Protocol: declare the serde_json feature it uses, so Traverse builds alone | Rust build only. The C# build does not use Cargo.
[#1267](https://github.com/Tryanks/tcode/pull/1267) | chore(deps): bump the cargo-minor-and-patch group across 1 directory with 23 updates | Cargo dependency update. Check corresponding native dependencies separately.
[#1270](https://github.com/Tryanks/tcode/pull/1270) | Traverse: prefer the post-quantum key exchange between machines and devices | Open
[#1271](https://github.com/Tryanks/tcode/pull/1271) | Markdown tables: show a scrollbar under a table wider than its column | Open
[#1272](https://github.com/Tryanks/tcode/pull/1272) | Runtime: a message after a restart gets its own turn; a quit stops a harness being spawned | Open
[#1274](https://github.com/Tryanks/tcode/pull/1274) | Antigravity on Windows: no console flash from agy's updater; the store no longer needs a temp directory | Open
[#1275](https://github.com/Tryanks/tcode/pull/1275) | Usage: a mark on each limit's bar shows how far it is worth having used by now | Open
[#1276](https://github.com/Tryanks/tcode/pull/1276) | System tray: threads that need you, one click away, and Tcode stays running when its window closes | Open
[#1277](https://github.com/Tryanks/tcode/pull/1277) | Sidebar: clicking inside the rename field no longer cancels the rename | Open
[#1278](https://github.com/Tryanks/tcode/pull/1278) | Show model lists and visibility switches for every provider in Harnesses | Open
[#1279](https://github.com/Tryanks/tcode/pull/1279) | Harness settings: a model switch is sent on its own, and an edit keeps those before it | Open
[#1280](https://github.com/Tryanks/tcode/pull/1280) | Dialogs: Enter no longer closes a dialog that never took it | Open
[#1283](https://github.com/Tryanks/tcode/pull/1283) | Voice input: a speech model the device downloads recognizes speech on Windows, Linux, Android and in the browser, and on macOS by choice | Open
[#1288](https://github.com/Tryanks/tcode/pull/1288) | Thread links: a thread settled long ago opens from its link instead of being reported gone | Open
[#1284](https://github.com/Tryanks/tcode/pull/1284) | Git: read diffs the same under any diff prefix setting | [GitActionsTests](../../tests/Host/SourceControl/GitActionsTests.cs) passed the rename and revision checks with diff.noprefix enabled.
[#1285](https://github.com/Tryanks/tcode/pull/1285) | Cards and sidebar: room above card titles, and a smaller Show more | Open
[#1289](https://github.com/Tryanks/tcode/pull/1289) | Git: an external diff tool does not replace the diff Tcode reads | [GitActionsTests](../../tests/Host/SourceControl/GitActionsTests.cs) passed with an unavailable diff.external driver configured.
[#1290](https://github.com/Tryanks/tcode/pull/1290) | Voice input: Windows x64, Linux and macOS download the speech engine with the model instead of carrying it | Open
[#1292](https://github.com/Tryanks/tcode/pull/1292) | Composer: a flick over it does not swallow the next tap | Open
[#1286](https://github.com/Tryanks/tcode/pull/1286) | Mentions: one @ for threads, files, projects, models and collaborations | Open
[#1293](https://github.com/Tryanks/tcode/pull/1293) | Claude Code: a Workflow run is a delegated thread with one per agent | Open
[#1294](https://github.com/Tryanks/tcode/pull/1294) | Threads name themselves: the agent doing the work titles its thread with set_title | Open
[#1295](https://github.com/Tryanks/tcode/pull/1295) | Cross-thread: what one thread sends another arrives at once, reads as its sender's card, and says what became of it | Open
[#1296](https://github.com/Tryanks/tcode/pull/1296) | A long user message folds behind a fade that opens it when clicked | Open
[#1297](https://github.com/Tryanks/tcode/pull/1297) | A model that hears gets the recording itself: the mic sends what was said as the message | Open
[#1299](https://github.com/Tryanks/tcode/pull/1299) | Quit stops threads through their harness, and reopening offers to restore them | Open
[#1298](https://github.com/Tryanks/tcode/pull/1298) | Antigravity: questions as cards, Tcode's tools loaded up front, and turns closed from agy's own record | Open
