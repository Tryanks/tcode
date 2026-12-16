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
            if (value == "threads" && CurrentPage != "threads" && paneOwner == null)
                SaveDeviceNavigation("", "threads");
            CurrentPage = value;
        }
    }
    [State] public partial string Search { get; set; } = "";
    [State] private partial bool HostOnline { get; set; }
    public bool Online { get => paneOwner?.Online ?? HostOnline; set => HostOnline = value; }
    [State] public partial int IndexRevision { get; set; }
    [State] public partial int LanguageRevision { get; set; }
    internal string HostId => hostId;
    internal Machines? GroupWindow { get; init; }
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
        initialSelectionStarted = true;
        if (Online && Scope != null) OpenRequestedThread();
    }
    private void OpenRequestedThread()
    {
        if (requestedThread is not { } request || Scope == null) return;
        string id = request.Id;
        if ((string?)Scope["type"] != "full" && !replica.Sessions.ContainsKey(id)) return;
        requestedThread = null;
        if (ThreadMeta(id) == null && Field(Scope, "type") == "full")
        {
            navigationVersion++;
            RunInConversation(() => OpenThreadAnchor(new(id, null, request.Position)));
        }
        else OpenAtEntry(id, request.Position is { } at ? "#" + at : null);
    }
    internal bool ShowsGroupSidebar => MainPage != "settings" && (Design.Compact || !SidebarCollapsed);
    internal bool CanCreateGroupThread { get { _ = Revision; return Online && !ViewOnly && (string?)Scope?["type"] == "full"; } }
    internal void StartGroupThread() => _ = StartProjectThread("");
    internal IEnumerable<JsonNode> GroupThreads(string query)
    {
        _ = IndexRevision;
        if (!Online || (string?)Scope?["type"] != "full") return [];
        return replica.Sessions.Values.Where(s => InThreadRoster(s) && InThreadList(s, null) &&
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
#if TCODE_DESKTOP
    private WindowFrames? frames;
#endif
    private void Refresh() => Revision++;
    private void OpenConversation()
    {
        var view = paneOwner == null ? ActivePane.View ?? this : this;
        if (view.SessionId.Length == 0) { Page = "threads"; return; }
        if (Design.CompactFor(window)) view.SetToolScreen("chat");
        else view.Page = "chat";
        Page = "chat";
    }

    protected override Node Build()
    {
        window = AppWindow.Current;
        conversationScope = Fuju.Scope.CurrentScope;
#if TCODE_DESKTOP
        frames = WindowHost.Current?.GetExtension(WindowFrames.Slot);
#endif
        focus = WindowHost.Current?.GetOrCreateExtension(FocusSlot, host => new WindowFocus(host.IsFocused));
        Effect.Start(AcknowledgeVisibleThread);
        if (DesignWindow.MobileLayout) Effect.Start(CompactAncestors);
        if (paneOwner != null) return BuildChildPane();
        if (GroupWindow is { } group)
            Effect.Start(() =>
            {
                TileWidth = group.GroupWidth(this);
                TileZoom = group.Enlarged(this);
                TileBudget = group.PanelLimit(this);
                TileTopLeft = group.AtTopCorner(this, right: false);
                TileTopRight = group.AtTopCorner(this, right: true);
            });
        BindSidebarPreferences();
        Unmounted.Register(() => { if (connection != null) _ = connection.DisposeAsync(); });
        Unmounted.Register(ReleasePreviews);
        ObserveDevicePreferences();
#if IOS || ANDROID
        ObserveMobileConnection();
#else
        _ = Connect();
#endif
        var workspace = WithShortcuts(Column(
            Show(() => MigrationState.Length > 0, MigrationView),
            Show(() => Error.Length > 0 && MigrationState.Length == 0 &&
                !(Design.Compact && MainPage == "threads" && groupSidebar?.Invoke() == true && !Online),
                () => Row(Text(() => Error).Wrap().Grow(),
                Show(() => !Online, () => Button(L("hosts.local.retry"), Connect)),
                SubtleButton("×", () => Error = "").AccessibleName(L("controls.close"))).Gap(8).Padding(8)),
            Stack(Dynamic(() =>
            {
                _ = LanguageRevision;
                return Show(() => MainPage == "settings", SettingsView, WorkspaceShell).Grow();
            }).Grow(),
                Show(() => Page == "palette", PaletteView),
                Show(() => WorkspaceNotice.Length > 0, () => new NoticePosition(WorkspaceNotification())),
                RuntimeCards()
#if TCODE_WPE
                , HiddenPages()
#endif
                )
                .AlignItems(Align.Stretch).Visible(() => MigrationState.Length == 0).Grow()
        ).AlignItems(Align.Stretch).Grow()).OnPointerPressed(Design.MovePreeditCaret).OnKeyDown(PaneShortcut);
        return CompactBackGesture(workspace, window, Back);
    }

    private readonly Signal<float> sidebarWidth = new(Design.SidebarWidth);

    private sealed class NoticePosition : Layout
    {
        internal NoticePosition(Node content) => AddChild(content);

        protected override bool HitsContent(float x, float y) => false;

        protected override Size Arrange(LayoutChildren children, Constraints constraints)
        {
            float width = constraints.MaxWidth, height = constraints.MaxHeight;
            var card = children[0].Measure(new Constraints(0, Math.Max(0, width - 32), 0, height));
            children[0].Place(Math.Max(0, width - card.Width - 16), Math.Clamp(height - card.Height, 0, 60));
            return new Size(width, height);
        }
    }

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
        Node Chat() => Column(Show(() => MainPage == "hosts" && MachinePicker != null,
            () => MachinePicker!(), () => Show(() => groupSidebar?.Invoke() == true && WaitingForGroupIndex,
                SidebarChrome.Loading, HostPanes).Grow()).Grow()).AlignItems(Align.Stretch).Background(DesignWindow.ChatCanvas).Grow();
        return Show(() => Design.Compact,
            () => Show(() => MainPage == "threads", Sidebar,
                () => Show(() => MainPage == "arrange", ArrangeThreadsView, Chat).Grow()).Grow(),
            () => Show(() => FloatingSidebar, () => OverlaySidebar(Chat()),
                () => Show(() => groupSidebar?.Invoke() != true && !SidebarCollapsed,
                    () => SplitPanel(Sidebar(), new SidebarNeighbor(Chat()), Orientation.Horizontal, 220, 0,
                        () => sidebarWidth.Value, value => sidebarWidth.Value = Math.Clamp(value, 220, 380)).Grow(), Chat).Grow()).Grow()).Grow();
    }

    private void RetireMissingThread(string id)
    {
        if (subscriptions.RemoveSession(id).Length == 0) return;
        bool active = ActivePane.Thread.SessionId == id && Page == "chat";
        Receive(new JsonObject
        {
            ["event"] = new JsonObject { ["type"] = "index_remove_session", ["content"] = SessionFields(id) }
        });
        if (active) Page = "threads";
    }

    private void Receive(JsonNode envelope, bool restoring = false)
    {
        var type = (string?)envelope["event"]?["type"];
        var topic = (string?)envelope["topic"]?["type"];
        var data = envelope["event"]?["content"];
        if ((string?)Scope?["type"] == "space" && topic is "settings" or "providers" or "hosting" or "index" or "runtime_events") return;
        if (topic == "preview")
        {
            PreviewEvent(envelope["topic"], type, data);
            return;
        }
        if (topic == "space_index" && (string?)envelope["topic"]?["content"]?["space_id"] != (string?)Scope?["content"]?["space_id"]) return;
        if (type == "scope_snapshot" && replica.SameScope(data) && !restoring)
        {
            replica.Accept(envelope);
            return;
        }
        if (type == "scope_snapshot" && replica.Scope != null && !replica.SameScope(data))
        {
            previewOffered = false;
            ReleasePreviews();
            InvalidateArtwork();
            readThrough.Clear();
            localProjectFolds.Clear();
            settledOpen.Clear();
            sidebarPositions.Clear();
            threadDiffOptions.Clear();
            MessageHits = null;
            ProjectFilter = Search = Error = "";
            ClearRuntimeCards();
            foreach (var draft in messageDrafts.Values)
            {
                draft.PendingDiscards.Clear();
                if (draft.Transfers.Count == 0) continue;
                foreach (var item in draft.Transfers) item.Active?.Cancel();
                draft.Transfers.Clear();
                draft.Changes.Value++;
            }
            ResetPaneLayout();
        }
        if (type == "index_upsert_project" && (string?)data?["id"] is { } changedProject) InvalidateArtwork(changedProject);
        if (type == "index_remove_project" && (string?)data?["project_id"] is { } removedProject)
        {
            InvalidateArtwork(removedProject);
            settledOpen.Remove(removedProject);
            sidebarSettledPages.Remove(removedProject);
            localProjectFolds.Remove(removedProject);
        }
        if (type == "session_history_error" && (string?)data?["code"] is "session_not_found" or "unknown_session"
            && (string?)envelope["topic"]?["content"]?["session_id"] is { } missing)
        {
            RetireMissingThread(missing);
            return;
        }
        if (topic == "terminal" || envelope["topic"]?["content"]?["session_id"] != null)
        {
            DeliverPaneEvents(envelope, threadEvent: true);
            if (topic == "terminal" && !ObservesTerminal(envelope)) return;
        }
        var oldSession = SessionId;
        if (!replica.Accept(envelope)) return;
        if (topic == "terminal")
        {
            OnToolsEvent(envelope);
            return;
        }
        ObserveThreadManagement(type, data);
        ObserveApprovalNotifications(type);
        SessionId = replica.SessionId;
        if (oldSession != SessionId) ResetTools();
        switch (type)
        {
            case "scope_snapshot":
                ProjectSectionsRevision++;
                UpdateSharedProjects();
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
            case "hosting_replaced":
                UpdateSharedProjects();
                break;
            case "settings_snapshot":
            case "settings_replaced":
#if TCODE_DESKTOP
                if (IsLocalHost && frames != null) frames.Throttle = !ToolBool(Settings, "inactive_frame_throttle_disabled");
#endif
                defaultDiffWrap.Value = ToolBool(Settings, "word_wrap_diffs");
                ProjectSectionsRevision++;
                AdoptDevicePreferences();
                break;
            case "index_snapshot":
                if (replica.Sessions.Count > 0) MobileDiagnostics.Record("threads");
                OpenRequestedThread();
                ChooseInitialThread();
                goto case "index_upsert_project";
            case "index_upsert_project":
            case "index_remove_project":
                if (ProjectFilter.Length > 0 && !replica.Projects.ContainsKey(ProjectFilter)) ProjectFilter = "";
                ProjectSectionsRevision++;
                goto case "index_upsert_session";
            case "index_remove_session":
                if ((string?)data?["session_id"] is { } removed)
                {
                    threadDiffOptions.Remove(removed);
                    foreach (var item in subscriptions.RemoveSession(removed))
                        _ = Request("unsubscribe", item.Type, item.Content);
                }
                goto case "index_upsert_session";
            case "index_upsert_session":
            case "index_summary_replaced": case "index_activities_changed":
                IndexRevision++;
                break;
            case "session_snapshot":
                if (replica.Records.Count > 0) MobileDiagnostics.Record("history");
                break;
            case "session_history_error": Error = (string?)data?["message"] ?? ""; break;
            case "runtime" when data is JsonObject runtime:
                ReceiveRuntime(runtime);
                break;
        }
        if (type is "scope_snapshot" or "settings_snapshot" or "settings_replaced") OfferPreview();
        if (type is "session_status_replaced" or "index_activities_changed")
            foreach (var page in previewPages.Values.ToArray()) page.ReleaseIdle();
        if (topic != "terminal" && envelope["topic"]?["content"]?["session_id"] == null)
            DeliverPaneEvents(envelope, threadEvent: false);
        OnToolsEvent(envelope);
        OnConversationEvent(envelope);
        if (type is "index_upsert_project" or "index_snapshot") ProjectIndexUpdated?.Invoke();
        OnProjectImportEvent(envelope);
        OnSettingsEvent(envelope);
        Refresh();
    }

    private void SelectSession(string id)
    {
        var owner = paneOwner ?? this;
        owner.SelectPaneSession(id, paneOwner == null ? owner.ActivePane : paneSlot!);
    }

    private void SelectThisPane(string id, bool newlyCreated = false)
    {
        if (id == SessionId) { OpenConversation(); return; }
        if (messageList is { IsMounted: true, Count: > 0 } list) SaveHistory(list, SessionId, HistoryFrom);
        messageHit = null;
        currentHistoryRequest = null;
        loadingHistory.Value = false;
        SwitchThread(id);
        SessionId = id;
        if (!newlyCreated && id.Length > 0 && SessionMeta == null) _ = ResolveSelectedThread(id);
        if (id.Length > 0)
            foreach (var topic in ThreadTopics) Subscribe(topic, SessionFields(id));
        Page = "chat";
        Refresh();
    }

    private async Task SelectResult(Task<JsonNode?> result)
    {
        var owner = paneOwner ?? this;
        var pane = owner.ActivePane;
        string from = owner.Page;
        int version = ++owner.navigationVersion;
        var response = await result.ConfigureAwait(false);
        owner.window.Post(() =>
        {
            if (owner.Unmounted.IsCancellationRequested || owner.navigationVersion != version ||
                owner.ActivePane != pane || owner.Page != from) return;
            if ((string?)response?["type"] == "session_id" && (string?)response["content"] is { } id)
                owner.SelectPaneSession(id, pane, newlyCreated: true);
        });
    }
}
