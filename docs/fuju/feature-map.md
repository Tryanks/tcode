# Fuju migration feature map

[Architecture audit](audit.md) · [Maintainer review](https://github.com/Tryanks/tcode/pull/1250#pullrequestreview-6326912375) · [Source baseline](https://github.com/Tryanks/tcode/tree/8f53c7db37e9b68e60cabf8ca69f54ae46603bf8)

The scope is the whole product. Each ID links an upstream decision to its C# owner and a check to perform in a running application. Owners are logical modules, some sharing an assembly. See the [per-feature verification record](verification/README.md) for observed results, environments and remaining gaps, with [test changes and regressions](verification/regressions.md) recorded separately.

| Inventory | Boundaries |
|---|---|
| [Application and delivery](app-map.md) | Host lifetime, protocol, reconnect, authenticated browser, product packaging, CI and contribution process |
| [Providers](providers-map.md) | Seven native adapters, ACP, accounts, catalogs, authentication, updates and plugins |
| [Threads and data](lifecycle-map.md) | State, event history, queue, system of record, collaboration, handoff, recovery and import |
| [Access](access-map.md) | iroh, Traverse, pairing, groups, spaces, project transfers, remote threads and SSH |
| [Tools](tools-map.md) | Five MCP servers, terminal, preview and desktop integration |
| [Files and reviews](services-map.md) | Files, projects, worktrees, diffs, Git, forges, PRs and stacks |
| [Clients](screens-map.md) | Shared shell and interactions, languages, settings, accessibility, iOS, Android and tablet behavior |
| [Protocol cross-check](contract-map.md) | Commands, queries, topics, wire and agent events, settings, tool and machine operations |

## Changes of form

The baseline above is supplemented by [side questions](providers-map.md) (P55), [embedded preview fullscreen policy](tools-map.md) (T58) and [preedit caret positioning](screens-map.md) (U15) through [main at 44cb442d](https://github.com/Tryanks/tcode/tree/44cb442d9e6e4206531adb42b7e3d68de1e0090c).

No user capability is proposed for removal. Keep the desktop, mobile, browser, server-only and self-hosted relay use cases. Replace the separate headless distribution with a role of the Tcode application, including a compatibility entry point for existing launch workflows. Replace GPUI presentation with Fuju controls, and the browser renderer with Tryanks.Fuju.Web. Replace the insecure URL-only access path with authenticated encrypted remote access. No credential belongs in a shared URL. These changes preserve the goals of running without a monitor and accessing the user's machine from a paired client.

The earlier experiment also exposed useful actions such as editing local text, submitting GitHub reviews, and comparing visible prompts in multiple threads. Retain useful workflows under their domain owners. Its private library is a separate import source. Never select it in preference to an existing Tcode profile.

## Evidence

A run records map IDs, build, OS, device, agent and version when applicable, exercised actions, outcome and gaps. A build, isolated test or source trace is recorded separately from a real run. Every ID without a real result remains unverified. Use synthetic projects and redact personal data. Never post real authentication links, messages or credentials. Review submissions, merges and other external writes require an authorized disposable target.
