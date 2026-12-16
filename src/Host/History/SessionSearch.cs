using System.Runtime.CompilerServices;
using System.Text.Json.Nodes;

namespace Tcode.Host;

internal sealed class SessionSearch(HostRuntime host)
{
    private sealed record Index(SearchableEntry[] Entries, bool Unreadable);

    private sealed record Snapshot(int Count, long Revision, Lazy<Index> Index)
    {
        internal static Snapshot Create(EventLog log)
        {
            var records = log.ToArray();
            return new(log.Count, log.Revision, new(() =>
            {
                var timeline = SessionTimeline.Fold(records);
                var entries = timeline.Entries.Select(SearchableEntry.From).OfType<SearchableEntry>().OrderBy(e => e.Turn).ToArray();
                return new Index(entries, timeline.Entries.Any(e => e.Kind == "unreadable_record"));
            }));
        }
    }

    private sealed record Source(string Id, string Title, Snapshot Snapshot);
    private readonly ConditionalWeakTable<SessionState, Snapshot> snapshots = new();

    private Source Read(SessionState session)
    {
        if (!snapshots.TryGetValue(session, out var snapshot) || snapshot.Count != session.Records.Count ||
            snapshot.Revision != session.Records.Revision)
        {
            snapshot = Snapshot.Create(session.Records);
            snapshots.AddOrUpdate(session, snapshot);
        }
        return new(session.Id, (string?)session.Meta["title"] ?? "", snapshot);
    }

    internal async Task<JsonObject> Search(HostCall call)
    {
        var hits = new JsonArray();
        var unreadable = new JsonArray();
        var query = SearchableEntry.Fold((string?)call.Args["query"] ?? "");
        var limit = call.Args["limit"] == null ? 100U : uint.TryParse(call.Args["limit"]!.ToString(), out var count)
            ? count : throw new ProtocolException("decode_error", "Expected a nonnegative search limit.");
        var visible = host.Sessions.Values.Where(s => call.Peer.AllowsProject(s.ProjectId))
            .OrderByDescending(s => (long?)s.Meta["updated_at"] ?? 0).Select(Read).ToArray();
        bool truncated = query.Length > 0 && limit > 0 && await Task.Run(() =>
        {
            foreach (var source in visible)
            {
                call.Cancel.ThrowIfCancellationRequested();
                var data = source.Snapshot.Index.Value;
                if (data.Unreadable) unreadable.Add(source.Id);
                foreach (var entry in data.Entries)
                {
                    call.Cancel.ThrowIfCancellationRequested();
                    int match = entry.Find(query);
                    if (match < 0) continue;
                    if (hits.Count >= limit) return true;
                    hits.Add(new JsonObject
                    {
                        ["session_id"] = source.Id, ["session_title"] = source.Title,
                        ["entry_id"] = entry.Id, ["turn"] = entry.Turn, ["snippet"] = entry.Snippet(match, query)
                    });
                }
            }
            return false;
        }, call.Cancel);

        bool StillVisible(string id) => host.Sessions.TryGetValue(id, out var session) && call.Peer.AllowsProject(session.ProjectId);
        for (int i = hits.Count - 1; i >= 0; i--)
            if (!StillVisible((string)hits[i]!["session_id"]!)) hits.RemoveAt(i);
        for (int i = unreadable.Count - 1; i >= 0; i--)
            if (!StillVisible((string)unreadable[i]!)) unreadable.RemoveAt(i);
        return Wire.Tag("session_content_hits", new JsonObject
        {
            ["hits"] = hits, ["unreadable"] = unreadable, ["truncated"] = truncated
        });
    }
}
