using System.Text.Json.Nodes;
using Fuju;
using Fuju.Theming;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace(string hostId, Action showMachines) : Component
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
    private bool IsLocalHost => hostId.Length == 0 && !OperatingSystem.IsBrowser() && !OperatingSystem.IsAndroid() && !OperatingSystem.IsIOS();
    [State] private partial string SessionId { get; set; } = "";
    private Replica Common => paneOwner?.replica ?? replica;
    private JsonNode? SessionMeta => Common.Sessions.GetValueOrDefault(SessionId);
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
    private void Refresh() => Revision++;
    private void OpenConversation() => Page = SessionId.Length > 0 ? "chat" : "threads";

    protected override Node Build()
    {
        window = AppWindow.Current;
        if (paneOwner != null) return BuildChildPane();
        Unmounted.Register(() => { if (connection != null) _ = connection.DisposeAsync(); });
        _ = Connect();
        return WithShortcuts(Column(
            Show(() => Error.Length > 0, () => Row(Text(() => Error).Wrap().Grow(),
                Button(L("hosts.local.retry"), Connect).Visible(() => !Online),
                SubtleButton("×", () => Error = "").AccessibleName(L("hosts.close"))).Gap(8).Padding(8)),
            Dynamic(() =>
            {
                _ = LanguageRevision;
                return Row(
                    Show(() => window.Size.Width >= 900 || Page == "threads", () =>
                        Sidebar().Width(() => window.Size.Width >= 900 ? 265 : window.Size.Width)),
                    Show(() => window.Size.Width >= 900 || Page != "threads", () =>
                        HostPanes().Grow())
                ).AlignItems(Align.Stretch).Grow();
            }).Grow()
        ).AlignItems(Align.Stretch).Grow()).OnKeyDown(PaneShortcut);
    }

    private void Receive(JsonNode envelope)
    {
        var type = (string?)envelope["event"]?["type"];
        var topic = (string?)envelope["topic"]?["type"];
        var data = envelope["event"]?["content"];
        if (Scope?["type"]?.ToString() == "space" && topic is "settings" or "providers" or "hosting" or "index") return;
        if (topic == "space_index" && (string?)envelope["topic"]?["content"]?["space_id"] != (string?)Scope?["content"]?["space_id"]) return;
        if (type == "scope_snapshot" && replica.Scope != null &&
            (!JsonNode.DeepEquals(replica.Scope, data?["scope"]) || replica.ViewOnly != ((bool?)data?["view_only"] ?? false)))
            ResetPaneLayout();
        if (topic == "terminal" || envelope["topic"]?["content"]?["session_id"] != null)
        {
            DeliverPaneEvents(envelope, threadEvent: true);
            if (topic == "terminal" && !ObservesTerminal(envelope)) return;
        }
        var oldSession = SessionId;
        if (!replica.Accept(envelope)) return;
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
                string? newLanguage = (string?)Settings?["language"];
                if (newLanguage != language)
                {
                    language = newLanguage;
                    locale = new Locale(language);
                    LanguageRevision++;
                }
                if (IsLocalHost || OperatingSystem.IsBrowser())
                    AppTheme.Mode = (string?)Settings?["theme_mode"] switch
                    {
                        "dark" => ThemeMode.Dark, "light" => ThemeMode.Light, _ => ThemeMode.System
                    };
                break;
            case "index_snapshot":
                if (openLatest)
                {
                    openLatest = false;
                    _ = SelectResult(SendCommand("open_latest_session"));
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
