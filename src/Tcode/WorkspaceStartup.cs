using System.Text.Json.Nodes;

namespace Tcode;

public sealed partial class Workspace
{
#if TCODE_DESKTOP
    internal DesktopOptions LaunchOptions { get; init; } = DesktopMain.Options;
#endif

    private void ChooseInitialThread()
    {
        if (initialSelectionStarted || requestedThread != null || !HostIsVisible || Page != "threads" ||
            ActivePane.Thread.SessionId.Length > 0) return;
        initialSelectionStarted = true;
        string? directory = null;
        bool latest = false;
#if TCODE_DESKTOP
        if (IsLocalHost) directory = LaunchOptions.Directory;
        latest = LaunchOptions.Has("--open-latest");
#endif
        if (directory == null && delivery.PendingSession is { } pending &&
            replica.Sessions.TryGetValue(pending, out var record) && record["archived_at"] == null)
        {
            SelectPaneSession(pending, ActivePane);
            return;
        }
        if (directory == null && !latest)
        {
            if (RestoreDeviceNavigation() || Design.CompactFor(window) || FloatingSidebar && !SidebarCollapsed) return;
        }
        _ = OpenInitialThread(latest, directory);
    }

    private async Task OpenInitialThread(bool latest, string? directory)
    {
        var slot = ActivePane;
        int version = navigationVersion;
        bool StillWaiting() => !Unmounted.IsCancellationRequested && version == navigationVersion && HostIsVisible &&
            requestedThread == null && ActivePane == slot && slot.Thread.SessionId.Length == 0 && Page is "threads" or "chat";
        if (ViewOnly || (string?)Scope?["type"] != "full")
        {
            if (latest && replica.Sessions.Values.Where(row => row["archived_at"] == null)
                .OrderByDescending(row => (long?)row["updated_at"]).FirstOrDefault() is { } visible)
                SelectPaneSession(visible["id"]!.ToString(), slot);
            return;
        }
        async Task OpenDraft(string? projectId = null, string? root = null)
        {
            if (projectId == null)
            {
                var projects = Projects.Where(p => !Flag(p, "quick_chat"));
                var last = (string?)Settings?["last_project_id"];
                var project = projects.FirstOrDefault(p => (string?)p["id"] == last) ?? projects.FirstOrDefault();
                projectId = (string?)project?["id"];
                root = (string?)project?["root"];
            }
            var command = projectId == null ? SendCommand("start_scratch_draft") :
                SendCommand("start_draft", new() { ["project_id"] = projectId, ["cwd"] = root });
            var draft = await command.ConfigureAwait(false);
            window.Post(() =>
            {
                if (directory == null && !latest && Design.CompactFor(window)) return;
                if (StillWaiting() && (string?)draft?["type"] == "session_id" && (string?)draft["content"] is { } created)
                    SelectPaneSession(created, slot, newlyCreated: true);
            });
        }
        if (directory != null)
        {
            var project = await SendCommand("create_project", new() { ["root"] = directory }).ConfigureAwait(false);
            window.Post(() =>
            {
                if (!StillWaiting() || Field(project, "type") != "project_id" ||
                    (string?)project?["content"] is not { Length: > 0 } id) return;
                var recent = latest ? replica.Sessions.Values.Where(row =>
                    (string?)row["project_id"] == id && InThreadRoster(row))
                    .OrderByDescending(row => (long?)row["updated_at"]).FirstOrDefault() : null;
                if ((string?)recent?["id"] is { } existing) SelectPaneSession(existing, slot);
                else _ = OpenDraft(id, directory);
            });
            return;
        }
        if (!latest) { await OpenDraft().ConfigureAwait(false); return; }
        var result = await SendCommand("open_latest_session").ConfigureAwait(false);
        window.Post(() =>
        {
            if (!StillWaiting() || (string?)result?["type"] != "session_id") return;
            if ((string?)result["content"] is { } id) SelectPaneSession(id, slot);
            else _ = OpenDraft();
        });
    }
}
