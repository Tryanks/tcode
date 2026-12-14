using System.Text.Json.Nodes;
using static Tcode.Host.ToolValues;

namespace Tcode.Host;

internal sealed class TerminalCommandFeed : IAsyncDisposable
{
    private readonly record struct FeedKey(string Session, string Item, int Columns)
    {
        public static FeedKey From(HostCall call) => new(call.SessionId, call.Args.Required("item_id"),
            Math.Min(400, Integer(call.Args, "cols", 1, ushort.MaxValue)));

        public bool Matches(HostCall call)
            => call.SessionId == Session && Text(call.Args["item_id"]) == Item &&
               Math.Min(400, Number(call.Args["cols"])) == Columns;
    }

    private sealed class Feed
    {
        public long Revision;
        public int Opening;
        public bool Mixed;
        public TerminalFrame? Last;
        public Task? Rendering;
    }

    private readonly HostRuntime host;
    private readonly HashSet<Feed> rendering = [];
    private readonly Dictionary<FeedKey, Feed> feeds = [];
    private readonly Dictionary<string, SessionTimeline> timelines = [];

    public TerminalCommandFeed(HostRuntime host)
    {
        this.host = host;
        host.Topic("command_output", SnapshotAsync);
        host.Unsubscribed += Unsubscribed;
        host.Appended += Appended;
    }

    private string Current(FeedKey key, bool scoped)
    {
        var session = host.Session(key.Session);
        if (!timelines.TryGetValue(session.Id, out var timeline) || timeline.Count > session.Records.Count)
            timelines[session.Id] = timeline = new SessionTimeline();
        while (timeline.Count < session.Records.Count) timeline.Apply(session.Records[timeline.Count]);
        if (timeline.Last(key.Item) is { Kind: "command_execution" } item)
            return Text(item.Content["output"]) ?? "";
        throw scoped ? new ProtocolException("out_of_scope", "This item is outside the session.")
            : new ProtocolException("unknown_stored_output", "No command output is stored for this item.");
    }

    private async Task<JsonObject?> SnapshotAsync(HostCall call)
    {
        var key = FeedKey.From(call);
        if (!feeds.TryGetValue(key, out var feed)) feeds[key] = feed = new Feed();
        var revision = feed.Revision;
        feed.Opening++;
        try
        {
            var output = Current(key, call.Peer.SpaceId is not null);
            var frame = await Task.Run(() => TerminalFrame.Command(output, key.Columns), call.Cancel);
            feed.Mixed |= feed.Revision != revision || feed.Last is not null && frame.Delta(feed.Last) is not null;
            feed.Last = frame;
            return Wire.Tag("command_output_replaced", frame.Full());
        }
        finally
        {
            feed.Opening--;
            if (feed.Opening == 0 && feeds.GetValueOrDefault(key) == feed)
            {
                if (feed.Last is null || !host.Subscribers("command_output").Any(key.Matches)) Remove(key);
                else if (feed.Mixed) Schedule(key, feed);
            }
        }
    }

    private void Remove(FeedKey key)
    {
        feeds.Remove(key);
        if (!feeds.Keys.Any(k => k.Session == key.Session)) timelines.Remove(key.Session);
    }

    private void Unsubscribed(HostCall call)
    {
        if (call.Type != "command_output") return;
        var key = FeedKey.From(call);
        if (!host.Subscribers("command_output").Any(key.Matches)) Remove(key);
    }

    private void Appended(SessionState session, AgentEvent message)
    {
        if (!timelines.ContainsKey(session.Id)) return;
        var item = message.Kind switch
        {
            AgentKind.Delta when Text(message.Fields["kind"]) == "command_output" => Text(message.Fields["item_id"]),
            AgentKind.ItemStarted or AgentKind.ItemUpdated or AgentKind.ItemCompleted => Text(message.Fields["id"]),
            _ => null
        };
        if (item is null) return;
        foreach (var (key, feed) in feeds)
        {
            if (key.Session != session.Id || key.Item != item) continue;
            feed.Revision++;
            Schedule(key, feed);
        }
    }

    private void Schedule(FeedKey key, Feed feed)
    {
        if (feed.Opening > 0 || !rendering.Add(feed)) return;
        feed.Rendering = PushAsync(key, feed);
    }

    private async Task PushAsync(FeedKey key, Feed feed)
    {
        try
        {
            while (!host.Stopping.IsCancellationRequested)
            {
                await Task.Delay(100, host.Stopping);
                if (feeds.GetValueOrDefault(key) != feed || feed.Opening > 0) return;
                var revision = feed.Revision;
                var output = Current(key, false);
                var frame = await Task.Run(() => TerminalFrame.Command(output, key.Columns), host.Stopping);
                if (feeds.GetValueOrDefault(key) != feed || feed.Opening > 0) return;
                if (feed.Last is null || feed.Mixed)
                    host.Publish("command_output", Wire.Tag("command_output_replaced", frame.Full()), key.Matches);
                else if (frame.Delta(feed.Last) is JsonObject delta)
                    host.Publish("command_output", Wire.Tag("command_output_delta", delta), key.Matches);
                feed.Last = frame;
                feed.Mixed = false;
                if (feed.Revision == revision) return;
            }
        }
        catch (OperationCanceledException) when (host.Stopping.IsCancellationRequested) { }
        catch (ProtocolException error) when (error.Code is "session_not_found" or "unknown_stored_output")
        {
            if (feeds.GetValueOrDefault(key) == feed) Remove(key);
        }
        catch (Exception error)
        {
            host.Notify("error", Wire.Tag("external", error.Message), key.Session);
        }
        finally { rendering.Remove(feed); }
    }

    public async ValueTask DisposeAsync()
    {
        host.Appended -= Appended;
        host.Unsubscribed -= Unsubscribed;
        var pending = rendering.Select(f => f.Rendering!).ToArray();
        feeds.Clear();
        timelines.Clear();
        await Task.WhenAll(pending);
    }
}
