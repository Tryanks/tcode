using System.Text.Json.Nodes;
using Fuju;
using Fuju.Theming;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace(string hostId, Action showMachines, Func<bool>? hostVisible = null, Func<bool>? groupSidebar = null) : Component
{
    private readonly Replica replica = new();
    private Locale locale = new();
    private string? language;
    private AppWindow window = null!;
    private bool initialSelectionStarted;
    private int navigationVersion;
    private bool openLatest = Environment.GetCommandLineArgs().Contains("--open-latest");
    private static readonly string[] ThreadTopics = ["session_status", "session_plan", "session_events", "git_status"];

    [State] public partial long Revision { get; set; }
    [State] public partial string Error { get; set; } = "";
    [State] private partial string CurrentPage { get; set; } = "threads";
    public string Page
    {
        get => CurrentPage;
        set
        {
            if (value == "settings" && MainPage != "settings") settingsOrigin = MainPage;
            CurrentPage = value;
        }
    }
    [State] public partial string Search { get; set; } = "";
    [State] private partial bool HostOnline { get; set; }
    public bool Online { get => paneOwner?.Online ?? HostOnline; set => HostOnline = value; }
    [State] public partial int IndexRevision { get; set; }
    [State] public partial int LanguageRevision { get; set; }
    private string HostId => hostId;
    private bool HostIsVisible => hostVisible?.Invoke() ?? true;
    private bool IsLocalHost => hostId.Length == 0 && !OperatingSystem.IsBrowser() && !OperatingSystem.IsAndroid() && !OperatingSystem.IsIOS();
    [State] private partial string SessionId { get; set; } = "";
    private Replica Common => paneOwner?.replica ?? replica;
    private JsonNode? SessionMeta => ThreadMeta(SessionId);
    private JsonNode? SessionStatus => replica.Status;
    private JsonNode? Scope => Common.Scope;
    private JsonNode? Hosting => Common.Hosting;
    private JsonNode? Providers => Common.Providers;
    private JsonNode? Settings => Common.Settings;
    private JsonNode? Plan => replica.Plan;
    private IReadOnlyList<JsonNode> Projects => Common.Projects.Values.ToArray();
    private bool ViewOnly => Common.Scope == null || Common.ViewOnly;
    private IReadOnlyList<JsonNode> Records => replica.Records;
    private long HistoryFrom => replica.HistoryFrom;
    private string L(string key) => locale.Get(key);
    private (string Id, long? Position)? requestedThread;
    internal bool IsMachine(string machine) => IsLocalHost && (string?)Hosting?["host_id"] == machine;
    internal void RequestThread(string id, long? position)
    {
        requestedThread = (id, position);
        openLatest = false;
        triedNavigation = true;
        if (Online && Scope != null) OpenRequestedThread();
    }
    private void OpenRequestedThread()
    {
        if (requestedThread is not { } request || Scope == null) return;
        string id = request.Id;
        if ((string?)Scope["type"] != "full" && !replica.Sessions.ContainsKey(id)) return;
        requestedThread = null;
        OpenAtEntry(id, request.Position is { } at ? "#" + at : null);
    }
    internal JsonNode? MachineGroup { get { _ = Revision; return Hosting?["group"]; } }
    internal bool ShowsGroupSidebar => MainPage != "settings" && (Design.Compact || !SidebarCollapsed);
    internal bool CanCreateGroupThread { get { _ = Revision; return Online && !ViewOnly && (string?)Scope?["type"] == "full"; } }
    internal void StartGroupThread() => _ = StartProjectThread("");
    internal IEnumerable<JsonNode> GroupThreads(string query)
    {
        _ = IndexRevision;
        if (!Online || (string?)Scope?["type"] != "full") return [];
        return replica.Sessions.Values.Where(s => InThreadRoster(s) &&
            ((string?)s["title"] ?? "").Contains(query.Trim(), StringComparison.CurrentCultureIgnoreCase));
    }
    internal Node GroupThreadRow(string id, string name, Action activate) => ThreadRow(id, activate, name);
    internal void AddGroupProject() => _ = AddProject();

    internal Node GroupSection(string name, Action activate, bool initiallyExpanded, Action<bool> saveExpanded)
    {
        var expanded = new Signal<bool>(initiallyExpanded);
        return Column(Dynamic(() =>
        {
            var title = L("sidebar.host").Replace("%{name}", name);
            var toggle = Row(Design.Icon(expanded.Value ? "chevron-down" : "chevron-right", 12).Foreground(Design.Muted),
                Spacer().Width(6).Height(6).CornerRadius(3).Background(Online ? Design.Positive : Design.Muted),
                Text(name).MaxLines(1).FontSize(13).FontWeight(600).Grow())
                .Gap(6).Padding(8, 0).AlignItems(Align.Center).Height(32).Grow()
                .Hover(s => s.Background(Design.Hover)).CornerRadius(7).AccessibleName(title)
                .Role(Fuju.Accessibility.SemanticRole.Button).Clickable(() =>
                {
                    expanded.Value = !expanded.Value;
                    saveExpanded(expanded.Value);
                });
            return Row(toggle, Design.IconButton("plus", L("sidebar.create_thread"), () => { activate(); _ = NewThread(); }, 14, 24)
                .Visible(() => CanCreateGroupThread)).AlignItems(Align.Center);
        }),
            Show(() => !Online && Error.Length > 0, () => Text(() => Error).FontSize(12).Foreground(Design.Muted).Padding(8).Wrap()),
            Show(() => { _ = IndexRevision; return expanded.Value && Online && (string?)Scope?["type"] == "full"; }, () =>
                Column(For(() => SidebarEntries(sectioned: true), row => row.Key, row => SidebarItem(row, activate))).AlignItems(Align.Stretch)))
            .AlignItems(Align.Stretch);
    }
    private void Refresh() => Revision++;
    private void OpenConversation()
    {
        if (paneOwner == null && ActivePane.Thread.SessionId.Length > 0) ShowPanePage("chat");
        else Page = SessionId.Length > 0 ? "chat" : "threads";
    }

    protected override Node Build()
    {
        window = AppWindow.Current;
        conversationScope = Fuju.Scope.CurrentScope;
        focus = WindowHost.Current?.GetOrCreateExtension(FocusSlot, host => new WindowFocus(host.IsFocused));
        Effect.Start(AcknowledgeVisibleThread);
        if (paneOwner != null) return BuildChildPane();
        BindSidebarPreferences();
        Unmounted.Register(() => { if (connection != null) _ = connection.DisposeAsync(); });
        ObserveDevicePreferences();
        _ = Connect();
        return WithShortcuts(Column(
            Show(() => MigrationState.Length > 0, MigrationView),
            Show(() => Error.Length > 0 && MigrationState.Length == 0 &&
                !(Design.Compact && MainPage == "threads" && groupSidebar?.Invoke() == true && !Online),
                () => Row(Text(() => Error).Wrap().Grow(),
                Button(L("hosts.local.retry"), Connect).Visible(() => !Online),
                SubtleButton("×", () => Error = "").AccessibleName(L("hosts.close"))).Gap(8).Padding(8)),
            Dynamic(() =>
            {
                _ = LanguageRevision;
                return Stack(Show(() => MainPage == "settings", SettingsView, WorkspaceShell),
                    Show(() => Page == "palette", PaletteView),
                    Show(() => WorkspaceNotice.Length > 0, () => Column(WorkspaceNotification())
                        .Padding(16).AlignSelf(Align.End, Align.Start))).AlignItems(Align.Stretch).Grow();
            }).Visible(() => MigrationState.Length == 0).Grow()
        ).AlignItems(Align.Stretch).Grow()).OnKeyDown(PaneShortcut);
    }

    private readonly Signal<float> sidebarWidth = new(Design.SidebarWidth);

    // The original sidebar divider overlays the first pixel of the chat surface.
    // Fuju reserves a pixel for the drag handle. Extend the pane under its handle.
    private sealed class SidebarNeighbor : Layout
    {
        internal SidebarNeighbor(Node pane) => AddChild(pane);

        protected override Size Arrange(LayoutChildren children, Constraints constraints)
        {
            var size = new Size(constraints.MaxWidth, constraints.MaxHeight);
            children[0].Measure(Constraints.Tight(new Size(size.Width + 1, size.Height)));
            children[0].Place(-1, 0);
            return size;
        }

        protected override void PaintContent(Fuju.Graphics.PaintContext context)
        {
            var box = new Rect(-1, 0, Bounds.Width + 1, Bounds.Height);
            var ink = Fuju.Color.Black.WithAlpha(.1f);
            context.DrawShadow(box, default, new Fuju.Graphics.BoxShadow(0, 1, 6, 0, ink));
            context.DrawShadow(box, default, new Fuju.Graphics.BoxShadow(0, 1, 4, -1, ink));
        }
    }

    private Node WorkspaceShell()
    {
        // SplitPanel identifies its end pane by node identity. A Show node flattens into its parent.
        Node Chat() => Column(Show(() => MainPage == "hosts" && MachinePicker != null,
            () => MachinePicker!(), () => Show(() => groupSidebar?.Invoke() == true && WaitingForGroupIndex,
                SidebarChrome.Loading, HostPanes).Grow()).Grow()).AlignItems(Align.Stretch).Background(DesignWindow.ChatCanvas).Grow();
        return Show(() => Design.Compact,
            () => Show(() => MainPage == "threads", Sidebar,
                () => Show(() => MainPage == "arrange", ArrangeThreadsView, Chat).Grow()).Grow(),
            () => Show(() => groupSidebar?.Invoke() != true && !SidebarCollapsed,
                () => SplitPanel(Sidebar(), new SidebarNeighbor(Chat()), Orientation.Horizontal, 220, 0,
                    () => sidebarWidth.Value, value => sidebarWidth.Value = Math.Clamp(value, 220, 380)).Grow(), Chat).Grow()).Grow();
    }

    private void Receive(JsonNode envelope)
    {
        var type = (string?)envelope["event"]?["type"];
        var topic = (string?)envelope["topic"]?["type"];
        var data = envelope["event"]?["content"];
        if ((string?)Scope?["type"] == "space" && topic is "settings" or "providers" or "hosting" or "index" or "runtime_events") return;
        if (topic == "space_index" && (string?)envelope["topic"]?["content"]?["space_id"] != (string?)Scope?["content"]?["space_id"]) return;
        if (type == "scope_snapshot" && replica.Scope != null &&
            (!JsonNode.DeepEquals(replica.Scope, data?["scope"]) || replica.ViewOnly != ((bool?)data?["view_only"] ?? false)))
        {
            InvalidateArtwork();
            readThrough.Clear();
            localProjectFolds.Clear();
            MessageHits = null;
            ProjectFilter = Search = Error = "";
            ResetPaneLayout();
        }
        if (type == "index_upsert_project" && (string?)data?["id"] is { } changedProject) InvalidateArtwork(changedProject);
        if (type == "index_remove_project" && data is JsonValue removedProject) InvalidateArtwork(removedProject.ToString());
        if (topic == "terminal" || envelope["topic"]?["content"]?["session_id"] != null)
        {
            DeliverPaneEvents(envelope, threadEvent: true);
            if (topic == "terminal" && !ObservesTerminal(envelope)) return;
        }
        var oldSession = SessionId;
        if (!replica.Accept(envelope)) return;
        ObserveThreadManagement(type, data);
        ObserveApprovalNotifications(type);
        SessionId = replica.SessionId;
        if (oldSession != SessionId) ResetTools();
        switch (type)
        {
            case "scope_snapshot":
                if ((string?)Scope?["type"] == "space")
                    Subscribe("space_index", new() { ["space_id"] = (string?)Scope["content"]?["space_id"] });
                else
                {
                    foreach (var sub in new[] { "settings", "providers", "index", "runtime_events" }) Subscribe(sub);
                    if (!ViewOnly) Subscribe("hosting");
                    if (IsLocalHost && !ViewOnly) Subscribe("browser_access");
                }
                IndexRevision++;
                break;
            case "settings_snapshot":
            case "settings_replaced":
                ProjectSectionsRevision++;
                AdoptDevicePreferences();
                break;
            case "index_snapshot":
                RestoreDeviceNavigation();
                OpenRequestedThread();
                if (!initialSelectionStarted && requestedThread == null && ActivePane.Thread.SessionId.Length == 0 &&
                    (openLatest || (!Design.CompactFor(window) && HostIsVisible && Page == "threads")))
                {
                    initialSelectionStarted = true;
                    _ = OpenInitialThread(openLatest);
                    openLatest = false;
                }
                goto case "index_upsert_session";
            case "index_upsert_session": case "index_upsert_project":
            case "index_remove_session": case "index_remove_project":
            case "index_summary_replaced": case "index_activities_changed":
                IndexRevision++;
                break;
            case "session_history_error": Error = (string?)data?["message"] ?? ""; break;
            case "runtime":
                if ((string?)data?["type"] == "error")
                {
                    var detail = data["content"]?["content"];
                    Error = detail is JsonObject ? (string?)detail["error"] ?? detail.ToString()
                        : detail?.ToString() ?? data["content"]?["type"]?.ToString() ?? "";
                }
                else if ((string?)data?["type"] == "effect" && (string?)data["content"]?["type"] == "copy_to_clipboard" &&
                    (string?)data["content"]?["content"]?["text"] is { } text)
                    _ = window.Clipboard?.SetTextAsync(text);
                break;
        }
        if (topic != "terminal" && envelope["topic"]?["content"]?["session_id"] == null)
            DeliverPaneEvents(envelope, threadEvent: false);
        OnToolsEvent(envelope);
        OnConversationEvent(envelope);
        if (type is "index_upsert_project" or "index_snapshot") ProjectIndexUpdated?.Invoke();
        OnProjectImportEvent(envelope);
        OnSettingsEvent(envelope);
        Refresh();
    }

    private async Task OpenInitialThread(bool latest)
    {
        var slot = ActivePane;
        int version = navigationVersion;
        bool StillWaiting() => !Unmounted.IsCancellationRequested && version == navigationVersion &&
            requestedThread == null && ActivePane == slot && slot.Thread.SessionId.Length == 0 && Page is "threads" or "chat";
        if (ViewOnly || (string?)Scope?["type"] != "full")
        {
            if (latest && replica.Sessions.Values.Where(row => row["archived_at"] == null)
                .OrderByDescending(row => (long?)row["updated_at"]).FirstOrDefault() is { } visible)
                SelectPaneSession(visible["id"]!.ToString(), slot);
            return;
        }
        async Task OpenDraft()
        {
            var projects = Projects.Where(p => (bool?)p["quick_chat"] != true);
            var last = (string?)Settings?["last_project_id"];
            var project = projects.FirstOrDefault(p => (string?)p["id"] == last) ?? projects.FirstOrDefault();
            var command = project == null ? SendCommand("start_scratch_draft") :
                SendCommand("start_draft", new() { ["project_id"] = (string?)project["id"], ["cwd"] = (string?)project["root"] });
            var draft = await command.ConfigureAwait(false);
            window.Post(() =>
            {
                if (StillWaiting() && (string?)draft?["type"] == "session_id" && (string?)draft["content"] is { } created)
                    SelectPaneSession(created, slot, newlyCreated: true);
            });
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

    private void SelectSession(string id)
    {
        var owner = paneOwner ?? this;
        owner.SelectPaneSession(id, paneOwner == null ? owner.ActivePane : paneSlot!);
    }

    private void SelectThisPane(string id, bool newlyCreated = false)
    {
        if (id == SessionId) { OpenConversation(); return; }
        if (SessionId.Length > 0)
            foreach (var topic in ThreadTopics) Unsubscribe(topic, SessionFields(SessionId));
        ResetTools();
        replica.Select(id);
        SessionId = id;
        // A successful creation reply can precede its index event. A fresh draft
        // is resident in the host and has no persisted family to look up yet.
        if (!newlyCreated && id.Length > 0 && SessionMeta == null) _ = ResolveSelectedThread(id);
        if (id.Length > 0)
            foreach (var topic in ThreadTopics) Subscribe(topic, SessionFields(id));
        Page = "chat";
        Refresh();
    }

    private async Task LoadEarlier()
    {
        var id = SessionId;
        var before = HistoryFrom;
        var page = await Query("session_history_page", new() { ["session_id"] = id, ["before"] = before, ["limit"] = 256 });
        replica.Prepend(id, before, page?["content"]);
        Refresh();
    }

    private async Task SelectResult(Task<JsonNode?> result)
    {
        var owner = paneOwner ?? this;
        var pane = owner.ActivePane;
        string from = owner.Page;
        int version = ++owner.navigationVersion;
        var response = await result.ConfigureAwait(false);
        // The initiating row may already have been replaced by the host's index update.
        owner.window.Post(() =>
        {
            if (owner.Unmounted.IsCancellationRequested || owner.navigationVersion != version ||
                owner.ActivePane != pane || owner.Page != from) return;
            if ((string?)response?["type"] == "session_id" && (string?)response["content"] is { } id)
                owner.SelectPaneSession(id, pane, newlyCreated: true);
        });
    }
}
