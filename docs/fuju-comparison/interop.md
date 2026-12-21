# Native clients and hosts across the v0.5.8 upgrade

[All comparisons](README.md) · [Release](https://github.com/Tryanks/tcode/releases/tag/v0.5.8) · [Upgrade test](../../tests/UI/PreviousReleaseTests.cs)

These are two live Linux desktop windows at 1200 × 800. Each client paired with a fresh host on the same machine. The invitation carried no relay directory and the client received no manually entered network address. Each side discovered the other on the LAN and exchanged application data over iroh. The two host profiles started with the same sample project and conversation.

| Client | Host | Installation |
| --- | --- | --- |
| GPUI v0.5.8 | C# Tcode | Linux x64 release under its matching glibc 2.43 loader. The new service used `Tcode serve --no-web --traverse off`. |
| Fuju | v0.5.8 | Linux x64 C# client. The release server used `tcode-headless serve --traverse off` with browser access bound to loopback. |

The clients opened a settled Codex thread, renamed it, sent `echo tcode-v38` to the remote terminal, read two unstaged changes and toggled **Shorten long commands**. Both databases contained the title entered on the other version of the client. The terminal output came from a real shell. Conversation messages were fixture data.

The release archives were checked before extraction.

| Archive | SHA-256 |
| --- | --- |
| `tcode-0.5.8-linux-x64.tar.gz` | `0cfc98bdbf04bd45c533630ce4b33af0beafb91f1f51e940c478714a68095df4` |
| `tcode-headless-0.5.8-linux-x64.tar.gz` | `85437f34b4ea7506869b5f047039b583fcfa986529ff8bb1fd0839a9f7f714b6` |

The separate upgrade test connects the C# client to the released service, creates a draft, fetches a file, edits the draft and switches the host in place. It checks that the same device can reconnect without pairing again, the release password works over HTTPS, the managed profile retains subsequent edits and the original SQLite database has the same hash. These checks cover the named operations on protocol 38. The new browser invitation and side-question operations require a host that offers them.

## Open a settled thread

GPUI client · C# host | Fuju client · v0.5.8 host
--- | ---
[![GPUI · Open a settled thread](interop/conversation-gpui.png)](interop/conversation-gpui.png) | [![FUJU · Open a settled thread](interop/conversation-fuju.png)](interop/conversation-fuju.png)

## Rename the thread

GPUI client · C# host | Fuju client · v0.5.8 host
--- | ---
[![GPUI · Rename the thread](interop/title-gpui.png)](interop/title-gpui.png) | [![FUJU · Rename the thread](interop/title-fuju.png)](interop/title-fuju.png)

## Send input to a remote shell

GPUI client · C# host | Fuju client · v0.5.8 host
--- | ---
[![GPUI · Send input to a remote shell](interop/terminal-gpui.png)](interop/terminal-gpui.png) | [![FUJU · Send input to a remote shell](interop/terminal-fuju.png)](interop/terminal-fuju.png)

## Read changes from the worktree

GPUI client · C# host | Fuju client · v0.5.8 host
--- | ---
[![GPUI · Read changes from the worktree](interop/git-diff-gpui.png)](interop/git-diff-gpui.png) | [![FUJU · Read changes from the worktree](interop/git-diff-fuju.png)](interop/git-diff-fuju.png)

## Inspect the host settings

GPUI client · C# host | Fuju client · v0.5.8 host
--- | ---
[![GPUI · Inspect the host settings](interop/settings-gpui.png)](interop/settings-gpui.png) | [![FUJU · Inspect the host settings](interop/settings-fuju.png)](interop/settings-fuju.png)

## Turn off long command shortening

GPUI client · C# host | Fuju client · v0.5.8 host
--- | ---
[![GPUI · Turn off long command shortening](interop/toggle-gpui.png)](interop/toggle-gpui.png) | [![FUJU · Turn off long command shortening](interop/toggle-fuju.png)](interop/toggle-fuju.png)
