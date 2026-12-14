using System.Globalization;
using System.Text.Json.Nodes;
using static Tcode.Host.ControlText;
using static Tcode.Host.ToolValues;

namespace Tcode.Host;

internal sealed partial class ControlTools
{
    private static string? SearchKind(string name) => name switch
    {
        "user_message" or "assistant_message" or "file_change" or "tool_call" or "steer" => name,
        "command_execution" or "command" => "command_execution",
        "subagent" or "image_read" or "web_search" or "other" => "other",
        _ => null
    };

    private static string Snippet(string content, string query)
    {
        int index = Math.Max(0, content.IndexOf(query, StringComparison.OrdinalIgnoreCase));
        int start = Math.Max(0, index - 100);
        if (start > 0 && char.IsLowSurrogate(content[start])) start--;
        int end = Math.Min(content.Length, index + Math.Min(200, query.Length) + 100);
        if (end < content.Length && char.IsLowSurrogate(content[end])) end--;
        return (start > 0 ? "…" : "") + content[start..end] + (end < content.Length ? "…" : "");
    }

    private async Task<JsonObject> Search(Origin origin, JsonObject args, CancellationToken cancel)
    {
        string query = args.Required("query").Trim();
        int offset = 0;
        if (Text(args["cursor"]) is string cursor &&
            !int.TryParse(cursor, NumberStyles.None, CultureInfo.InvariantCulture, out offset))
            throw Invalid("The search cursor must be a nonnegative number.");
        int limit = (int)Math.Clamp(Number(args["limit"], 20), 1, 50);
        HashSet<string>? requested = args["thread_ids"] is JsonArray ? Strings(args["thread_ids"]).ToHashSet() : null;
        if (requested is not null)
            foreach (string id in requested) Target(origin, id);
        var sources = host.Sessions.Values.Where(s => Open(origin, s) &&
            (requested?.Contains(s.Id) ?? (Covers(origin, args["scope"], s.ProjectId) ||
                Text(s.Meta["parent_session_id"]) == origin.Id)))
            .OrderByDescending(ActivityAt).ThenBy(s => s.Id, StringComparer.Ordinal).ToArray();
        var logs = sources.Select(s => new StoredThread(s)).ToArray();
        var kinds = args["kinds"] is JsonArray ? Strings(args["kinds"]).Select(SearchKind).ToHashSet() : null;
        var notes = new JsonArray("Read from a hit's anchor for neighboring entries.",
            "Use search_in_item for command and tool output.");
        if (kinds?.Contains(null) == true) notes.Add("Reasoning is outside the search index.");
        if (kinds?.Contains("other") == true) notes.Add("Subagent, image reads, web searches and other items share a kind.");
        var result = await Task.Run(() =>
        {
            int total = 0, redacted = 0, remaining = Budget - 1024;
            var hits = new JsonArray();
            var counts = new JsonArray();
            bool pageFull = false, countsCut = false;
            foreach (var log in logs)
            {
                cancel.ThrowIfCancellationRequested();
                var turns = new Dictionary<int, int>();
                int matched = 0;
                foreach (var entry in log.Timeline.Entries)
                {
                    string? kind = SearchKind(EntryKind(entry));
                    if (kind is null || kinds is not null && !kinds.Contains(kind)) continue;
                    var content = EntryText(entry, true);
                    if (!content.Contains(query, StringComparison.OrdinalIgnoreCase)) continue;
                    turns[entry.Turn] = turns.GetValueOrDefault(entry.Turn) + 1;
                    matched++;
                    if (total++ < offset || hits.Count == limit || pageFull) continue;
                    var label = log.Anchor(entry.Row);
                    int found = 0;
                    var excerpt = Snippet(Redact(content, ref found), query);
                    var hit = new JsonObject
                    {
                        ["anchor"] = label, ["thread_id"] = log.Id, ["title"] = log.Name, ["turn"] = entry.Turn,
                        ["kind"] = kind, ["snippet"] = Fence(label, excerpt)
                    };
                    int size = Bytes(hit) + 1;
                    if (size > remaining && hits.Count > 0) { pageFull = true; continue; }
                    remaining -= size;
                    redacted += found;
                    hits.Add(hit);
                }
                if (matched == 0 || countsCut) continue;
                var item = new JsonObject
                {
                    ["thread_id"] = log.Id, ["hits"] = matched,
                    ["turns"] = List(turns.Select(t => new JsonObject { ["turn"] = t.Key, ["hits"] = t.Value }))
                };
                int cost = Bytes(item) + 1;
                if (cost > remaining) { item.Remove("turns"); cost = Bytes(item) + 1; }
                if (cost > remaining) { countsCut = true; continue; }
                remaining -= cost;
                counts.Add(item);
            }
            if (countsCut) notes.Add("Some thread counts did not fit.");
            int next = offset + hits.Count;
            return new JsonObject
            {
                ["query"] = query, ["hits"] = hits, ["threads"] = counts, ["total"] = total, ["truncated"] = next < total,
                ["next_cursor"] = next < total ? next.ToString(CultureInfo.InvariantCulture) : null,
                ["redacted"] = redacted, ["omitted"] = notes
            };
        }, cancel);
        var peer = Peer(origin);
        if (sources.Any(s => host.Sessions.GetValueOrDefault(s.Id) != s || !peer.AllowsProject(s.ProjectId)))
            throw Refused("Search scope changed while reading threads.");
        return result;
    }

    private static long ActivityAt(SessionState session)
        => Number(session.Status["activity"]?["last_activity_at"],
            Number(session.Records.LastOrDefault()?["ts"], Number(session.Meta["created_at"]) * 1000));
}
