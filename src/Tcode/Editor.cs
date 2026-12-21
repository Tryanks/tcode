using System.Text.Json.Nodes;
using Fuju;
#if TCODE_DESKTOP
using Tcode.Remote;
#endif
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private string? EditorDirectory => (string?)SessionStatus?["cwd"] ?? (string?)SessionMeta?["cwd"];

    private bool CanOpenEditor => !OperatingSystem.IsAndroid() && !OperatingSystem.IsIOS()
        && !OperatingSystem.IsBrowser() && Online && Scope != null && !ViewOnly
        && ToolAllowed("editor") && EditorDirectory != null;

    private async Task OpenEditor(string? file = null)
    {
#if TCODE_DESKTOP
        if (!CanOpenEditor || connection is not { } client || (file ?? EditorDirectory) is not { } path) return;
        try
        {
            if (IsLocalHost)
            {
                await EditorBridge.OpenLocalAsync(path, Unmounted);
                return;
            }
            var thread = SessionId;
            var link = client.EditorConnection;
            if (path.Length >= 3 && char.IsAsciiLetter(path[0]) && path[1] == ':' && path[2] is '/' or '\\')
            {
                var home = Common.HostHome;
                if (home is null)
                {
                    var listing = await Query("browse_directories", new() { ["path"] = "" });
                    home = (string?)listing?["content"]?["home"] ?? (string?)listing?["content"]?["directory"];
                }
                try { path = EditorBridge.RemotePath(path, home); }
                catch (ArgumentException) { throw new IOException(L("editor.zed.windows_outside_home")); }
            }
            if (client != connection || thread != SessionId || !CanOpenEditor) return;
            var dismiss = new Signal<bool>(false);
            if ((bool?)DevicePreferences.Read("navigation", "remote_zed_note_dismissed") != true)
            {
                var machine = (string?)Hosting?["host_name"] ?? (string?)Settings?["remote_host_name"] ?? HostId;
                var notice = Column(
                    Text(L("editor.zed.remote_channel").Replace("%{machine}", machine)).Wrap(),
                    Text(L("editor.zed.remote_server").Replace("%{machine}", machine)).Wrap(),
                    Text(L("editor.zed.remote_only_zed")).Wrap(),
                    Text(L("editor.zed.remote_settings").Replace("%{file}", EditorBridge.SettingsPath)).Wrap(),
                    CheckBox(L("editor.zed.remote_dont_show"), () => dismiss.Value, value => dismiss.Value = value)).Gap(8);
                if (!await Form(L("editor.zed.remote_title"), notice, "editor.zed.remote_open")) return;
            }
            if (client != connection || thread != SessionId || !CanOpenEditor) return;
            await DesktopMain.Editor.OpenAsync(link, path, Unmounted);
            if (dismiss.Value) DevicePreferences.Save(true, "navigation", "remote_zed_note_dismissed");
        }
        catch (OperationCanceledException) when (Unmounted.IsCancellationRequested) { }
        catch (Exception ex) { Error = L("editor.zed.open_failed").Replace("%{error}", ex.Message); }
#else
        await Task.CompletedTask;
#endif
    }
}

#if TCODE_DESKTOP
internal sealed partial class Connection
{
    internal RemoteConnection EditorConnection => remote ?? throw new IOException("Machine disconnected.");
}
#endif
