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
    private bool openLatest = Environment.GetCommandLineArgs().Contains("--open-latest");
    private static readonly string[] ThreadTopics = ["session_status", "session_plan", "session_events"];

    [State] public partial long Revision { get; set; }
    [State] public partial string Error { get; set; } = "";
    [State] public partial string Page { get; set; } = "threads";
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
    internal bool CanCreateGroupThread { get { _ = Revision; return Online && !ViewOnly && (string?)Scope?["type"] == "full"; } }
    internal void StartGroupThread() => _ = NewThread();
    internal IEnumerable<JsonNode> GroupThreads(string query)
    {
        _ = IndexRevision;
        if (!Online || (string?)Scope?["type"] != "full") return [];
        return replica.Sessions.Values.Where(s => s["archived_at"] == null &&
            ((string?)s["title"] ?? "").Contains(query.Trim(), StringComparison.CurrentCultureIgnoreCase));
    }
    internal Node GroupThreadRow(JsonNode thread, Action activate) => ThreadRow(thread, activate);
    internal Node GroupSection(string name, Action activate, bool initiallyExpanded, Action<bool> saveExpanded)
    {
        var expanded = new Signal<bool>(initiallyExpanded);
        return Column(Row(SubtleButton(name, () => { expanded.Value = !expanded.Value; saveExpanded(expanded.Value); }).Grow(),
            SubtleButton("+", () => { activate(); _ = NewThread(); }).AccessibleName(L("sidebar.create_thread"))
                .Visible(() => { _ = Revision; return Online && !ViewOnly; })),
            Show(() => !Online, () => Text(() => Error).Wrap()),
            Show(() => { _ = IndexRevision; return expanded.Value && Online && (string?)Scope?["type"] == "full"; }, () => Column(For(SidebarEntries, row => row.Key, row => SidebarItem(row, activate))))).Gap(4).AlignItems(Align.Stretch);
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
        focus = WindowHost.Current?.GetOrCreateExtension(FocusSlot, host => new WindowFocus(host.IsFocused));
        Effect.Start(AcknowledgeVisibleThread);
        if (paneOwner != null) return BuildChildPane();
        BindSidebarPreferences();
        Unmounted.Register(() => { if (connection != null) _ = connection.DisposeAsync(); });
        ObserveDevicePreferences();
        _ = Connect();
        return WithShortcuts(Column(
            Show(() => MigrationState.Length > 0, MigrationView),
            Show(() => Error.Length > 0 && MigrationState.Length == 0, () => Row(Text(() => Error).Wrap().Grow(),
                Button(L("hosts.local.retry"), Connect).Visible(() => !Online),
                SubtleButton("×", () => Error = "").AccessibleName(L("hosts.close"))).Gap(8).Padding(8)),
            Dynamic(() =>
            {
                _ = LanguageRevision;
                return Row(
                    Show(() => groupSidebar?.Invoke() != true && (window.Size.Width >= 900 ? !SidebarCollapsed : Page == "threads"), () =>
                        Sidebar().Width(() => window.Size.Width >= 900 ? 265 : window.Size.Width)),
                    Show(() => window.Size.Width >= 900 || Page != "threads", () =>
                        HostPanes().Grow())
                ).AlignItems(Align.Stretch).Grow();
            }).Visible(() => MigrationState.Length == 0).Grow()
        ).AlignItems(Align.Stretch).Grow()).OnKeyDown(PaneShortcut);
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
            readThrough.Clear();
            localProjectFolds.Clear();
            MessageHits = null;
            ProjectFilter = Search = Error = "";
            ResetPaneLayout();
        }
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
                if (openLatest)
                {
                    openLatest = false;
                    if (!ViewOnly && (string?)Scope?["type"] == "full")
                        _ = SelectResult(SendCommand("open_latest_session"));
                    else if (replica.Sessions.Values.Where(row => row["archived_at"] == null)
                        .OrderByDescending(row => (long?)row["updated_at"]).FirstOrDefault() is { } latest)
                        SelectSession(latest["id"]!.ToString());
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
        OnSettingsEvent(envelope);
        Refresh();
    }

    private void SelectSession(string id)
    {
        var owner = paneOwner ?? this;
        owner.SelectPaneSession(id, paneOwner == null ? owner.ActivePane : paneSlot!);
    }

    private void SelectThisPane(string id)
    {
        if (id == SessionId) { OpenConversation(); return; }
        if (SessionId.Length > 0)
            foreach (var topic in ThreadTopics) Unsubscribe(topic, SessionFields(SessionId));
        ResetTools();
        replica.Select(id);
        SessionId = id;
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
        if (await result is { } response && (string?)response["type"] == "session_id" && (string?)response["content"] is { } id)
            SelectSession(id);
    }
}
