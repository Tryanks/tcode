using System.Text.Json.Nodes;
using Fuju;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private string? EditorDirectory => (string?)SessionStatus?["cwd"] ?? (string?)SessionMeta?["cwd"];

    private bool CanOpenEditor => !OperatingSystem.IsAndroid() && !OperatingSystem.IsIOS()
        && !OperatingSystem.IsBrowser() && Online && Scope != null && !ViewOnly
        && ToolAllowed("editor") && EditorDirectory != null;

    private async Task OpenEditor()
    {
#if !TCODE_BROWSER && !IOS && !ANDROID
        if (!CanOpenEditor || connection is not { } client || EditorDirectory is not { } path) return;
        try
        {
            string thread = SessionId;
            var dismiss = new Signal<bool>(false);
            if (!IsLocalHost)
            {
                if (path.Length >= 3 && char.IsAsciiLetter(path[0]) && path[1] == ':' && path[2] is '/' or '\\')
                {
                    var listing = await Query("browse_directories", new() { ["path"] = "" });
                    var home = ((string?)listing?["content"]?["home"])?.Replace('\\', '/').TrimEnd('/');
                    path = path.Replace('\\', '/').TrimEnd('/');
                    if (home == null || !(path.Equals(home, StringComparison.OrdinalIgnoreCase)
                        || path.StartsWith(home + "/", StringComparison.OrdinalIgnoreCase)))
                        throw new IOException(L("editor.zed.windows_outside_home"));
                    path = "~" + path[home.Length..];
                }
                var info = await client.EditorAsync(new() { ["type"] = "info" });
                if (client != connection || thread != SessionId || !CanOpenEditor) return;
                if ((bool?)info?["dismissed"] != true)
                {
                    var machine = (string?)info?["machine"] ?? HostId;
                    var notice = Column(
                        Text(L("editor.zed.remote_channel").Replace("%{machine}", machine)).Wrap(),
                        Text(L("editor.zed.remote_server").Replace("%{machine}", machine)).Wrap(),
                        Text(L("editor.zed.remote_only_zed")).Wrap()).Gap(8);
                    if ((string?)info?["settings_file"] is { } file)
                        notice.Add(Text(L("editor.zed.remote_settings").Replace("%{file}", file)).Wrap());
                    notice.Add(CheckBox(L("editor.zed.remote_dont_show"), () => dismiss.Value, value => dismiss.Value = value));
                    if (!await Form(L("editor.zed.remote_title"), notice, "editor.zed.remote_open")) return;
                }
            }
            if (client == connection && thread == SessionId && CanOpenEditor)
                await client.EditorAsync(new() { ["type"] = "open", ["path"] = path,
                    ["language"] = language, ["dismiss"] = dismiss.Value });
        }
        catch (Exception ex) { Error = L("editor.zed.open_failed").Replace("%{error}", ex.Message); }
#else
        await Task.CompletedTask;
#endif
    }
}

#if !TCODE_BROWSER && !IOS && !ANDROID
internal sealed partial class Connection
{
    internal Task<JsonNode?> EditorAsync(JsonObject action) => DeviceRequestAsync(new() { ["editor"] = action });
}
#endif

internal sealed partial class Connection
{
    internal async Task<string> OpenPreviewProxyAsync(string slot)
    {
#if TCODE_BROWSER
        await Task.CompletedTask;
        throw new NotSupportedException("Native preview proxy unavailable in the browser.");
#else
        var value = await DeviceRequestAsync(new()
            { ["preview_proxy"] = new JsonObject { ["type"] = "open", ["slot"] = slot } }).ConfigureAwait(false);
        return (string?)value ?? throw new IOException("Missing preview proxy.");
#endif
    }

    internal async Task ClosePreviewProxyAsync(string slot)
    {
#if TCODE_BROWSER
        await Task.CompletedTask;
#else
        if (!Closed)
            await DeviceRequestAsync(new() { ["preview_proxy"] = new JsonObject { ["type"] = "close", ["slot"] = slot } }).ConfigureAwait(false);
#endif
    }

    internal async Task<string> RoutePreviewAsync(string url, string? slot = null)
    {
#if TCODE_BROWSER
        await Task.CompletedTask;
        return url;
#else
        if (machine == "local") return url;
        var response = await DeviceRequestAsync(new() { ["preview_url"] = url, ["preview_slot"] = slot }).ConfigureAwait(false);
        return (string?)response ?? throw new IOException("Missing preview route.");
#endif
    }

#if !TCODE_BROWSER
    private async Task<JsonNode?> DeviceRequestAsync(JsonObject message)
    {
        var token = lifetime.Token;
        var id = Interlocked.Increment(ref nextRequest);
        var waiter = new TaskCompletionSource<JsonNode?>(TaskCreationOptions.RunContinuationsAsynchronously);
        pending[id] = waiter;
        try
        {
            message["id"] = id;
            await WriteMessageAsync(message, token).ConfigureAwait(false);
            return await waiter.Task.WaitAsync(token).ConfigureAwait(false);
        }
        finally { pending.TryRemove(id, out _); }
    }
#endif
}
