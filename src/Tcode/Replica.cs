using System.Text.Json.Nodes;

namespace Tcode;

internal sealed class Replica
{
    internal readonly Dictionary<string, JsonNode> Projects = new();
    internal readonly Dictionary<string, JsonNode> Sessions = new();
    internal readonly List<JsonNode> Records = new();
    internal JsonNode? Settings { get; private set; }
    internal JsonNode? Providers { get; private set; }
    internal JsonNode? Hosting { get; private set; }
    internal string? HostingUnavailable { get; private set; }
    internal int? HostingFailedPort { get; private set; }
    internal JsonNode? BrowserAccess { get; private set; }
    internal DateTimeOffset HostingReceivedAt { get; private set; }
    internal JsonNode? Scope { get; private set; }
    internal string? HostHome { get; private set; }
    internal long HostClockOffsetMs { get; private set; }
    internal bool ViewOnly { get; private set; }
    internal string SessionId { get; private set; } = "";
    internal JsonNode? Status { get; private set; }
    internal JsonNode? Plan { get; private set; }
    internal long SnapshotTurns { get; private set; }
    internal int SnapshotLength { get; private set; }
    internal long HistoryFrom { get; private set; }
    internal long HistoryEnd { get; private set; }
    internal bool HasHistorySnapshot { get; private set; }
    internal JsonNode? Activity { get; private set; }
    internal JsonObject? SettledCounts { get; private set; }
    private JsonObject? summary;

    internal bool HasIndex => summary != null;
    internal string? KnownIndex => summary == null ? null : IndexFingerprint.Compute(summary, Sessions.Values, Projects.Values);

    private void ReadSummary(JsonNode? data)
    {
        summary = new JsonObject();
        if (data is JsonObject values)
            foreach (var (key, value) in values)
                if (key is not ("projects" or "sessions")) summary[key] = value?.DeepClone();
        Activity = summary["activity"];
        SettledCounts = summary["settled_counts"] as JsonObject;
    }

    internal void Select(string id)
    {
        SessionId = id;
        Status = Plan = null;
        Records.Clear();
        HistoryFrom = HistoryEnd = SnapshotTurns = 0;
        SnapshotLength = 0;
        HasHistorySnapshot = false;
    }

    internal void CopyThreadFrom(Replica source)
    {
        SessionId = source.SessionId;
        Status = source.Status;
        Plan = source.Plan;
        Records.Clear();
        Records.AddRange(source.Records);
        HistoryFrom = source.HistoryFrom;
        HistoryEnd = source.HistoryEnd;
        SnapshotTurns = source.SnapshotTurns;
        SnapshotLength = source.SnapshotLength;
        HasHistorySnapshot = source.HasHistorySnapshot;
    }

    internal static IEnumerable<JsonNode> Items(JsonNode? nodes) =>
        nodes is JsonArray array ? array.OfType<JsonNode>() : [];

    private static void Put(Dictionary<string, JsonNode> index, JsonNode? item)
    {
        if ((string?)item?["id"] is { } id) index[id] = item!;
    }

    internal bool SameScope(JsonNode? data) => Scope != null && JsonNode.DeepEquals(Scope, data?["scope"]) &&
        ViewOnly == ((bool?)data?["view_only"] ?? false);

    internal bool Accept(JsonNode envelope)
    {
        var topic = envelope["topic"];
        if ((string?)Scope?["type"] == "space" && (string?)topic?["type"] is
            "index" or "settings" or "providers" or "hosting" or "browser_access" or "runtime_events") return false;
        if ((string?)topic?["type"] == "space_index" &&
            ((string?)Scope?["type"] != "space" ||
             (string?)topic["content"]?["space_id"] != (string?)Scope["content"]?["space_id"])) return false;
        var session = (string?)topic?["content"]?["session_id"];
        if (session != null && session != SessionId) return false;
        var e = envelope["event"];
        var data = e?["content"];
        switch ((string?)e?["type"])
        {
            case "scope_snapshot":
                var scope = data?["scope"];
                if (!SameScope(data))
                {
                    Projects.Clear();
                    Sessions.Clear();
                    Select("");
                    Settings = Hosting = Providers = Activity = BrowserAccess = SettledCounts = summary = null;
                    HostingUnavailable = null;
                    HostingFailedPort = null;
                }
                Scope = scope;
                HostHome = (string?)data?["home"];
                HostClockOffsetMs = (long?)data?["host_unix_ms"] is { } clock
                    ? clock - DateTimeOffset.UtcNow.ToUnixTimeMilliseconds() : 0;
                ViewOnly = (bool?)data?["view_only"] ?? false;
                break;
            case "index_snapshot":
                Projects.Clear();
                Sessions.Clear();
                foreach (var p in Items(data?["projects"])) Put(Projects, p);
                foreach (var s in Items(data?["sessions"])) Put(Sessions, s);
                ReadSummary(data);
                break;
            case "index_upsert_project": Put(Projects, data); break;
            case "index_upsert_session": Put(Sessions, data); break;
            case "index_remove_project": Projects.Remove((string?)data?["project_id"] ?? ""); break;
            case "index_remove_session":
                string removed = (string?)data?["session_id"] ?? "";
                Sessions.Remove(removed);
                if (removed == SessionId) Select("");
                break;
            case "index_summary_replaced": ReadSummary(data); break;
            case "index_unchanged":
                if (summary != null) summary["archived_revision"] = data?["archived_revision"]?.DeepClone();
                break;
            case "index_activities_changed":
                if (Activity is not JsonObject activities)
                {
                    Activity = activities = new();
                    if (summary != null) summary["activity"] = activities;
                }
                if (data?["upserts"] is JsonObject upserts)
                    foreach (var (id, activity) in upserts) activities[id] = activity?.DeepClone();
                foreach (var id in Items(data?["removed"])) activities.Remove(id.ToString());
                break;
            case "settings_snapshot":
            case "settings_replaced": Settings = data; break;
            case "hosting_replaced":
                HostingUnavailable = (string?)data?["unavailable"];
                HostingFailedPort = (int?)data?["failed_port"];
                Hosting = HostingUnavailable == null ? data : null;
                HostingReceivedAt = DateTimeOffset.UtcNow;
                break;
            case "browser_access_replaced": BrowserAccess = data; break;
            case "providers_replaced": Providers = data; break;
            case "provider_usage_changed":
                if (Providers is JsonObject providers)
                    foreach (var field in new[] { "provider_usage", "usage_checking" })
                        providers[field] = data?[field]?.DeepClone();
                break;
            case "session_status_replaced": Status = data; break;
            case "session_usage_changed":
                if (Status is JsonObject status)
                    foreach (var field in new[] { "usage", "context_window" })
                        status[field] = data?[field]?.DeepClone();
                break;
            case "session_plan_replaced": Plan = data; break;
            case "session_snapshot":
                HasHistorySnapshot = true;
                var from = (long?)data?["from"] ?? 0;
                if (from != HistoryEnd || from == 0)
                {
                    Records.Clear();
                    HistoryFrom = from;
                }
                Records.AddRange(Items(data?["records"]));
                HistoryEnd = (long?)data?["end"] ?? from;
                SnapshotTurns = (long?)data?["total_turns"] ?? 0;
                SnapshotLength = Records.Count;
                break;
            case "session_event" when data != null:
                Records.Add(data);
                HistoryEnd++;
                break;
        }
        return true;
    }

    internal void Prepend(string sessionId, long before, JsonNode? page)
    {
        if (sessionId != SessionId || before != HistoryFrom || (long?)page?["end"] != before ||
            (long?)page["from"] is not { } from || from >= before) return;
        var earlier = Items(page["records"]).ToArray();
        Records.InsertRange(0, earlier);
        SnapshotLength += earlier.Length;
        HistoryFrom = from;
    }
}
