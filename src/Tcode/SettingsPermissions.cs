using System.Diagnostics;
using System.Text.Json.Nodes;
using Fuju;
using Fuju.Fluent;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private JsonNode? computerPermissions;
    private bool permissionCheckFailed, screenRestartNeeded, permissionMarkerPending;
    private bool restoringPermissions, relaunchRequested;
    private readonly HashSet<string> attemptedPermissions = [];

    private bool LocalMac => IsLocalHost && OperatingSystem.IsMacOS();

    private int permissionRequest;

    private void InvalidatePermissions()
    {
        permissionRequest++;
        computerPermissions = null;
        permissionCheckFailed = false;
    }

    private void PermissionScopeReady()
    {
        InvalidatePermissions();
        if (ViewOnly || (string?)Scope?["type"] != "full") return;
        if (SettingsSection == "settings.computer_use") _ = ReadComputerPermissions();
        if (LocalMac && !restoringPermissions && paneOwner == null)
        {
            restoringPermissions = true;
            _ = RestorePermissionSettings();
        }
    }

    private async Task RestorePermissionSettings()
    {
        var client = connection;
        var response = await SendCommand("apply_pending_relaunch").ConfigureAwait(false);
        if (client == null || response?["content"] is not JsonObject marker || (string?)marker["section"] != "computer_use") return;
        window.Post(() =>
        {
            if (!Current(client) || !HasHostSettings) return;
            if ((string?)marker["session_id"] is { } id) SelectSession(id);
            SetSettingsSection("settings.computer_use");
            Page = "settings";
        });
    }

    private async Task ReadComputerPermissions(bool recheck = false)
    {
        var client = connection;
        if (client == null || !HasHostSettings) return;
        int request = ++permissionRequest;
        var response = await Request("query", "computer_use_permissions", null, onError: _ => { }).ConfigureAwait(false);
        if (Unmounted.IsCancellationRequested) return;
        window.Post(() =>
        {
            if (!Current(client) || !HasHostSettings || request != permissionRequest) return;
            SetComputerPermissions(response?["content"]);
            if (recheck && permissionMarkerPending && (bool?)computerPermissions?["status"]?["screen_recording"] == false)
            {
                permissionMarkerPending = false;
                Command("clear_relaunch_marker");
            }
        });
    }

    private void SetComputerPermissions(JsonNode? value)
    {
        if (LocalMac && (bool?)computerPermissions?["status"]?["screen_recording"] == false &&
            (bool?)value?["status"]?["screen_recording"] == true) screenRestartNeeded = true;
        computerPermissions = value;
        permissionCheckFailed = value == null;
        SettingsRevision++;
    }

    private Node ComputerPermissionControls() => DataSettings(() =>
    {
        var rows = new List<Node>();
        switch (Online ? (string?)computerPermissions?["platform"] : null)
        {
            case "mac_os":
                foreach (string kind in new[] { "accessibility", "screen_recording" })
                {
                    bool granted = (bool?)computerPermissions?["status"]?[kind] == true;
                    rows.Add(Row(Column(Text(L($"permissions.{kind}.name")), Text(L($"permissions.{kind}.why")).Wrap()).Grow(),
                        Text(L(granted ? "permissions.granted" : "permissions.missing"))).Gap(8));
                    if (LocalMac && !granted)
                        rows.Add(Button(L(attemptedPermissions.Contains(kind) ? "permissions.open_settings" : "permissions.grant"),
                            async ct => await ManageComputerPermission(kind)));
                }
                if (!LocalMac)
                {
                    string machine = (string?)Hosting?["host_name"] ?? HostId;
                    rows.Add(Text(L("permissions.manage_on_host").Replace("%{host}", machine)).Wrap());
                    rows.Add(Text(L("permissions.restart_on_host")).Wrap());
                }
                else if (screenRestartNeeded)
                {
                    rows.Add(Text(L("permissions.restart_banner")).Wrap());
                    rows.Add(Button(L("permissions.relaunch"), RestartForComputerPermissions));
                }
                break;
            case "not_required": rows.Add(SettingsBodyText(L("permissions.not_required")).Wrap()); break;
            case "unsupported": rows.Add(SettingsBodyText(L("permissions.host_unsupported")).Wrap()); break;
            default: rows.Add(Text(() => L(!Online ? "permissions.disconnected" : permissionCheckFailed ? "permissions.check_failed" : "permissions.checking")).Wrap()); break;
        }
        var recheck = Button(L("permissions.recheck"), () => _ = ReadComputerPermissions(recheck: true))
            .Enabled(() => Online);
        rows.Add(Design.Compact ? recheck.AlignSelf(Align.Stretch) : recheck.AlignSelf(Align.Start));
        return rows;
    }, 8);

    private async Task<bool> WritePermissionMarker() => await SendCommand("write_relaunch_marker", new()
        { ["session_id"] = SessionId.Length == 0 ? null : SessionId, ["reopen_settings"] = "computer_use" }) != null;

    private async Task ManageComputerPermission(string kind)
    {
#if !TCODE_BROWSER && !IOS && !ANDROID
        if (!LocalMac || ViewOnly || !Online || connection is not { } client) return;
        try
        {
            bool openSettings = attemptedPermissions.Contains(kind);
            if (!openSettings && kind == "screen_recording")
            {
                if (!await WritePermissionMarker()) return;
                permissionMarkerPending = true;
            }
            if (!Current(client)) return;
            permissionRequest++;
            attemptedPermissions.Add(kind);
            SettingsRevision++;
            var result = await client.ManagePermissionAsync(kind, openSettings);
            if (Current(client)) SetComputerPermissions(result);
        }
        catch (Exception error) { Error = error.Message; }
#else
        await Task.CompletedTask;
#endif
    }

    private async Task RestartForComputerPermissions()
    {
        if (!LocalMac || !await WritePermissionMarker()) return;
        var owner = paneOwner ?? this;
        owner.relaunchRequested = true;
        if (!await window.Close())
        {
            owner.relaunchRequested = false;
            if (Online && !permissionMarkerPending) await SendCommand("clear_relaunch_marker");
        }
    }

    internal bool RelaunchAfterShutdown()
    {
        if (!relaunchRequested || !LocalMac) return true;
        relaunchRequested = false;
#if !TCODE_BROWSER && !IOS && !ANDROID
        try
        {
            var application = new DirectoryInfo(AppContext.BaseDirectory);
            while (application != null && application.Extension != ".app") application = application.Parent;
            ProcessStartInfo start;
            if (application != null)
            {
                start = new("/usr/bin/open") { UseShellExecute = false };
                start.ArgumentList.Add("-n");
                start.ArgumentList.Add(application.FullName);
            }
            else
            {
                start = new(Environment.ProcessPath ?? throw new IOException("Missing application executable.")) { UseShellExecute = false };
                if (Path.GetFileName(start.FileName) == "dotnet") start.ArgumentList.Add(Environment.GetCommandLineArgs()[0]);
            }
            using var process = Process.Start(start) ?? throw new IOException("Could not start Tcode.");
            return true;
        }
        catch (Exception error)
        {
            _ = Connect();
            Error = L("permissions.relaunch_failed").Replace("%{error}", error.Message);
            return false;
        }
#else
        return false;
#endif
    }
}

#if !TCODE_BROWSER && !IOS && !ANDROID
internal sealed partial class Connection
{
    internal Task<JsonNode?> ManagePermissionAsync(string kind, bool openSettings)
    {
        if (machine != "local") throw new IOException("Manage permissions on the host computer.");
        if (openSettings) Host.ComputerUsePermissions.OpenSettings(kind);
        else Host.ComputerUsePermissions.Request(kind);
        return Task.FromResult<JsonNode?>(Host.ComputerUsePermissions.Status());
    }
}
#endif
