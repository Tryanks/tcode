using System.Diagnostics;
using System.Text.Json.Nodes;
using Fuju;

namespace Tcode;

public sealed partial class Workspace
{
    private Connection? ownedConnection;
    private Connection? connection => paneOwner?.connection ?? ownedConnection;
    private readonly HashSet<string> paneTopics = new();
    private readonly Dictionary<string, int> topicOwners = new();
    private readonly Dictionary<string, (string Type, JsonObject? Content)> watchedTopics = new();
    private int failures;
    private long connectedAt;
    private bool reconnectScheduled;

    private bool Current(Connection current) => connection == current && !Unmounted.IsCancellationRequested;

    private async Task Connect()
    {
        if (Unmounted.IsCancellationRequested) return;
        var old = connection;
        var current = new Connection();
        ownedConnection = current;
        Online = false;
        Error = "";
        reconnectScheduled = false;
        connectedAt = 0;
        bool restore = old != null && Scope != null;
        try
        {
            if (old != null) await old.DisposeAsync().ConfigureAwait(false);
            if (Unmounted.IsCancellationRequested || connection != current)
            {
                await current.DisposeAsync().ConfigureAwait(false);
                return;
            }
            await current.StartAsync(hostId.Length > 0 ? hostId : null,
                envelope => window.Post(() =>
                {
                    if (!Current(current)) return;
                    if (restore && (string?)envelope["event"]?["type"] == "scope_snapshot")
                    {
                        restore = false;
                        var scope = envelope["event"]?["content"];
                        if (!JsonNode.DeepEquals(Scope, scope?["scope"]) ||
                            replica.ViewOnly != ((bool?)scope?["view_only"] ?? false))
                        {
                            watchedTopics.Clear();
                            topicOwners.Clear();
                            paneTopics.Clear();
                        }
                        Receive(envelope);
                        foreach (var (type, fields) in watchedTopics.Values.ToArray())
                            _ = Request("subscribe", type, fields, type == "session_events" ? PaneCursor((string?)fields?["session_id"]) : null);
                    }
                    else Receive(envelope);
                }),
                error => window.Post(() => Disconnected(current, error)),
                error => window.Post(() => { if (Current(current)) Error = error; })).ConfigureAwait(false);
            window.Post(() =>
            {
                if (!Current(current) || current.Closed) return;
                Online = true;
                connectedAt = Stopwatch.GetTimestamp();
                Subscribe("scope");
            });
        }
        catch (Exception error)
        {
            window.Post(() => Disconnected(current, error.Message));
        }
    }

    private void Disconnected(Connection current, string error)
    {
        if (!Current(current)) return;
        Online = false;
        Error = error;
        if (reconnectScheduled || !current.CanRetry || IsLocalHost) return;
        reconnectScheduled = true;
        if (connectedAt != 0 && Stopwatch.GetElapsedTime(connectedAt) >= TimeSpan.FromSeconds(30)) failures = 0;
        int seconds = Math.Min(30, 1 << Math.Min(failures, 5));
        failures = Math.Min(5, failures + 1);
        _ = RetryAfter(current, TimeSpan.FromSeconds(seconds * (0.8 + Random.Shared.NextDouble() * 0.4)));
    }

    private async Task RetryAfter(Connection current, TimeSpan delay)
    {
        try { await Task.Delay(delay, Unmounted).ConfigureAwait(false); }
        catch (OperationCanceledException) { return; }
        window.Post(() => { if (Current(current) && !Online) _ = Connect(); });
    }

    private async Task<JsonNode?> Request(string kind, string type, JsonNode? content, long? after = null)
    {
        var current = connection;
        if (current == null || !Online) return null;
        try { return await current.RequestAsync(kind, type, content, Unmounted, after).ConfigureAwait(false); }
        catch (OperationCanceledException) when (Unmounted.IsCancellationRequested || current.Closed) { return null; }
        catch (Exception error)
        {
            window.Post(() => { if (Current(current)) Error = error.Message; });
            return null;
        }
    }

    private Task<JsonNode?> Query(string type, JsonObject? content = null) => Request("query", type, content);
    private Task<JsonNode?> SendCommand(string type, JsonObject? content = null) => Request("command", type, content);
    private void Command(string type, JsonObject? content = null) => _ = SendCommand(type, content);
    private void Subscribe(string type, JsonObject? content = null)
    {
        Workspace owner = paneOwner ?? this;
        if (type is not ("scope" or "index" or "space_index" or "settings" or "providers" or "hosting" or "runtime_events"))
        {
            string key = TopicKey(type, content);
            if (!paneTopics.Add(key)) return;
            owner.watchedTopics[key] = (type, content?.DeepClone().AsObject());
            int count = owner.topicOwners.GetValueOrDefault(key) + 1;
            owner.topicOwners[key] = count;
            if (count > 1) return;
        }
        _ = owner.Request("subscribe", type, content);
    }

    private void Unsubscribe(string type, JsonObject? content = null)
    {
        Workspace owner = paneOwner ?? this;
        string key = TopicKey(type, content);
        if (!paneTopics.Remove(key)) return;
        int count = owner.topicOwners.GetValueOrDefault(key);
        if (count > 1)
        {
            owner.topicOwners[key] = count - 1;
            return;
        }
        owner.topicOwners.Remove(key);
        owner.watchedTopics.Remove(key);
        _ = owner.Request("unsubscribe", type, content);
    }

    private static string TopicKey(string type, JsonObject? fields) => type + ":" + fields?.ToJsonString();
    private static JsonObject SessionFields(string id) => new() { ["session_id"] = id };
}
