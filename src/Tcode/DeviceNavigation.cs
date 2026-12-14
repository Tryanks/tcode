using System.Text.Json.Nodes;

namespace Tcode;

public sealed partial class Workspace
{
    private static JsonNode? Navigation(params string[] path)
    {
#if TCODE_BROWSER
        if (!BrowserSession.SignedIn) return null;
        return DevicePreferences.Read(["navigation", "browser", BrowserSession.HostId, BrowserSession.DeviceId, .. path]);
#else
        return DevicePreferences.Read(["navigation", .. path]);
#endif
    }

    private static void SaveNavigation(JsonNode? value, params string[] path)
    {
#if TCODE_BROWSER
        if (!BrowserSession.SignedIn) return;
        DevicePreferences.Save(value, ["navigation", "browser", BrowserSession.HostId, BrowserSession.DeviceId, .. path]);
#else
        DevicePreferences.Save(value, ["navigation", .. path]);
#endif
    }

    private string NavigationHost =>
#if TCODE_BROWSER
        BrowserSession.SignedIn ? BrowserSession.HostId : "";
#else
        HostId.Length == 0 ? "local" : HostId;
#endif

    private bool RestoreDeviceNavigation()
    {
        if (!DesignWindow.MobileLayout || !HostIsVisible || Navigation() is not JsonObject saved) return false;
        static string? ReadString(JsonNode? node) =>
            node is JsonValue v && v.TryGetValue<string>(out var text) ? text : null;
        var thread = saved["thread"] as JsonObject;
        string? host = ReadString(thread?["host"] ?? saved["host_id"]);
        string? id = ReadString(thread?["session_id"] ?? saved["session_id"]);
        if ((host ?? "local") != NavigationHost || string.IsNullOrEmpty(id)) return false;
        var route = Entries(saved["history"]).Select(ReadString)
            .LastOrDefault(route => route is "threads" or "thread" or "panel" or "hosts");
        if (route is not ("thread" or "panel")) return false;
        if (!Common.Sessions.TryGetValue(id, out var session))
        {
            _ = RestoreSettledThread(id, route);
            return true;
        }
        if (session["archived_at"] != null)
        {
            SaveDeviceNavigation("", "threads");
            return false;
        }
        RestoreThread(id, route);
        return true;
    }

    private async Task RestoreSettledThread(string id, string route)
    {
        int version = navigationVersion, access = threadAccessRevision;
        var client = connection;
        var family = await Request("query", "thread_family", SessionFields(id), onError: static _ => { }).ConfigureAwait(false);
        window.Post(() =>
        {
            if (client == null || !Current(client) || !Online || version != navigationVersion || access != threadAccessRevision ||
                !HostIsVisible || Page != "threads" || requestedThread != null || ActivePane.Thread.SessionId.Length > 0) return;
            var rows = Entries(family?["content"]?["sessions"]);
            if (!rows.Any(row => Field(row, "id") == id && row["archived_at"] == null))
            {
                SaveDeviceNavigation("", "threads");
                if (!Design.CompactFor(window)) _ = OpenInitialThread(false, null);
                return;
            }
            foreach (var row in rows) browsedThreads[Field(row, "id")] = row;
            IndexRevision++;
            RestoreThread(id, route);
        });
    }

    private void RestoreThread(string id, string route)
    {
        SelectSession(id);
        if (route == "panel") OpenCompactPanels();
    }

    private void SaveDeviceNavigation(string id, string screen)
    {
        if (!DesignWindow.MobileLayout || !HostIsVisible || id.Length == 0 && screen != "threads") return;
        var snapshot = Navigation() as JsonObject ?? new JsonObject();
        snapshot.Remove("host_id");
        snapshot.Remove("session_id");
        snapshot["history"] = screen switch
        {
            "tools" => new JsonArray("threads", "thread", "panel"),
            "threads" => new JsonArray("threads"),
            _ => new JsonArray("threads", "thread")
        };
        snapshot["panel"] ??= "diff";
        if (id.Length == 0) snapshot.Remove("thread");
        else snapshot["thread"] = new JsonObject { ["host"] = NavigationHost, ["session_id"] = id };
        SaveNavigation(snapshot);
    }
}
