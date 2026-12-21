using System.Text.Json.Nodes;

namespace Tcode.Host;

public sealed partial class HostRuntime : IAsyncDisposable
{
    private readonly HostContext context = new();
    private readonly CancellationTokenSource lifetime = new();
    private readonly Dictionary<(string Kind, string Type), Func<HostCall, Task<JsonObject>>> operations = [];
    private readonly Dictionary<string, Func<HostCall, Task<JsonObject?>>> topics = [];
    private readonly List<IHostModule> modules = [];
    private readonly List<Subscription> subscriptions = [];
    private readonly HashSet<Task> refreshes = [];

    public string DataDirectory { get; }
    public CancellationToken Stopping => lifetime.Token;
    public Dictionary<string, SessionState> Sessions { get; } = new(StringComparer.Ordinal);
    public Dictionary<string, JsonObject> Projects { get; } = new(StringComparer.Ordinal);
    public JsonObject Settings { get; set; } = new();
    public JsonObject Extras { get; set; } = new();
    public IProviderRuntime? Providers { get; set; }
    public ISessionDriver? SessionsDriver { get; set; }
    public IToolRuntime? Tools { get; set; }
    public IWorkspaceGit? Git { get; set; }

    public event Action? SettingsChanged;
    public event Action<HostPeer>? Disconnected;
    public event Action<HostCall>? Subscribed;
    public event Action<HostCall>? Unsubscribed;
    public event Action<SessionState, AgentEvent>? Appended;
    public event Action? StateChanged;
    public event Action<HostCall, string>? Authorizing;
    public event Action? Started;
    internal event Action? VersionCheckRequested;
    internal event Action? SpacesChanged;
    internal void NotifySpacesChanged() => SpacesChanged?.Invoke();
    internal void CheckApplicationVersion() => VersionCheckRequested?.Invoke();

    public HostRuntime(string dataDirectory)
    {
        DataDirectory = Path.GetFullPath(dataDirectory);
        ProfilePaths.CreatePrivateDirectory(DataDirectory);
    }

    public HostRuntime Register(IHostModule module)
    {
        modules.Add(module);
        module.Register(this);
        return this;
    }

    public Task StartAsync() => OnHostAsync(() =>
    {
        foreach (var session in Sessions.Values.ToArray()) SessionsDriver?.Restore(session);
        Started?.Invoke();
    });

    public void Changed() => StateChanged?.Invoke();

    public void NotifySettingsChanged()
    {
        SettingsChanged?.Invoke();
        foreach (var subscriber in subscriptions.Where(s => s.Call.Type == "settings").ToArray())
            Deliver(subscriber, Wire.Tag("settings_replaced", HostSettings.ForPeer(Settings, subscriber.Call.Peer)));
        InvalidateWhere("scope", call => call.Peer.SpaceId != null);
        Changed();
    }

    public SessionState Session(string id)
        => Sessions.TryGetValue(id, out var session) ? session
            : throw new ProtocolException("session_not_found", "The thread no longer exists.");

    public void Append(SessionState session, AgentEvent message, JsonNode? origin = null, JsonObject? author = null, long? timestamp = null)
    {
        var record = new JsonObject { ["ts"] = timestamp ?? Wire.Now, ["event"] = message.ToJson() };
        if (origin is not null) record["origin"] = origin.DeepClone();
        if (author is not null) record["author"] = author.DeepClone();
        session.Records.Add(record);
        Appended?.Invoke(session, message);
        if (Subscribers("session_events").Any(call => call.SessionId == session.Id))
            Publish("session_events", Wire.Tag("session_event", HistoryWindow.ForClient(record, session.Records.Count - 1)),
                call => call.SessionId == session.Id);
        Changed();
    }

    public void Post(Action action)
    {
        if (!lifetime.IsCancellationRequested) context.Post(_ => action(), null);
    }

    public Task OnHostAsync(Action action)
        => context.InvokeAsync(() => { action(); return Task.FromResult(true); });

    public Task OnHostAsync(Func<Task> action)
        => context.InvokeAsync(async () => { await action(); return true; });

    public Task<T> OnHostAsync<T>(Func<Task<T>> action) => context.InvokeAsync(action);
    public Task<T> OnHostAsync<T>(Func<T> action) => context.InvokeAsync(() => Task.FromResult(action()));

    public void Command(string type, Func<HostCall, Task<JsonObject>> handler)
        => operations.Add(("command", type), handler);

    public void Command(string type, Func<HostCall, JsonObject> handler)
        => Command(type, call => Task.FromResult(handler(call)));

    public void Query(string type, Func<HostCall, Task<JsonObject>> handler)
        => operations.Add(("query", type), handler);

    public void Query(string type, Func<HostCall, JsonObject> handler)
        => Query(type, call => Task.FromResult(handler(call)));

    public void Topic(string type, Func<HostCall, Task<JsonObject?>> snapshot)
        => topics.Add(type, snapshot);

    public void Topic(string type, Func<HostCall, JsonObject?> snapshot)
        => Topic(type, call => Task.FromResult(snapshot(call)));

    public Task<JsonObject> InvokeAsync(HostPeer peer, string kind, string type, JsonObject args,
        CancellationToken cancel = default, string? key = null, ulong? after = null, string? knownIndex = null)
        => context.InvokeAsync(() => InvokeCoreAsync(kind, new(peer, type, args, cancel, key, after, knownIndex)));

    internal async Task<JsonObject> InvokeCoreAsync(string kind, HostCall call)
    {
        call.Cancel.ThrowIfCancellationRequested();
        CheckAccess(call, kind);
        if (kind == "subscribe" && topics.TryGetValue(call.Type, out var snapshot))
            return await snapshot(call) ?? Wire.Unit();
        if (!operations.TryGetValue((kind, call.Type), out var operation))
            throw new ProtocolException("unknown_request", $"Unknown {kind} {call.Type}.");
        return kind == "command" ? await DeliverCommandAsync(call, operation) : await operation(call);
    }

    internal void AuthorizeOriginal(HostCall call) => CheckAccess(call, "query");

    internal void CheckAccess(HostCall call, string kind)
    {
        if (call.Peer.ViewOnly && kind == "command")
            throw new ProtocolException("view_only", "This device can only view this host.");
        if (call.Peer.SpaceId is not null)
        {
            if (call.Args["session_id"] is { } id && !call.Peer.AllowsProject(Session(id.GetValue<string>()).ProjectId)
                || call.Args["project_id"] is { } project && !call.Peer.AllowsProject(project.GetValue<string>()))
                throw new ProtocolException("out_of_scope", "This project is outside the shared space.");
        }
        Authorizing?.Invoke(call, kind);
    }

    public void Publish(string topic, JsonObject message, Func<HostCall, bool>? filter = null)
    {
        foreach (var sub in subscriptions.ToArray())
            if (sub.Call.Type == topic && (filter == null || filter(sub.Call))) Deliver(sub, message);
    }

    public void Invalidate(string topic, string? sessionId = null)
        => InvalidateWhere(topic, call => sessionId is null || (string?)call.Args["session_id"] == sessionId);

    public void InvalidateWhere(string topic, Func<HostCall, bool> filter)
    {
        foreach (var sub in subscriptions.ToArray())
            if (sub.Call.Type == topic && filter(sub.Call))
                ScheduleRefresh(sub);
    }

    private void ScheduleRefresh(Subscription sub)
    {
        if (sub.Refreshing) { sub.Dirty = true; return; }
        var refresh = RefreshAsync(sub);
        if (refresh.IsCompleted) return;
        refreshes.Add(refresh);
        _ = RemoveRefreshAsync(refresh);
    }

    private async Task RemoveRefreshAsync(Task refresh)
    {
        try { await refresh; }
        finally { refreshes.Remove(refresh); }
    }

    public IEnumerable<HostCall> Subscribers(string topic)
        => subscriptions.Where(s => s.Call.Type == topic).Select(s => s.Call).ToArray();

    private async Task RefreshAsync(Subscription sub)
    {
        sub.Refreshing = true;
        try
        {
            do
            {
                sub.Dirty = false;
                CheckAccess(sub.Call, "subscribe");
                var next = await topics[sub.Call.Type](sub.Call);
                if (!subscriptions.Contains(sub)) return;
                if (next is not null && !sub.Dirty) Deliver(sub, next);
            } while (sub.Dirty && !Stopping.IsCancellationRequested);
        }
        catch (OperationCanceledException) when (sub.Call.Cancel.IsCancellationRequested) { }
        catch (Exception error) { Console.Error.WriteLine($"Refresh {sub.Call.Type}: {error.Message}"); }
        finally { sub.Refreshing = false; }
    }

    private void Deliver(Subscription sub, JsonObject message)
    {
        try { CheckAccess(sub.Call, "subscribe"); }
        catch (ProtocolException) { return; }
        sub.Send(message);
    }

    public IDisposable Subscribe(HostCall call, Action<JsonObject> send)
        => Subscribe(call, send, loading: false);

    internal Subscription Subscribe(HostCall call, Action<JsonObject> send, bool loading)
    {
        CheckAccess(call, "subscribe");
        if (!topics.ContainsKey(call.Type)) throw new ProtocolException("unknown_topic", $"Unknown topic {call.Type}.");
        var sub = new Subscription(this, call, send) { Refreshing = loading };
        subscriptions.Add(sub);
        try { Subscribed?.Invoke(call); }
        catch { sub.Dispose(); throw; }
        return sub;
    }

    public void Disconnect(HostPeer peer)
    {
        foreach (var sub in subscriptions.Where(s => s.Call.Peer.Id == peer.Id).ToArray()) sub.Dispose();
        Disconnected?.Invoke(peer);
    }

    internal sealed class Subscription(HostRuntime host, HostCall call, Action<JsonObject> send) : IDisposable
    {
        public HostCall Call => call;
        public bool Refreshing { get; set; }
        public bool Dirty { get; set; }
        public void Send(JsonObject message) => send(message);

        internal void SnapshotSent()
        {
            Refreshing = false;
            if (Dirty && host.subscriptions.Contains(this)) host.ScheduleRefresh(this);
        }

        public void Dispose()
        {
            if (host.subscriptions.Remove(this)) host.Unsubscribed?.Invoke(call);
        }
    }

    public async ValueTask DisposeAsync()
    {
        await lifetime.CancelAsync();
        await OnHostAsync(async () =>
        {
            foreach (var sub in subscriptions.ToArray()) sub.Dispose();
            await Task.WhenAll(refreshes.ToArray());
            foreach (var module in modules.AsEnumerable().Reverse())
            {
                if (module is IAsyncDisposable asyncDisposable) await asyncDisposable.DisposeAsync();
                else if (module is IDisposable disposable) disposable.Dispose();
            }
        });
        await context.DisposeAsync();
        secretLock.Dispose();
        lifetime.Dispose();
    }
}
