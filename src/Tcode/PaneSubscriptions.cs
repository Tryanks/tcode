using System.Text.Json.Nodes;

namespace Tcode;

// All panes on a machine share one host connection. Only the first subscriber
// starts a host topic and only the last one stops it.
internal sealed class PaneSubscriptions
{
    internal sealed record Topic(string Type, JsonObject? Content)
    {
        internal static string Key(string type, JsonObject? content) => type + ":" + content?.ToJsonString();
    }

    private readonly Dictionary<string, (Topic Topic, HashSet<object> Owners)> topics = new();

    internal bool Start(object owner, string type, JsonObject? content)
    {
        var key = Topic.Key(type, content);
        if (topics.TryGetValue(key, out var entry))
        {
            entry.Owners.Add(owner);
            return false;
        }
        topics.Add(key, (new Topic(type, content?.DeepClone().AsObject()), [owner]));
        return true;
    }

    internal bool Stop(object owner, string type, JsonObject? content)
    {
        var key = Topic.Key(type, content);
        if (!topics.TryGetValue(key, out var entry) || !entry.Owners.Remove(owner) || entry.Owners.Count > 0) return false;
        return topics.Remove(key);
    }

    internal bool Contains(object owner, string type, JsonObject? content) =>
        topics.TryGetValue(Topic.Key(type, content), out var entry) && entry.Owners.Contains(owner);

    internal Topic[] Watched(object? owner = null) => topics.Values.Where(entry => owner == null || entry.Owners.Contains(owner))
        .Select(entry => entry.Topic).ToArray();

    internal Topic[] RemoveSession(string id)
    {
        var removed = topics.Values.Select(entry => entry.Topic)
            .Where(topic => (string?)topic.Content?["session_id"] == id).ToArray();
        foreach (var topic in removed) topics.Remove(Topic.Key(topic.Type, topic.Content));
        return removed;
    }

    internal void Clear() => topics.Clear();
}
