using System.Text.Json.Nodes;
using Fuju;
using Fuju.Theming;

namespace Tcode;

public sealed partial class Workspace
{
    private string paletteOrigin = "chat";
    private string MainPage => Page == "palette" ? paletteOrigin : Page;

    internal Func<IReadOnlyList<Workspace>>? ProjectPickerHosts { get; init; }
    private string? paletteProject;

    private void OpenPalette() => OpenPalette(null);

    private void OpenPalette(string? project)
    {
        if (Page == "palette") return;
        paletteProject = project;
        paletteOrigin = Page;
        Page = "palette";
    }

    private void DismissPalette() => Page = paletteOrigin;

    private sealed record PaletteItem(string Title, string Icon, string Group, Action Select, string? Detail = null,
        JsonNode? ProjectIcon = null, string? HostName = null, long? UpdatedAt = null, bool Current = false, Workspace? Host = null, bool KeepOpen = false);

    private static int? PaletteScore(string query, string title)
    {
        if (query.Length == 0) return 0;
        var letters = query.ToLowerInvariant().EnumerateRunes().ToArray();
        int matched = 0, position = 0, last = -1, score = 0;
        foreach (var letter in title.ToLowerInvariant().EnumerateRunes())
        {
            if (letter == letters[matched])
            {
                score += last < 0 ? 5 - Math.Min(5, position) : last + 1 == position ? 10 : 1;
                last = position;
                if (++matched == letters.Length) return score;
            }
            position++;
        }
        return null;
    }

    private IReadOnlyList<Workspace> PaletteHosts()
    {
        var attached = ProjectPickerHosts?.Invoke();
        return attached is { Count: > 0 } ? attached : [this];
    }

    private void OnPaletteHost(Workspace host, Action action)
    {
        if (!host.IsMounted || !host.Online || !PaletteHosts().Contains(host)) return;
        if (host != this) host.ActivateForNotification?.Invoke();
        if (host.HostIsVisible) action();
    }

    private List<PaletteItem> DraftProjectMatches(string query)
    {
        var hosts = PaletteHosts();
        bool several = hosts.Count > 1;
        var items = new List<PaletteItem>();
        foreach (var host in hosts)
        {
            _ = host.IndexRevision;
            if (host.ViewOnly || several && !host.Online) continue;
            string? hostName = several ? host.HostLabel?.Invoke() ?? host.HostId : null;
            var lastActivity = host.Common.Sessions.Values.Where(InThreadRoster)
                .GroupBy(row => Field(row, "project_id")).ToDictionary(group => group.Key,
                    group => group.Max(row => (long?)row["updated_at"]));
            bool hasQuick = false;
            void Add(string id, string title, JsonNode? artwork, long? updatedAt)
            {
                if (PaletteScore(query, title) == null && !(hostName?.StartsWith(query, StringComparison.CurrentCultureIgnoreCase) ?? false)) return;
                items.Add(new(title, artwork == null ? "message-square" : "folder", "", () =>
                {
                    if (!host.ViewOnly) OnPaletteHost(host, () => _ = host.StartProjectThread(id));
                }, ProjectIcon: artwork, HostName: hostName, UpdatedAt: updatedAt, Current: host == this && paletteProject == id, Host: host));
            }
            foreach (var project in host.Projects)
            {
                string id = Field(project, "id");
                long? last = lastActivity.GetValueOrDefault(id);
                if (Flag(project, "quick_chat"))
                {
                    if (!hasQuick) Add("", L("sidebar.quick_chat"), null, last);
                    hasQuick = true;
                }
                else Add(id, Field(project, "name"), project, last);
            }
            if (!hasQuick && Field(host.Scope, "type") == "full") Add("", L("sidebar.quick_chat"), null, null);
        }
        return items.OrderByDescending(item => item.UpdatedAt).ThenBy(item => item.Title, StringComparer.CurrentCultureIgnoreCase).ToList();
    }

    private List<PaletteItem> CommandMatches(string query, PaletteSearch pages)
    {
        var active = ActivePane.View ?? this;
        var attached = PaletteHosts();
        bool several = attached.Count > 1;
        var hosts = attached.Where(host => !several || host.Online).ToArray();
        string Label(Workspace host, string key) => several
            ? L("palette." + key + "_on").Replace("%{host}", host.SettingsHostName()) : L("palette." + key);

        var entries = new List<PaletteItem>();
        void ActionItem(string title, string icon, Action action) => entries.Add(new(title, icon, L("palette.actions"), action));
        void Command(string key, string icon, Action action) => ActionItem(L(key), icon, action);
        foreach (var host in hosts)
        {
            _ = host.IndexRevision;
            if (host.ViewOnly) continue;
            if (Field(host.Scope, "type") == "full")
                ActionItem(several ? Label(host, "quick_chat") : L("sidebar.quick_chat"), "plus", () =>
                    OnPaletteHost(host, () => _ = host.StartProjectThread("")));
            foreach (var project in host.Projects)
            {
                string id = Field(project, "id");
                if (Flag(project, "quick_chat")) continue;
                string label = Label(host, "new_thread").Replace("%{project}", Field(project, "name"));
                entries.Add(new(label, "folder", L("palette.actions"), () =>
                {
                    if (host.ViewOnly || !host.replica.Projects.ContainsKey(id)) return;
                    OnPaletteHost(host, () => _ = host.StartProjectThread(id));
                }, ProjectIcon: project, Host: host));
            }
        }
        Command("palette.open_settings", "settings", () => Page = "settings");
        Command("palette.toggle_theme", "moon", () => DevicePreferences.Save(
            JsonValue.Create(WindowHost.Current?.Theme.IsDark == true ? "light" : "dark"), "appearance"));
        if (ActivePane.Thread.SessionId.Length > 0)
        {
            Command("palette.toggle_diff", "panel-right", () => active.ToggleTool("diff"));
            if (active.ToolAllowed("terminals")) Command("palette.toggle_terminal", "square-terminal", () => active.ToggleTool("terminal"));
            if (active.PreviewEnabled && active.ToolAllowed("preview")) Command("palette.open_preview", "globe", () => active.OpenTool("preview"));
        }
        if (!Design.Compact)
        {
            foreach (var (key, icon, action) in AvailablePaneActions())
                Command(key, icon, action);
        }
        foreach (var host in hosts.Where(host => !host.ViewOnly && Field(host.Scope, "type") == "full"))
            ActionItem(Label(host, "check_updates"), "inbox", () =>
            {
                if (host.HasHostSettings) host.Command("check_provider_versions");
            });
        if (ActivePane.Thread.SessionId is { Length: > 0 } threadId)
        {
            var id = threadId;
            if (!ViewOnly && ThreadMeta(id)?["worktree"] != null)
                Command("palette.merge_worktree", "inbox", () => active.Command("merge_worktree", SessionFields(id)));
            if (active.CanOpenEditor) Command("chat.open_zed", "external-link", () => _ = active.OpenEditor());
            Command("palette.export_jsonl", "file-text", () => _ = ExportThread(id, "jsonl"));
            Command("palette.export_markdown", "file-text", () => _ = ExportThread(id, "markdown"));
        }
        Command("hosts.title", "monitor", showMachines);
        bool actionsOnly = query.StartsWith('>');
        if (actionsOnly) query = query.TrimStart('>').TrimStart();
        List<PaletteItem> Ranked(IEnumerable<PaletteItem> items) => items
            .Select(item => (Item: item, Score: PaletteScore(query, item.Title)))
            .Where(match => match.Score.HasValue).OrderByDescending(match => match.Score)
            .Select(match => match.Item).ToList();
        var matching = Ranked(entries);
        if (actionsOnly) return matching;
        foreach (var host in hosts)
        {
            var titles = host.replica.Sessions.Values.Concat(pages.For(host)?.Settled ?? []);
            matching.AddRange(Ranked(titles.Where(InThreadRoster).DistinctBy(row => Field(row, "id"))
                .OrderByDescending(row => (long?)row["updated_at"]).Select(row =>
                {
                    string id = Field(row, "id");
                    var project = host.replica.Projects.GetValueOrDefault(Field(row, "project_id"));
                    return new PaletteItem(Field(row, "title"), "square-terminal", Label(host, "threads"),
                        () => OnPaletteHost(host, () =>
                        {
                            if (!host.replica.Sessions.ContainsKey(id)) host.browsedThreads[id] = row;
                            host.SelectSession(id);
                        }), (string?)project?["name"], UpdatedAt: (long?)row["updated_at"], Host: host);
                })));
        }
        foreach (var host in hosts)
        {
            if (pages.For(host) is not { } page) continue;
            string group = Label(host, "messages");
            foreach (var hit in page.Hits)
            {
                if ((string?)hit["session_id"] is not { } id) continue;
                matching.Add(new((string?)hit["session_title"] ?? id, "message-square", group,
                    () => OnPaletteHost(host, () => host.OpenMessageHit(hit)), (string?)hit["snippet"],
                    UpdatedAt: (long?)host.ThreadMeta(id)?["updated_at"], Host: host));
            }
            if (page.HasMore) matching.Add(new(L("palette.more_messages"), "plus", group, page.More,
                Host: host, KeepOpen: true));
        }
        return matching;
    }
}
