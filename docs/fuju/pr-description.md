## Problem and behavior

The first C# rewrite lost access to existing threads and replaced a state-owning host with a window-level workspace. This revision follows the [maintainer's review](https://github.com/Tryanks/tcode/pull/1250#pullrequestreview-6326912375) on the original PR. **Work in progress. Please do not merge yet.**

The desktop now starts a separate host using the same executable. Tcode can also serve an HTTPS browser client with no window. A URL carries no authority. The browser signs in, receives a device cookie and uses a same-origin secure WebSocket. Native devices use iroh. Existing v0.5.8 profiles can be tested on a copy, including compressed events and original image data.

## Ownership and coverage

- The [architecture audit](https://github.com/jiayuqi7813/tcode/blob/codex/fuju-gui-migration/docs/fuju/audit.md) records 22 findings about saved state, delivery, queues, stale accounts, projects, history and input. The [feature map](https://github.com/jiayuqi7813/tcode/blob/codex/fuju-gui-migration/docs/fuju/feature-map.md) assigns 353 behaviors to modules and the [protocol inventory](https://github.com/jiayuqi7813/tcode/blob/codex/fuju-gui-migration/docs/fuju/contract-map.md) tracks baseline operations.
- The host owns persistence, access, agent lifetimes and the canonical event stream. The Fuju clients own navigation, composition and display state. Seven native adapters coexist with ACP. The web backend is Tryanks.Fuju.Web. The separate Traverse service hosts the relay and discovery network.
- Host tests cover profile recovery, event ordering, command delivery, scoped devices, providers, MCP, terminal and repository operations. Client tests exercise the same host through the window controls. Published-package checks start the installed executable, pair independent profiles, consume the one-use invitation, sign in through Chromium and receive a session index before and after a narrow-window reload.
- The old test binaries exercised a retired implementation. Equivalent product contracts still need independent checks against the inventory. The changes restore the original contribution principles, process and locales. No product removal is proposed.

## Verification and gaps

On Debian 13 x64 with .NET 11.0.101, the v0.5.8 baseline at 8f53c7db passed the original core, protocol, agent and client suites (92, 12, 263 and 26 tests). The baseline core build without default features failed at three process-only constructor calls. The new host read real v38 databases and restored a Japanese draft and a compressed image transcript. The source files retained their original hashes.

The new published Linux app passed the three CLI and Chromium checks. Live CLI probes covered Codex, Claude Code, pi, OpenCode and additional ACP negotiation. Live Linux tests covered iroh, SSH, SFTP, a real PTY, a local Git stack and the self-hosted relay. Old Traverse data with 75 signed rows was read back byte-for-byte. These checks do not establish feature parity across all operating systems, devices, provider accounts and forges. Physical mobile devices, signed release builds, paid turns and the complete screenshot matrix remain open.

- [ ] This change alters the wire protocol, so the next release needs a `PROTOCOL_VERSION` bump. The v38 interoperability review remains open.
