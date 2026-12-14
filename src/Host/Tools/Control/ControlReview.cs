using System.Text.Json.Nodes;
using static Tcode.Host.ControlText;
using static Tcode.Host.ToolValues;

namespace Tcode.Host;

internal sealed partial class ControlTools
{
    private async Task<JsonObject> Review(Origin origin, JsonObject args, CancellationToken cancel)
    {
        const long day = 86_400_000;
        var now = Wire.Now;
        var since = Number(args["since"], now - 7 * day);
        var threads = Threads(origin, args["scope"]).Where(s => State(s) != "archived")
            .OrderByDescending(ActivityAt).ThenBy(s => s.Id, StringComparer.Ordinal).ToArray();
        var projects = host.Projects.Where(p => Covers(origin, args["scope"], p.Key) && !Flag(p.Value["quick_chat"]))
            .Select(p => (Id: p.Key, Root: p.Value.Required("root"))).ToArray();
        var paths = threads.Select(s => s.Cwd).ToHashSet();
        var collapsed = new JsonArray();
        var notes = new JsonArray();
        var pending = new List<(JsonObject Row, StoredThread Log)>();
        int hidden = 0, insufficient = 0;
        foreach (var session in threads)
        {
            long at = ActivityAt(session);
            if (IsSettled(session.Meta) && at < since) continue;
            var activity = session.Status["activity"];
            string? reason = session.Meta["parent_session_id"] is not null ? "orchestrate_child"
                : Flag(activity?["turn_running"]) || Flag(session.Status["preparing_turn"]) ? "running"
                : now - at < 600_000 ? "just_active" : null;
            if (reason is not null)
            {
                if (collapsed.Count < 100)
                {
                    var item = new JsonObject { ["id"] = session.Id, ["title"] = Title(session), ["reason"] = reason };
                    Optional(item, "parent_session_id", Related(origin, session.Meta["parent_session_id"]));
                    collapsed.Add(item);
                }
                else hidden++;
                continue;
            }
            if (activity?["last_activity_at"] is null) insufficient++;
            var row = Row(origin, session, true);
            row["settlement"] = Settlement(session);
            row["pending_approval"] = Flag(activity?["waiting_for_approval"]);
            row["pending_input"] = Flag(activity?["waiting_for_input"]);
            row["manual_unsettle"] = Text(session.Meta["settled_override"]) == "active";
            row["idle_days"] = IsSettled(session.Meta) || activity?["last_activity_at"] is null ? null : Math.Max(0, now - at) / day;
            pending.Add((row, new StoredThread(session)));
        }
        if (hidden > 0) notes.Add($"{hidden} collapsed threads omitted. Use list_threads.");
        var result = await Task.Run(async () =>
        {
            var dirty = await Checkouts(pending.Select(item => item.Log.Cwd).Concat(projects.Select(p => p.Root)), cancel);
            var unattached = projects.Where(p => dirty[p.Root].Dirty == true && !paths.Contains(p.Root));
            var candidates = new JsonArray();
            int redacted = 0, left = Budget;
            var omitted = new List<string>();
            foreach (var (row, log) in pending)
            {
                cancel.ThrowIfCancellationRequested();
                Dirty(row, dirty);
                var last = log.Timeline.Entries.LastOrDefault(e => e.Kind == "assistant_message");
                row["last_turn"] = new JsonObject
                {
                    ["status"] = log.Timeline.Current?.Status,
                    ["assistant_message"] = last is null ? null :
                        Fence($"{log.Id} last assistant message", Redact(EntryText(last), ref redacted))
                };
                int size = Bytes(row) + 1;
                if (size > left) { omitted.Add(log.Id); continue; }
                left -= size;
                candidates.Add(row);
            }
            if (omitted.Count > 0)
                notes.Add($"{omitted.Count} candidates did not fit. Use get_thread for {string.Join(", ", omitted.Take(100))}.");
            return new JsonObject
            {
                ["candidates"] = candidates, ["collapsed"] = collapsed,
                ["unattributed_dirty_worktrees"] = List(unattached.Select(p =>
                    new JsonObject { ["project_id"] = p.Id, ["root"] = p.Root })),
                ["coverage"] = new JsonObject
                {
                    ["projects"] = projects.Length, ["threads"] = threads.Length,
                    ["without_enough_data"] = insufficient, ["window_since"] = since
                },
                ["redacted"] = redacted, ["omitted"] = notes
            };
        }, cancel);
        var peer = Peer(origin);
        if (projects.Any(p => !peer.AllowsProject(p.Id)) ||
            threads.Any(s => host.Sessions.GetValueOrDefault(s.Id) != s || !peer.AllowsProject(s.ProjectId)))
            throw Refused("Review scope changed during the read.");
        return result;
    }

    private JsonObject ReadTerminal(Origin origin, long id)
    {
        var owner = terminals.Owner(id) ?? throw Invalid("Unknown terminal.");
        Target(origin, owner);
        var result = terminals.Read(id, Peer(origin));
        var notes = new JsonArray("Scrollback above the visible screen is omitted.");
        int redacted = 0;
        var text = Redact(Text(result["text"]) ?? "", ref redacted);
        var shown = Suffix(text, Budget);
        if (shown.Length < text.Length) notes.Add($"Only the last {Budget} bytes of the screen fit.");
        result["text"] = Fence($"terminal {id}", shown);
        result["redacted"] = redacted;
        result["omitted"] = notes;
        return result;
    }
}
