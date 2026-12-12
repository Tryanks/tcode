# Tcode

A .NET 11 and Fuju workspace for terminal coding agents. Use the desktop window or open a browser on the same running application. Each window has its own navigation and draft. Projects, saved conversations, running turns and approval decisions are shared.

## Start

Install the [.NET 11 SDK](https://dotnet.microsoft.com/download/dotnet/11.0) and a [Fuju](https://github.com/eimsound/Fuju) native build toolchain. Linux x64 needs Clang, the system development files, zlib and a working font configuration. Windows x64 needs Visual Studio's Desktop development with C++ tools. Apple silicon needs Xcode command line tools and a macOS version supported by Fuju.

```console
dotnet run --project src -- .
```

Open a trusted folder, choose an installed agent below the composer and send a message. Use **Settings → Coding agents** to set an executable, optional model or extra CLI arguments as a JSON array of strings. Sign in with the CLI itself. Never paste credentials into the arguments field. New threads take a snapshot of the selected profile. Use **Ctrl+Enter** or **⌘+Enter** to submit.

| Agent | Default executable | Transport |
| --- | --- | --- |
| Codex | `codex` | app-server |
| Claude Code | `claude` | streaming JSON |
| pi | `pi` | RPC |
| OpenCode | `opencode` | ACP |
| Cursor | `cursor-agent` | ACP |
| Grok | `grok` | agent stdio |
| Antigravity | `agy` | ACP |
| Custom ACP | choose in Settings | ACP over stdio |

Image input and session restoration depend on the agent. Custom ACP servers must handle their own file and terminal operations. An agent runs with its own local permissions. Tcode can display approval requests only when the agent asks.

## Browser access

Use **Settings → Browser access → Start** on the desktop, then **Open browser** or **Copy link**. **Stop** disconnects the pages. You can also start with the server enabled. The second command below runs the same executable on a machine without a display.

```console
dotnet run --project src -- --web --port 8787 .
dotnet run --project src -- --browser-only --port 8787 .
```

Both commands print the private URL. Keep the entire query string. By default the server only accepts loopback connections, chooses a free port and generates a fresh access token at each start. To use another device, prefer a private tunnel to loopback. Only use `--listen <IP>` on a network you control. Direct HTTP traffic is unencrypted.

**Anyone with the URL and network access can control this computer through Tcode**, including its terminal, project files and signed-in CLIs. There is no per-user isolation. Do not publish the link, forward the port publicly or share startup logs.

## Workspace

- Stream responses with incremental [Fuju.Markdown](https://github.com/eimsound/Fuju.Toolkit), expand tool output, view images, queue follow-ups and decide pending approvals. Search, rename, pin or archive threads. Selecting an archived entry restores it. Use **More → Export Markdown** for a portable transcript including its images.
- **Collaboration** sends the same visible prompt to multiple agents in separate threads after you confirm they share a working tree. Compare their answers and optionally edit the exact synthesis prompt before sending it. The comparison lives in this window. Its threads remain in the library.
- Browse and edit UTF-8 files up to 512 KiB. Open the repository root for Git. Inspect changes, stage files, commit, switch branches and manage worktrees. The terminal keeps running when you switch pages in the same window.
- Use **Pull requests** with a signed-in GitHub CLI to inspect patches and discussion, create a PR or submit a review. Network writes require confirmation.
- View recent activity and agent-reported token totals. Open a preview with [Fuju.WebView](https://github.com/eimsound/Fuju.WebView) when a desktop engine is available. Browser users open a new tab on their device.
- Data lives in `Tcode/library.json` and the adjacent `library.json.images` directory under the OS local application data directory. Set `TCODE_HOME` to choose another directory. Together these contain plaintext prompts, images, outputs, session IDs and agent options. Keep it private. Only one process may use a directory. Interrupted turns do not restart automatically.

## Build and publish

```console
dotnet build
dotnet test --no-build
dotnet publish src -c Release -o artifacts/Tcode
```

Publish on the target OS. Ship the entire output directory, including `fuju-web/` from [Tryanks.Fuju.Web](https://github.com/Tryanks/Fuju.Web). The browser receives a DOM view of the running application. No separate server executable or WebAssembly workload is required.

On Linux use `-p:BundleWpe=true` to include the optional WPE WebKit runtime for embedded preview. Install bubblewrap and xdg-dbus-proxy for sandboxing. Without a supported engine Preview opens the system browser.

This major version uses a new local data format. It does not import older libraries. Phones and tablets use the responsive browser interface. Native mobile clients, peer-to-peer machine groups, provider-specific rewind and plugin hosting are outside the current build.

[Contributing](CONTRIBUTING.md) · [MIT license](LICENSE)
