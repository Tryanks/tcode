using System.Text.Json.Nodes;

namespace Tcode;

internal sealed class ApprovalAttention
{
    private HashSet<string> waiting = [];

    internal bool Pending(string id) => waiting.Contains(id);

    internal string[] Update(Replica replica, bool away)
    {
        var next = new HashSet<string>();
        if (replica.Activity is JsonObject activity)
            foreach (var (id, state) in activity)
                if (replica.Sessions.ContainsKey(id) && state?["waiting_for_approval"] is JsonValue value &&
                    value.TryGetValue<bool>(out var pending) && pending) next.Add(id);
        string[] started = away ? next.Except(waiting).ToArray() : [];
        waiting = next;
        return started;
    }
}
