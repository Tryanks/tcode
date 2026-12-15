# Verification by feature

[Feature inventory](../feature-map.md) · [Architecture audit](../audit.md) · [Before and after](../../fuju-comparison/README.md) · [PR summary](../pr-description.md)

Area | Live exercise | Controlled case | Build or source | Open | Total
---|---:|---:|---:|---:|---:
[Application and delivery](app.md) | 19 | 0 | 1 | 0 | 20
[Providers and harnesses](providers.md) | 51 | 4 | 0 | 0 | 55
[Threads and data](lifecycle.md) | 55 | 0 | 0 | 0 | 55
[Remote access](access.md) | 53 | 0 | 0 | 0 | 53
[MCP, terminals and preview](../tools-map.md) | 0 | 0 | 0 | 58 | 58
[Files, Git and reviews](../services-map.md) | 0 | 0 | 0 | 55 | 55
[Clients and settings](screens.md) | 15 | 0 | 0 | 44 | 59
**Total** | 193 | 4 | 1 | 157 | 355

## How to read this record

- **Live exercise** means I exercised the named behavior in a running client, host, installed program, OS service or real repository. The notes identify seeded inputs and substitutions. This records what I observed for that part of the row. It does not certify every variant on every platform.
- **Controlled case** means a fixture, injected reply or controlled process supplied the behavior being measured. These rows still need their live counterpart.
- **Build or source** covers work such as checking a release rule against the implementation. Compilation by itself establishes no user interaction.
- **Open** includes unrecorded checks. The linked inventory gives the steps to reproduce them.

The first link in each inventory row points to the original implementation. The Evidence link leads to the result for the same ID, with its limits, current implementation and relevant test code. Related tests are there for reproducing individual decisions. A passing unit test alone does not establish a live result.

## Environments

Unless a row specifies another platform, the host and desktop ran on Debian 13 x86-64 with .NET SDK 11.0.101. Linux desktop work used X11 and a separate Wayland session for native preview. UI exercises include real app windows and mounted Fuju windows connected to local hosts. Compact Linux exercises use the same shell at phone widths. Browser work used Chromium with Tcode's own HTTPS endpoint. Each project, profile and server used for state-changing checks was disposable.

I used [the seven-job run on 025e8fa4](https://github.com/jiayuqi7813/tcode/actions/runs/49604016858) to check the platform matrix before the subsequent import and dialog changes. The [Android emulator](https://github.com/jiayuqi7813/tcode/actions/runs/49604016858/job/152754829455) ran ten cold launches and ten foreground transitions with a LAN host. The [Apple silicon job](https://github.com/jiayuqi7813/tcode/actions/runs/49604016858/job/152757518117) used Xcode 27 and the iPhone 17 simulator with iOS 27.2. Windows and Linux jobs included x64 and ARM64 packages. A simulator, a desktop resize and a signed physical-device install are different checks. The rows state which one ran.

## Agents

The Linux runs used Claude Code 2.1.346, Codex CLI 0.172.0-alpha.2, pi 1.10.0 on Node 24.22.3, OpenCode 2.5.1, Grok 1.0.112 and Antigravity CLI 1.5.31. ACP exercises included OpenCode, codex-acp 0.16.0 and pi-acp 0.0.36. Cursor 2026.12.10-bbb5732 reached its signed-out boundary. A signed-in Cursor turn still needs a suitable account.

A real CLI paired with a local model endpoint exercised its protocol, subprocess, files, events and cancellation. I did not use those results to claim a paid account, vendor inference or a cloud quota check. Controlled endpoints supplied model output, delays and failure cases. Local iroh tests connected separate endpoints. They do not establish public relay reliability or travel across an uncontrolled NAT.

## Reproducing checks

Follow [the contribution guide](../../../CONTRIBUTING.md#verifying-real-behaviour) for disposable profiles, the provider trace tool and the compact shell. [The workflow](../../../.github/workflows/verify.yml) has the OS-specific commands. The [capture manifest](../../fuju-comparison/captures.tsv) records each image's viewport, path and SHA-256 digest. Neither account secrets nor raw user histories are included.
