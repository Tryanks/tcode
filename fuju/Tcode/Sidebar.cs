using System.Text.Json.Nodes;
using Fuju;
using Fuju.Fluent;
using Fuju.Theming;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    [State] private partial string ProjectFilter { get; set; } = "";
    [State] private partial JsonNode? MessageHits { get; set; }
    [State] private partial bool GroupedSidebar { get; set; }
    [State] private partial bool SidebarCollapsed { get; set; }
    [State] private partial int ProjectSectionsRevision { get; set; }
    private readonly Dictionary<string, bool> localProjectFolds = [];

    private void BindSidebarPreferences()
    {
        void Update()
        {
            GroupedSidebar = (string?)DevicePreferences.Read("sidebar_layout") == "grouped";
            SidebarCollapsed = (bool?)DevicePreferences.Read("sidebar_collapsed") == true;
        }
        Update();
        void PreferencesChanged() => window.Post(() =>
        {
            if (!Unmounted.IsCancellationRequested) Update();
        });
        DevicePreferences.Changed += PreferencesChanged;
        Unmounted.Register(() => DevicePreferences.Changed -= PreferencesChanged);
    }

    private void ToggleSidebar() => DevicePreferences.Save(JsonValue.Create(!SidebarCollapsed), "sidebar_collapsed");

    private sealed record SidebarEntry(string Key, JsonNode? Thread, string Title);
    private IEnumerable<SidebarEntry> SidebarEntries()
    {
        _ = ProjectSectionsRevision;
        var sessions = FilteredSessions().ToList();
        if (!GroupedSidebar)
            return sessions.Select(t => new SidebarEntry("thread/" + t["id"], t, "")).ToList();
        var entries = new List<SidebarEntry>();
        var projects = replica.Projects.Values.Where(p => ProjectFilter.Length == 0 || (string?)p["id"] == ProjectFilter)
            .ToDictionary(p => p["id"]!.ToString(), p => (bool?)p["quick_chat"] == true ? L("sidebar.quick_chats") : (string?)p["name"] ?? "");
        var groups = sessions.ToLookup(t => (string?)t["project_id"] ?? "");
        if (groups[""].Any()) projects[""] = L("sidebar.quick_chats");
        foreach (var g in groups)
            if (!projects.ContainsKey(g.Key)) projects[g.Key] = g.Key;
        var sorted = (string?)Settings?["project_sort"] == "name_asc"
            ? projects.OrderBy(p => p.Value, StringComparer.CurrentCultureIgnoreCase)
            : projects.OrderByDescending(p => groups[p.Key].Select(t => (long?)t["updated_at"] ?? 0).DefaultIfEmpty().Max())
                .ThenBy(p => p.Value, StringComparer.CurrentCultureIgnoreCase);
        foreach (var (id, title) in sorted)
        {
            if (!groups[id].Any() && Search.Trim().Length > 0) continue;
            entries.Add(new("project/" + id, null, title));
            if (Search.Trim().Length == 0 && ProjectFolded(id)) continue;
            entries.AddRange(groups[id].Select(t => new SidebarEntry("thread/" + t["id"], t, "")));
        }
        return entries;
    }

    private bool ProjectFolded(string id) => localProjectFolds.TryGetValue(id, out var folded) ? folded :
        Replica.Items(Settings?["collapsed_projects"]).Any(key => key.ToString() == id);

    private Node SidebarItem(SidebarEntry entry, Action? activate = null)
    {
        if (entry.Thread is { } meta) return ThreadRow(meta, activate);
        string id = entry.Key["project/".Length..];
        void Toggle()
        {
            if (id.Length > 0 && !ViewOnly && (string?)Scope?["type"] == "full")
                Command("toggle_project_collapsed", new() { ["project_id"] = id });
            else
            {
                localProjectFolds[id] = !ProjectFolded(id);
                ProjectSectionsRevision++;
            }
        }
        var header = SubtleButton(entry.Title, Toggle).AccessibleName(L("sidebar.project").Replace("%{name}", entry.Title)).Grow();
        return Row(header, SubtleButton("+", () =>
        {
            activate?.Invoke();
            ProjectFilter = id;
            _ = NewThread();
        }).AccessibleName(L("sidebar.create_thread")).TestId("new-in-project-" + id)
                .Visible(() => { _ = Revision; return !ViewOnly; })).Gap(4);
    }

    private Node Sidebar() => Column(
        Row(Text(L("palette.threads")).FontSize(22).Grow(), SubtleButton(L("hosts.title"), showMachines)),
        TextField(() => Search, v => { Search = v; MessageHits = null; }).Placeholder(L("sidebar.search"))
            .AccessibleName(L("sidebar.search")).TestId("thread-search"),
        Dynamic(() =>
        {
            _ = IndexRevision;
            var options = new List<MenuEntry>
            {
                MenuFlyoutItem(L("sidebar.all_projects"), () => ProjectFilter = "")
            };
            foreach (var p in Projects)
            {
                var id = p["id"]!.ToString();
                options.Add(MenuFlyoutItem(p["name"]!.ToString(), () => ProjectFilter = id));
            }
            options.Add(MenuFlyoutItem(L(GroupedSidebar ? "sidebar.layout_flat" : "sidebar.layout_grouped"), () =>
                DevicePreferences.Save(JsonValue.Create(GroupedSidebar ? "flat" : "grouped"), "sidebar_layout")));
            if (window.Size.Width >= 900)
                options.Add(MenuFlyoutItem(L("sidebar.collapse"), ToggleSidebar));
            if (!ViewOnly && (string?)Scope?["type"] == "full")
                options.Add(MenuFlyoutItem(L("sidebar.add_project"), () => _ = AddProject()));
            return Row(Button(ProjectFilter.Length > 0 && replica.Projects.TryGetValue(ProjectFilter, out var p2)
                ? p2["name"]!.ToString() : L("sidebar.all_projects")).MenuFlyout(options.ToArray()).TestId("project-filter").Grow(),
                SubtleButton("+", NewThread).AccessibleName(L("sidebar.create_thread"))
                    .Enabled(() => { _ = Revision; return !ViewOnly; }).TestId("new-thread")).Gap(6);
        }),
        Show(() => Search.Trim().Length > 0, () => Button(L("palette.messages"), SearchMessages)),
        Show(() => MessageHits?["hits"] is JsonArray { Count: > 0 }, () =>
            ScrollView(Dynamic(() => Column(Replica.Items(MessageHits?["hits"]).Select(hit =>
                (Node)SubtleButton((string?)hit["snippet"] ?? "", () => OpenMessageHit(hit))).ToArray()))).Height(140)),
        List(SidebarEntries, row => row.Key, row => SidebarItem(row)).Grow(),
        SettledThreadsButton(),
        Row(SubtleButton(L("settings.title"), () => Page = "settings"),
            SubtleButton(L("palette.actions"), () => Page = "palette"))
    ).Gap(8).Padding(12).AlignItems(Align.Stretch);

    private IEnumerable<JsonNode> FilteredSessions()
    {
        _ = IndexRevision;
        var filter = Search.Trim();
        return replica.Sessions.Values.Where(s => s["archived_at"] == null &&
            (ProjectFilter.Length == 0 || (string?)s["project_id"] == ProjectFilter) &&
            ((string?)s["title"] ?? "").Contains(filter, StringComparison.CurrentCultureIgnoreCase))
            .OrderByDescending(s => s["pinned_at"] != null)
            .ThenBy(s => (string?)s["pin_order"], StringComparer.Ordinal)
            .ThenByDescending(s => (long?)s["updated_at"] ?? 0)
            .ThenBy(s => (string?)s["id"], StringComparer.Ordinal).ToArray();
    }

    private readonly Dictionary<string, long> readThrough = [];
    private static readonly WindowExtensionSlot<WindowFocus> FocusSlot = new();
    private WindowFocus? focus;
    private sealed class WindowFocus(bool initiallyFocused) : WindowExtension
    {
        internal Signal<bool> Focused { get; } = new(initiallyFocused);
        public override void OnFocusChanged(bool focused) => Focused.Value = focused;
    }

    private long LastRead(string id)
    {
        if (readThrough.TryGetValue(id, out long last)) return last;
        string scope = (string?)Scope?["content"]?["space_id"] ?? "full";
        return readThrough[id] = (long?)DevicePreferences.Read("navigation", "read_receipts", HostId.Length == 0 ? "local" : HostId, scope, id) ?? 0;
    }

    private void AcknowledgeVisibleThread()
    {
        var owner = paneOwner ?? this;
        _ = Revision;
        _ = owner.IndexRevision;
        if (!owner.Online || !owner.HostIsVisible || !window.IsVisible ||
            window.State == WindowState.Minimized || !(focus?.Focused.Value ?? window.IsFocused) || !replica.HasHistorySnapshot ||
            owner.Page is "settings" or "palette" || Page == "tools" ||
            (owner.Page == "threads" && window.Size.Width < 900)) return;
        var pane = paneSlot ?? owner.PaneList.FirstOrDefault(p => p.Id == 0);
        if (pane == null || ((owner.PaneZoom || window.Size.Width < 900) && owner.ActivePaneId != pane.Id)) return;
        var id = SessionId;
        if (SessionMeta?["updated_at"]?.GetValue<long>() is not { } through || id.Length == 0) return;
        long visited = (long?)Settings?["last_visited"]?[id] ?? 0;
        if (Math.Max(ViewOnly || (string?)Scope?["type"] == "space" ? owner.LastRead(id) : owner.readThrough.GetValueOrDefault(id), visited) >= through) return;
        owner.readThrough[id] = through;
        if (!ViewOnly && (string?)Scope?["type"] == "full")
            Command("mark_session_read", new() { ["session_id"] = id, ["through"] = through });
        else
        {
            string scope = (string?)Scope?["content"]?["space_id"] ?? "full";
            DevicePreferences.Save(JsonValue.Create(through), "navigation", "read_receipts", HostId.Length == 0 ? "local" : HostId, scope, id);
            owner.IndexRevision++;
        }
    }

    private string ThreadActivity(string id, JsonNode meta)
    {
        var status = replica.Activity?[id];
        var flags = new List<string>();
        bool unread = ViewOnly || (string?)Scope?["type"] == "space"
            ? meta["settled_at"] == null && meta["draft_text"] == null &&
              (long?)meta["updated_at"] > LastRead(id)
            : (bool?)status?["unread"] == true;
        if (unread) flags.Add("●");
        if (meta["pinned_at"] != null) flags.Add(L("sidebar.pinned"));
        string? activity = (bool?)status?["waiting_for_approval"] == true ? "waiting_approval" :
            (bool?)status?["waiting_for_input"] == true ? "waiting_input" :
            (bool?)status?["failed"] == true ? "failed" :
            (bool?)status?["working"] == true ? "working" :
            meta["settled_at"] != null ? "settled" : null;
        if (activity != null) flags.Add(L("sidebar." + activity));
        return string.Join(" · ", flags);
    }

    private Node ThreadRow(JsonNode initial, Action? activate)
    {
        string id = initial["id"]!.ToString();
        return Dynamic(() =>
        {
            _ = IndexRevision;
            var meta = replica.Sessions.GetValueOrDefault(id) ?? initial;
            string title = (string?)meta["title"] ?? L("chat.new_thread");
            var marker = Spacer().Width(3).Height(18).Background(FluentColors.AccentFillColorDefault)
                .Visible(() => { _ = Revision; return HostIsVisible && ActivePane.Thread.SessionId == id; });
            var activity = ThreadActivity(id, meta);
            var label = Column(Text(title).Wrap()).AlignItems(Align.Stretch).Grow();
            if (activity.Length > 0) label.Add(Text(activity).FontSize(11).Wrap());
            var row = Row(marker, label).Gap(5).Padding(8).Clickable(() => { activate?.Invoke(); SelectSession(id); }).TestId("thread-" + id);
            var actions = new List<MenuEntry>
            {
                MenuFlyoutItem(L("panes.open_beside"), () => OpenBeside(id)),
                MenuFlyoutItem(L("sidebar.ctx_export_markdown"), () => _ = ExportThread(id, "markdown")),
                MenuFlyoutItem(L("sidebar.ctx_export_jsonl"), () => _ = ExportThread(id, "jsonl"))
            };
            if (!ViewOnly)
            {
                if ((string?)Scope?["type"] == "full")
                    actions.Add(MenuFlyoutItem(L("sidebar.ctx_mark_unread"), () => Command("mark_session_unread", SessionFields(id))));
                actions.Add(MenuFlyoutItem(L("sidebar.ctx_rename"), () => _ = EditValue(L("sidebar.ctx_rename"), title, value =>
                    Command("rename_session", new() { ["session_id"] = id, ["title"] = value }))));
                actions.Add(MenuFlyoutItem(L("sidebar.ctx_fork"), () => _ = SelectResult(SendCommand("fork_thread", new() { ["id"] = id }))));
                bool pinned = meta["pinned_at"] != null;
                actions.Add(MenuFlyoutItem(L(pinned ? "sidebar.unpin" : "sidebar.pin"),
                    () => Command(pinned ? "unpin_session" : "pin_session", SessionFields(id))));
                bool settled = meta["settled_at"] != null;
                actions.Add(MenuFlyoutItem(L(settled ? "sidebar.unsettle" : "sidebar.settle"),
                    () => Command(settled ? "unsettle_session" : "settle_session", SessionFields(id))));
            }
            actions.AddRange(ThreadManagementActions(id));
            return row.ContextMenu(actions.ToArray());
        });
    }

    private Task NewThread()
    {
        if (ProjectFilter.Length != 0 && replica.Projects.TryGetValue(ProjectFilter, out var project))
            return SelectResult(SendCommand("start_draft", new() { ["project_id"] = ProjectFilter, ["cwd"] = (string?)project["root"] }));
        if ((string?)Scope?["type"] == "space" && Projects.FirstOrDefault() is { } shared)
            return SelectResult(SendCommand("start_draft", new() { ["project_id"] = (string?)shared["id"], ["cwd"] = (string?)shared["root"] }));
        return SelectResult(SendCommand("start_scratch_draft"));
    }

    private async Task SearchMessages()
    {
        var query = Search.Trim();
        var access = threadAccessRevision;
        var result = await Query("search_session_content", new() { ["query"] = query, ["limit"] = 40 });
        if (access == threadAccessRevision && Search.Trim() == query) MessageHits = result?["content"];
    }
}
