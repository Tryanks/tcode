using System.Text.Json.Nodes;
using Fuju;
using Fuju.Accessibility;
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
    private readonly Dictionary<string, bool> settledOpen = [];
    private HashSet<string> hiddenFromThreads = [];
    private Dictionary<string, string[]> sharedProjects = [];
    private (string Id, string Name)[]? shareTargets;
    private bool canMoveProjects;

    private void UpdateSharedProjects()
    {
        var spaces = Entries(Hosting?["spaces"]).ToArray();
        var targets = Hosting == null ? null : spaces.Select(space => (Field(space, "id"), Field(space, "name"))).ToArray();
        var movable = Entries(Hosting?["group"]?["machines"]).Any(m => (bool?)m["this_machine"] != true);
        var sharing = spaces.SelectMany(space => Entries(space["project_ids"])
            .Select(id => (Id: id.ToString(), Name: Field(space, "name"), Hidden: Flag(space, "hidden_from_threads")))).ToArray();
        var hidden = sharing.Where(item => item.Hidden).Select(item => item.Id).ToHashSet(StringComparer.Ordinal);
        var names = sharing.GroupBy(item => item.Id).ToDictionary(g => g.Key, g => g.Select(item => item.Name).ToArray());
        bool visibilityChanged = !hiddenFromThreads.SetEquals(hidden);
        bool targetsChanged = shareTargets == null ? targets != null : targets == null || !shareTargets.SequenceEqual(targets);
        if (!visibilityChanged && !targetsChanged && movable == canMoveProjects && sharedProjects.Count == names.Count &&
            names.All(item => sharedProjects.TryGetValue(item.Key, out var old) && item.Value.SequenceEqual(old))) return;
        shareTargets = targets;
        canMoveProjects = movable;
        sharedProjects = names;
        hiddenFromThreads = hidden;
        ProjectSectionsRevision++;
        if (!visibilityChanged) return;
        sidebarSettledPages.Remove("*");
        if (settledOpen.GetValueOrDefault("*")) _ = FetchSidebarSettled(null);
        IndexRevision++;
        if (Page == "settled" && settledProject == null) _ = LoadSettledRows(false);
    }

    private bool InThreadList(JsonNode row, string? project) => project != null
        ? (string?)row["project_id"] == project
        : row["project_id"] is not { } id || !hiddenFromThreads.Contains(id.ToString());

    private Fuju.Scope? sidebarScope;
    private SynchronizationContext? sidebarDispatcher;

    private void BindSidebarPreferences()
    {
        sidebarScope = Fuju.Scope.Current;
        sidebarDispatcher = SynchronizationContext.Current;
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

    private bool FloatingSidebar => !DesignWindow.MobileLayout && groupSidebar?.Invoke() != true &&
        window.Size.Width < sidebarWidth.Value + SplitPaneWidth;

    private bool SidebarHidden => FloatingSidebar ? MainPage != "threads" : SidebarCollapsed;

    private void ToggleSidebar()
    {
        if (FloatingSidebar) SetSidebarOpen(SidebarHidden);
        else DevicePreferences.Save(JsonValue.Create(!SidebarCollapsed), "sidebar_collapsed");
    }

    private void SetSidebarOpen(bool open)
    {
        Page = open ? "threads" : "chat";
        if (!open) (ActivePane.View ?? this).FocusUncoveredConversation();
    }

    private Node OverlaySidebar(Node chat)
    {
        Node Picker()
        {
            var pane = Sidebar().Focusable().TabStop(false).FocusScope(contain: true).Grow();
            window.Post(() => { if (pane.IsMounted && Page == "threads") pane.Focus(); });
            return pane;
        }

        return FluentUI.SplitView(() => MainPage == "threads", SetSidebarOpen,
            Show(() => MainPage == "threads", Picker).Grow(), chat,
            openPaneLength: Math.Min(sidebarWidth.Value, 320), dimContentInOverlay: true).Grow();
    }

    private sealed record SidebarEntry(string Key, string? ThreadId, string Title, bool Expanded = false);
    private IEnumerable<SidebarEntry> SidebarEntries() => SidebarEntries(false);

    private IEnumerable<SidebarEntry> SidebarEntries(bool sectioned)
    {
        _ = ProjectSectionsRevision;
        string selectedId = ActivePane.View?.SessionId ?? ActivePane.Thread.SessionId;
        var sessions = FilteredSessions().ToList();
        var entries = new List<SidebarEntry>();
        void AppendRows(string? project, IEnumerable<JsonNode> rows)
        {
            var known = rows.ToArray();
            entries.AddRange(known.Where(t => !IsRowSettled(t)).Select(t => new SidebarEntry("thread/" + t["id"], (string?)t["id"], "")));
            var settled = known.Where(t => IsRowSettled(t)).Concat(SidebarSettled(project, selectedId))
                .DistinctBy(t => (string?)t["id"]).Where(t => ((string?)t["title"] ?? "").Contains(Search.Trim(), StringComparison.CurrentCultureIgnoreCase))
                .OrderByDescending(t => (long?)(t["settled_at"] ?? t["updated_at"]) ?? 0)
                .ThenBy(t => (string?)t["id"], StringComparer.Ordinal).ToList();
            int count = Math.Max(SidebarSettledCount(project), settled.Count);
            if (count == 0) return;
            string key = "settled/" + (project ?? "*");
            bool open = settledOpen.GetValueOrDefault(project ?? "*", settled.Any(t => (string?)t["id"] == selectedId));
            entries.Add(new(key, null, count.ToString(), open));
            if (!open && Search.Trim().Length == 0)
            {
                if (settled.FirstOrDefault(t => (string?)t["id"] == selectedId) is { } selected)
                    entries.Add(new("thread/" + selected["id"], (string?)selected["id"], ""));
                return;
            }
            entries.AddRange(settled.Select(t => new SidebarEntry("thread/" + t["id"], (string?)t["id"], "")));
            if (count > settled.Count)
                entries.Add(new("more/" + (project ?? "*"), null, Math.Min(MoreSettledRows, count - settled.Count).ToString()));
        }
        if (!GroupedSidebar)
        {
            var project = OptionalValue(ProjectFilter);
            AppendRows(project, sessions.Where(row => InThreadList(row, project)));
            if (entries.Count == 0 && sessions.Count != 0 && project == null && Search.Trim().Length == 0)
                entries.Add(new("hidden", null, L("sidebar.shared_threads_hidden")));
            return entries;
        }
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
            bool showHeading = !Design.Compact || sectioned || projects.Count > 1 ||
                (bool?)replica.Projects.GetValueOrDefault(id)?["quick_chat"] == true;
            if (showHeading) entries.Add(new("project/" + id, null, title));
            if (showHeading && Search.Trim().Length == 0 && ProjectFolded(id)) continue;
            AppendRows(id, groups[id]);
        }
        return entries;
    }

    private static bool InThreadRoster(JsonNode row) => row["archived_at"] == null && row["parent_session_id"] == null &&
        row["native_subagent"] == null && (string?)row["draft_text"] != "";

    private static bool IsRowSettled(JsonNode row) => (string?)row["settled_override"] switch
    {
        "settled" => true,
        null => row["settled_at"] != null,
        _ => false
    };

    private async Task ResolveSelectedThread(string id)
    {
        var owner = paneOwner ?? this;
        int access = owner.threadAccessRevision;
        var current = owner.connection;
        var family = await Query("thread_family", SessionFields(id)).ConfigureAwait(false);
        var row = Entries(family?["content"]?["sessions"]).FirstOrDefault(m => (string?)m["id"] == id);
        if (row == null || current == null) return;
        owner.window.Post(() =>
        {
            if (!owner.Current(current) || owner.threadAccessRevision != access || SessionId != id) return;
            owner.browsedThreads[id] = row;
            owner.IndexRevision++;
            Refresh();
        });
    }

    private bool ProjectFolded(string id) => localProjectFolds.TryGetValue(id, out var folded) ? folded :
        Replica.Items(Settings?["collapsed_projects"]).Any(key => key.ToString() == id);

    private Node SidebarItem(SidebarEntry entry, Action? activate = null)
    {
        if (entry.ThreadId is { } id) return ThreadRow(id, activate);
        if (entry.Key == "hidden") return SettingsDetailText(entry.Title).Padding(12);
        return Dynamic(() =>
        {
            if (!entry.Key.StartsWith("project/", StringComparison.Ordinal)) _ = IndexRevision;
            _ = ProjectSectionsRevision;
            return SidebarHeading(entry, activate);
        });
    }

    private Node SidebarHeading(SidebarEntry entry, Action? activate)
    {
        if (!entry.Key.StartsWith("project/", StringComparison.Ordinal))
        {
            var projectKey = entry.Key[(entry.Key.IndexOf('/') + 1)..];
            string? scope = projectKey == "*" ? null : projectKey;
            if (entry.Key.StartsWith("more/", StringComparison.Ordinal))
                return SubtleButton(L("sidebar.show_more_settled").Replace("%{count}", entry.Title),
                    () => _ = FetchSidebarSettled(scope, more: true)).TestId("more-settled-" + projectKey);
            bool isOpen = entry.Expanded;
            void ToggleSettled()
            {
                settledOpen[projectKey] = !isOpen;
                ProjectSectionsRevision++;
                if (!isOpen) _ = FetchSidebarSettled(scope);
            }
            return Row(Design.Icon(isOpen ? "chevron-down" : "chevron-right", 12).Foreground(Design.Muted),
                    Text(L("sidebar.settled")).FontSize(12).Foreground(Design.Muted),
                    Text(entry.Title).FontSize(12).Foreground(Design.Muted))
                .Gap(8).Padding(Design.Compact ? 16 : 8, 0).Height(Design.Compact ? 36 : 28).AlignItems(Align.Center)
                .CornerRadius(6).Hover(s => s.Background(Design.Hover)).Clickable(ToggleSettled)
                .Role(SemanticRole.Button).AccessibleName(L("sidebar.settled") + " " + entry.Title);
        }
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
        var folded = ProjectFolded(id) && Search.Trim().Length == 0;
        var project = replica.Projects.GetValueOrDefault(id);
        var caption = (bool?)project?["quick_chat"] == true ? L("sidebar.quick_chats") : (string?)project?["name"] ?? entry.Title;
        var title = L("sidebar.project").Replace("%{name}", caption);
        var line = Row(Design.Icon(folded ? "chevron-right" : "chevron-down", 12).Foreground(Design.Muted),
                ProjectArtwork(project, 16),
                Text(caption).FontSize(14).FontWeight(500).MaxLines(1).MinWidth(0).Grow())
            .AlignItems(Align.Center).Gap(Design.Compact ? 5 : 6).Padding(Design.Compact ? 8 : 10, 0, 0, 0).Height(Design.Compact ? 44 : 32)
            .Hover(v => v.Background(Design.Hover)).CornerRadius(7).Grow()
            .Role(SemanticRole.Button).Clickable(Toggle).AccessibleName(title).ToolTip(title);
        if (project != null && (bool?)project["quick_chat"] != true)
        {
            if (sharedProjects.TryGetValue(id, out var spaces))
            {
                string badge = L("spaces.share.badge").Replace("%{names}", string.Join(", ", spaces));
                line.AccessibleDescription(badge);
                line.Add(Design.Icon("users", 14).Foreground(Design.Muted).AccessibleName(badge)
                    .TestId("project-shared-" + id).ToolTip(badge));
            }
            var actions = ProjectActions(project);
            if (actions.Length > 0) line.ContextMenu(actions);
        }
        var add = Design.IconButton("plus", L("sidebar.create_thread"), () =>
        {
            activate?.Invoke();
            _ = StartProjectThread(id);
        }, 14, Design.Compact ? 40 : 24).TestId("new-in-project-" + id)
            .Visible(() => { _ = Revision; return !ViewOnly; });
        if (!Design.Compact) add.Opacity(0).Hover(s => s.Opacity(1).Background(Design.Hover)).FocusVisible(s => s.Opacity(1));
        return Row(line, add).AlignItems(Align.Center);
    }

    private Node SidebarHeader()
    {
        _ = ProjectSectionsRevision;
        var entries = new List<MenuEntry> { MenuFlyoutItem(L("sidebar.all_projects"), () => ProjectFilter = "") };
        foreach (var project in Projects)
        {
            string id = (string)project["id"]!;
            entries.Add(MenuFlyoutItem((string?)project["name"] ?? id, () => ProjectFilter = id));
        }
        var layout = L(GroupedSidebar ? "sidebar.layout_flat" : "sidebar.layout_grouped");
        void ToggleLayout() => DevicePreferences.Save(JsonValue.Create(GroupedSidebar ? "flat" : "grouped"), "sidebar_layout");
        if (!Design.Compact) entries.Add(MenuFlyoutItem(layout, ToggleLayout));
        entries.Add(MenuFlyoutItem(L("sidebar.settled"), () => RunInConversation(() => OpenSettledBrowser(OptionalValue(ProjectFilter)))));
        bool canAdd = !ViewOnly && (string?)Scope?["type"] == "full";
        var mode = L((string?)Settings?["project_sort"] == "name_asc" ? "sidebar.sort_name" : "sidebar.sort_recent");
        var sort = L("sidebar.sort").Replace("%{mode}", mode);
        void Sort() => Command("cycle_project_sort");
        void AddFolder() => _ = AddProject();
        string section = L(GroupedSidebar ? "sidebar.by_project" : "sidebar.recent");
        var controls = new List<Node>();
        if (Design.Compact)
        {
            if (canAdd)
            {
                entries.Add(MenuFlyoutItem(sort, Sort));
                controls.Add(Design.IconButton("folder-plus", L("sidebar.add_project"), AddFolder, 16, 44));
            }
            controls.Add(Design.IconButton("folder", L("sidebar.filter_project"), () => { }, 16, 44)
                .TestId("project-filter").MenuFlyout(entries.ToArray()));
            controls.Add(Design.IconButton("layout-dashboard", layout, ToggleLayout, 16, 44));
            return SidebarChrome.Section(section, controls.ToArray());
        }
        entries.Add(MenuFlyoutItem(L("sidebar.collapse"), ToggleSidebar));
        if (canAdd) entries.Add(MenuFlyoutItem(L("sidebar.add_project"), AddFolder));
        if (GroupedSidebar)
            controls.Add(Design.IconButton("chevrons-up-down", sort, Sort, 12, 20).Enabled(canAdd).ContextMenu(entries.ToArray()));
        else
            controls.Add(Design.IconButton("folder", L("sidebar.filter_project"), () => { }, 14, 24)
                .TestId("project-filter").MenuFlyout(entries.ToArray()));
        controls.Add(Design.IconButton("layout-dashboard", layout, ToggleLayout, 14, 24));
        controls.Add(Design.IconButton("plus", L("sidebar.quick_chat"), () => _ = StartProjectThread(""), 12, 20)
            .Enabled(!ViewOnly).TestId("new-thread"));
        if (canAdd) controls.Add(Design.IconButton("folder-plus", L("sidebar.add_project"), AddFolder, 12, 20));
        return SidebarChrome.Section(section, controls.ToArray());
    }

    internal Func<Node>? CompactGroupSidebar { get; init; }

    private Node Sidebar() => Design.Compact && CompactGroupSidebar != null
        ? Show(() => groupSidebar?.Invoke() == true, CompactGroupSidebar, PersonalSidebar).Grow()
        : PersonalSidebar();

    private readonly Dictionary<bool, (string Key, float Inset)> sidebarPositions = [];

    private Node SidebarList()
    {
        bool grouped = GroupedSidebar;
        var list = List(SidebarEntries, entry => entry.Key, entry => SidebarItem(entry).TestId("row/" + entry.Key));
        float restore = 0;
        if (sidebarPositions.TryGetValue(grouped, out var position) && list.IndexOf(position.Key) is >= 0 and var index)
        {
            list.ScrollToIndex(index);
            restore = position.Inset;
        }
        Effect.Start(() =>
        {
            int first = list.FirstVisibleIndex;
            float offset = list.ScrollOffset.Y;
            if ((uint)first >= list.Count || list.ViewportSize.Height == 0) return;
            if (restore > 0)
            {
                list.ScrollBy(0, restore);
                restore = 0;
                return;
            }
            string key = list[first].Key;
            foreach (var item in list.Children)
                if (item.TestIdentifier == "row/" + key)
                {
                    if (offset <= 0) sidebarPositions.Remove(grouped);
                    else sidebarPositions[grouped] = (key, -item.Bounds.Y);
                    break;
                }
        });
        return list.TestId("sidebar-threads").Grow();
    }

    private Node PersonalSidebar()
    {
        var content = Column().AlignItems(Align.Stretch);
        if (Design.Compact)
            content.Add(SidebarChrome.PhoneTitle(L("mobile.threads"),
                Design.IconButton("monitor", L("hosts.title"), showMachines, 16, 44),
                Design.IconButton("plus", L("mobile.new_thread"), () => _ = NewThread(), 16, 44)
                    .TestId("new-thread").Visible(() => { _ = Revision; return !ViewOnly; }),
                Design.IconButton("settings", L("settings.title"), () => Page = "settings", 16, 44)));
        else content.Add(SidebarChrome.TitleBar(L("app.name")));
        content.Add(SidebarChrome.Search(L(Design.Compact ? "mobile.search_threads" : "sidebar.search"), () => Search, value => { Search = value; MessageHits = null; },
            OpenPalette, L("palette.threads")));
        if (!Design.Compact) content.Add(Dynamic(() =>
        {
            _ = Revision;
            return SidebarChrome.Machine(L("hosts.title"), HostLabel?.Invoke() ??
                (IsLocalHost ? L("hosts.this_computer") : (string?)Hosting?["name"] ?? L("hosts.title")), showMachines, Online,
                HostId.Length > 0 ? MachineStatus : null);
        }));
        content.Add(Dynamic(SidebarHeader));
        content.Add(Column(
            Show(() => Search.Trim().Length > 0, () => Button(L("palette.messages"), SearchMessages)),
            Show(() => MessageHits?["hits"] is JsonArray { Count: > 0 }, () =>
                ScrollView(Dynamic(() => Column(Replica.Items(MessageHits?["hits"]).Select(hit =>
                    (Node)SubtleButton((string?)hit["snippet"] ?? "", () => OpenMessageHit(hit))).ToArray()))).Height(140)),
            Column(Dynamic(SidebarList).Grow())
                .Padding(Design.Compact ? 0 : 8, 0, Design.Compact ? 0 : 8, 0).Grow(),
            Show(() => !Design.Compact, () => SidebarChrome.Footer(L("settings.title"), () => Page = "settings"))).Grow().AlignItems(Align.Stretch));
        if (Design.Compact) content.Background(DesignWindow.CompactPageSurface);
        return content;
    }

    internal bool WaitingForGroupIndex
    {
        get
        {
            _ = IndexRevision;
            return HostId.Length > 0 && Scope == null && (Error.Length == 0 || Error == L("remote.state.reconnecting"));
        }
    }

    internal Func<string>? HostLabel { get; init; }

    private readonly record struct ListedThread(Workspace Host, JsonNode Meta)
    {
        internal string Id => (string)Meta["id"]!;
        internal string? PinOrder => (string?)Meta["pin_order"];
        internal bool Pinned => Meta["pinned_at"] != null && !IsRowSettled(Meta);
        internal bool Matches(ListedThread other) => Host == other.Host && Id == other.Id;
    }

    private IEnumerable<JsonNode> OrderActiveThreads(IEnumerable<JsonNode> rows) =>
        OrderThreads(rows.Select(row => new ListedThread(this, row))).Select(entry => entry.Meta);

    internal static IEnumerable<(string Host, string Id)> OrderedGroupThreads(IEnumerable<Workspace> hosts, string query) =>
        OrderThreads(hosts.SelectMany(host => host.GroupThreads(query).Select(row => new ListedThread(host, row))))
            .Select(entry => (entry.Host.HostId, entry.Id)).ToArray();

    private static IEnumerable<ListedThread> OrderThreads(IEnumerable<ListedThread> rows)
    {
        static long Milliseconds(JsonNode? timestamp) => Math.Min((long?)timestamp ?? 0, long.MaxValue / 1000) * 1000;
        var ranked = rows.Select(entry =>
        {
            var (host, row) = entry;
            bool settled = IsRowSettled(row);
            bool pinned = entry.Pinned;
            string? pin = pinned ? entry.PinOrder : null;
            var state = host.Common.Activity?[entry.Id];
            bool unread = host.ViewOnly || (string?)host.Scope?["type"] == "space"
                ? !settled && row["draft_text"] == null && (long?)row["updated_at"] > host.LastRead(entry.Id)
                : (bool?)state?["unread"] == true;
            int attention = pinned || settled ? 0 :
                (bool?)state?["waiting_for_approval"] == true || (bool?)state?["waiting_for_input"] == true ? 0 :
                (bool?)state?["working"] == true ? 2 : unread ? 1 : 3;
            long timestamp = settled ? Milliseconds(row["settled_at"] ?? row["updated_at"]) :
                pinned ? Milliseconds(row["created_at"]) : Math.Max(Milliseconds(row["unsettled_at"]),
                    (long?)state?["last_activity_at"] ?? Milliseconds(row["updated_at"]));
            return (entry, section: settled ? 2 : pinned ? 0 : 1, pin, attention, timestamp);
        });
        return ranked.OrderBy(key => key.section).ThenBy(key => key.pin == null)
            .ThenBy(key => key.pin, StringComparer.Ordinal).ThenBy(key => key.attention)
            .ThenByDescending(key => key.timestamp).ThenBy(key => key.entry.Host.HostId, StringComparer.Ordinal)
            .ThenBy(key => key.entry.Id, StringComparer.Ordinal).Select(key => key.entry);
    }

    private IEnumerable<JsonNode> FilteredSessions()
    {
        _ = IndexRevision;
        var filter = Search.Trim();
        return OrderActiveThreads(replica.Sessions.Values.Where(s => InThreadRoster(s) &&
            (ProjectFilter.Length == 0 || (string?)s["project_id"] == ProjectFilter) &&
            ((string?)s["title"] ?? "").Contains(filter, StringComparison.CurrentCultureIgnoreCase))).ToArray();
    }

    private readonly Dictionary<string, long> readThrough = [];
    private static readonly WindowExtensionSlot<WindowFocus> FocusSlot = new();
    private WindowFocus? focus;
    private long LastRead(string id)
    {
        if (readThrough.TryGetValue(id, out long last)) return last;
        string scope = (string?)Scope?["content"]?["space_id"] ?? "full";
        return readThrough[id] = (long?)Navigation("read_receipts", NavigationHost, scope, id) ?? 0;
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
            SaveNavigation(JsonValue.Create(through), "read_receipts", NavigationHost, scope, id);
            owner.IndexRevision++;
        }
    }

    private sealed record ThreadAction(string Label, Action? Execute = null, bool Enabled = true, bool? Checked = null, bool Danger = false, string? Key = null)
    {
        internal MenuEntry MenuEntry() => MenuFlyoutItem(Label, Execute!);
    }

    private Node ThreadRow(string id, Action? activate, string? sourceHost = null)
    {
        if (ThreadMeta(id) is not { } initial) return Spacer();
        JsonNode CurrentMeta()
        {
            _ = IndexRevision;
            return ThreadMeta(id) ?? initial;
        }
        string Title(JsonNode meta) => (string?)meta["title"] ?? L("chat.new_thread");
        string CurrentTitle() => Title(CurrentMeta());
        bool IsEditing() => RenamingThread?.Id == id;

        var row = Column().AlignItems(Align.Stretch).Clickable(() => { activate?.Invoke(); SelectSession(id); })
            .TestId("thread-" + id).Role(SemanticRole.Button)
            .Semantics(s => s.Selected(IsActiveThread(id)))
            .AccessibleName(() => L("sidebar.thread").Replace("%{title}", CurrentTitle()));
        string description = "";
        void Describe(string value)
        {
            description = value;
            row.AccessibleDescription(value);
        }
        row.Add(Dynamic(() =>
        {
            var meta = CurrentMeta();
            return ThreadSurface(id, Title(meta), meta, sourceHost, describe: Describe);
        }));
        if (!Design.Compact)
        {
            row.ToolTip(() => Text(() => description.Length == 0 ? CurrentTitle() : CurrentTitle() + "\n" + description).Wrap());
            DesktopThreadDrag(row, id);
        }
        bool Open(Point? position, bool pointer = false)
        {
            var bounds = row.BoundsInWindow;
            var point = position ?? new Point(row.IsRightToLeft && !Design.Compact ? bounds.Right : bounds.X, bounds.Bottom);
            List<ThreadAction> Choices()
            {
                var meta = CurrentMeta();
                return ThreadContextActions(id, meta, Title(meta));
            }
            return OpenThreadMenu(row, point, CurrentTitle(), Choices, pointer);
        }
        row.OnContextRequested(e => e.Handled = Open(e.Position, e.Source == Fuju.Input.ContextRequestSource.Pointer))
            .Semantics(new ThreadMenuSemantics(() => Open(null)));
        var display = Column(Design.Compact ? SwipeThread(row, id) : row).AlignItems(Align.Stretch)
            .Padding(() => new Insets(0, 0, 0, GroupedSidebar && sourceHost == null || Design.Compact ? 0 : 6))
            .Visible(() => !IsEditing());
        var editor = Show(IsEditing, () =>
        {
            var editing = RenamingThread!;
            return Reactive.Untracked(() => ThreadSurface(id, editing.Value, CurrentMeta(), sourceHost, SidebarRenameInput(editing)));
        });
        return Column(display, editor).AlignItems(Align.Stretch);
    }

    private Task NewThread() => StartProjectThread(ProjectFilter);

    private async Task<JsonNode?> StartDraft(string? project = null, string? root = null)
    {
        var owner = paneOwner ?? this;
        var host = owner.HostId;
        owner.FlushDrafts();
        var command = project == null ? owner.SendCommand("start_scratch_draft") :
            owner.SendCommand("start_draft", new() { ["project_id"] = project, ["cwd"] = root });
        var result = await command.ConfigureAwait(false);
        if ((string?)result?["type"] == "session_id" && (string?)result["content"] is { } id)
            owner.window.Post(() =>
            {
                if (owner.IsMounted && owner.HostId == host) owner.messageDrafts.TryAdd((host, id), new(""));
            });
        return result;
    }

    private Task StartProjectThread(string projectId)
    {
        if (projectId.Length != 0 && replica.Projects.TryGetValue(projectId, out var project))
            return SelectResult(StartDraft(projectId, (string?)project["root"]));
        if ((string?)Scope?["type"] == "space" && Projects.FirstOrDefault() is { } shared)
            return SelectResult(StartDraft((string?)shared["id"], (string?)shared["root"]));
        return SelectResult(StartDraft());
    }

    private async Task SearchMessages()
    {
        var query = Search.Trim();
        var access = threadAccessRevision;
        var result = await Query("search_session_content", new() { ["query"] = query, ["limit"] = 40 });
        if (access == threadAccessRevision && Search.Trim() == query) MessageHits = result?["content"];
    }
}
