using System.Text;
using System.Text.Json.Nodes;
using Tcode.Host.Providers;

namespace Tcode.Host.Import;

internal sealed class Transcript
{
    internal sealed class Entry(long time, AgentKind kind, JsonObject data)
    {
        internal readonly long Time = time;
        internal readonly AgentKind Kind = kind;
        internal readonly JsonObject Data = data;
        internal long? End;
        internal JsonObject Content
        {
            get => (JsonObject)Data["content"]!;
            set { if (!ReferenceEquals(Content, value)) Data["content"] = value; }
        }
        internal bool User => Kind == AgentKind.ItemCompleted && Content.Text("kind") == "user_message";
    }

    internal readonly List<Entry> Entries = [];
    internal string? Title;
    internal long? Created;
    internal long? Updated;
    private long next;

    internal long Stamp(JsonObject row, long fallback)
    {
        var ts = ExternalHistory.Time(row) ?? fallback;
        Created ??= ts;
        Updated = ts;
        return ts;
    }

    internal void Plan(long time, JsonArray steps, string? explanation = null)
        => Entries.Add(new(time, AgentKind.PlanUpdated, new() { ["steps"] = steps, ["explanation"] = explanation }));

    internal void Compact(long time) => Entries.Add(new(time, AgentKind.ContextCompacted, new()));

    internal Entry Text(long time, string kind, string text, string? id = null)
        => Item(time, new() { ["kind"] = kind, ["text"] = text }, id);

    internal Entry Item(long time, JsonObject content, string? id = null)
    {
        var entry = new Entry(time, AgentKind.ItemCompleted, new()
        {
            ["id"] = string.IsNullOrEmpty(id) ? $"imported-item-{++next}" : id, ["content"] = content
        });
        Entries.Add(entry);
        return entry;
    }

    private string Subject(ExternalThread thread)
    {
        if (thread.Title is { Length: > 0 }) return thread.Title;
        if (Title is { Length: > 0 }) return Title;
        var users = Entries.Where(item => item.User).Select(item => item.Content.Text("text") ?? "");
        var user = users.FirstOrDefault(text => !text.TrimStart().StartsWith('<')) ?? users.FirstOrDefault();
        if (string.IsNullOrWhiteSpace(user)) return $"Imported {thread.Name} thread";
        var runes = user.Split('\n', 2)[0].Trim().EnumerateRunes().Take(65).ToArray();
        return string.Concat(runes.Take(64)) + (runes.Length > 64 ? "…" : "");
    }

    internal SessionState? ToSession(ExternalThread thread, string project, string root)
    {
        if (Created == null) throw new InvalidDataException("No parseable JSON lines in " + thread.File);
        if (!Entries.Any(entry => entry.Kind == AgentKind.ItemCompleted)) return null;
        var session = new SessionState(Guid.NewGuid().ToString());
        string id = thread.Id[(thread.Id.IndexOf(':') + 1)..];
        var cursor = new JsonObject { [thread.Claude ? "session_id" : "thread_id"] = id };
        long created = Created.Value, updated = Updated ?? created;
        session.Meta = new()
        {
            ["id"] = session.Id, ["project_id"] = project, ["cwd"] = root,
            ["provider"] = thread.Claude ? "claude_code" : "codex", ["title"] = Subject(thread),
            ["created_at"] = created / 1000, ["updated_at"] = updated / 1000, ["imported_from"] = thread.Id,
            ["profile_id"] = thread.Profile, ["resume_cursor"] = cursor,
            ["option_selections"] = new JsonArray(), ["pull_requests"] = new JsonArray()
        };
        var ending = new PriorityQueue<Entry, (long Time, int Sequence)>();
        int turn = 0, order = 0;
        string? open = null;
        void Emit(long ts, AgentKind kind, JsonObject data) =>
            session.Records.Add(new JsonObject { ["ts"] = ts, ["event"] = new AgentEvent(kind, data).ToJson() });
        void Complete(long until)
        {
            while (ending.TryPeek(out var entry, out var end) && end.Time <= until)
            {
                ending.Dequeue();
                Emit(end.Time, entry.Kind, entry.Data);
            }
        }
        void Close(long ts)
        {
            Complete(long.MaxValue);
            if (open != null) Emit(ts, AgentKind.TurnCompleted, new() { ["turn_id"] = open, ["status"] = "completed" });
        }
        Emit(created, AgentKind.SessionStarted, new() { ["provider_session_id"] = id, ["resume"] = cursor.DeepClone() });
        foreach (var entry in Entries)
        {
            Complete(entry.Time);
            if (entry.User)
            {
                Close(entry.Time);
                open = $"imported-turn-{++turn}";
                Emit(entry.Time, entry.Kind, entry.Data);
                Emit(entry.Time, AgentKind.TurnStarted, new() { ["turn_id"] = open });
            }
            else if (entry.End is { } end)
            {
                Emit(entry.Time, AgentKind.ItemStarted, entry.Data);
                ending.Enqueue(entry, (end, ++order));
            }
            else
            {
                if (entry.Kind == AgentKind.PlanUpdated) entry.Data["turn_id"] = open;
                Emit(entry.Time, entry.Kind, entry.Data);
            }
        }
        Close(updated);
        return session;
    }
}
