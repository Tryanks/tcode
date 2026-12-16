using System.Collections.Concurrent;
using System.Text.Json.Nodes;

namespace Tcode;

internal sealed partial class Connection : IAsyncDisposable
{
    private readonly CancellationTokenSource lifetime = new();
    private readonly ConcurrentDictionary<long, TaskCompletionSource<JsonNode?>> pending = new();
    private readonly ConcurrentDictionary<long, byte> subscriptions = new();
    private readonly SemaphoreSlim writer = new(1, 1);
    private readonly SemaphoreSlim startup = new(1, 1);
    private Task? pump;
    private long nextRequest;
    private string machine = "local";
    internal Action? MachinesChanged { get; init; }
    internal Pairing? PendingPair { get; init; }
    internal Connection(Delivery? deferred = null)
    {
        ownsDelivery = deferred == null;
        delivery = deferred ?? new Delivery();
    }
    private readonly bool ownsDelivery;
    private readonly Delivery delivery;
    private int disposed;
    private readonly TaskCompletionSource stopped = new(TaskCreationOptions.RunContinuationsAsynchronously);
    private string? transportPath;
    internal string? Path => Volatile.Read(ref transportPath);
    internal Action<Connection, MachineRoute>? RouteChanged { get; init; }
    private bool available = !OperatingSystem.IsAndroid() && !OperatingSystem.IsIOS();
    internal bool Available => Volatile.Read(ref available);
    private int failed;
    internal bool Closed => Volatile.Read(ref failed) != 0 || lifetime.IsCancellationRequested;
    internal bool CanRetry { get; private set; } = true;
    internal bool HeartbeatExpired { get; private set; }

    internal async Task ProbeAsync(TimeSpan limit)
    {
        using var timeout = CancellationTokenSource.CreateLinkedTokenSource(lifetime.Token);
        timeout.CancelAfter(limit);
        await RequestCoreAsync("query", "ping", null, timeout.Token, null, null).ConfigureAwait(false);
    }

    private static JsonObject Tagged(string type, JsonNode? content = null)
    {
        var message = new JsonObject { ["type"] = type };
        if (content != null) message["content"] = content.DeepClone();
        return message;
    }

    internal async Task StartAsync(string? hostId, Action<JsonNode> onEvent, Action<string> onError,
        Action<string>? onDeliveryError = null, Action<bool>? onAvailability = null)
    {
        await startup.WaitAsync(lifetime.Token).ConfigureAwait(false);
        try
        {
            ObjectDisposedException.ThrowIf(Volatile.Read(ref disposed) != 0, this);
            if (pump != null) throw new InvalidOperationException("Connection already started.");
            machine = string.IsNullOrEmpty(hostId) ? "local" : hostId;
            transportPath = OperatingSystem.IsBrowser() ? "browser" :
                hostId == null && !OperatingSystem.IsAndroid() && !OperatingSystem.IsIOS() ? "local" : null;
            await OpenAsync(hostId, lifetime.Token).ConfigureAwait(false);
            lifetime.Token.ThrowIfCancellationRequested();
            pump = ReadLoopAsync(onEvent, onError, onAvailability);
#if !TCODE_BROWSER
            if (remote != null) heartbeat = HeartbeatAsync(onError, lifetime.Token);
#endif
#if TCODE_DESKTOP
            if (machine == "local" && DesktopMain.Options.TakeBrowserRequest() is { } web && hostProcess == null)
            {
                try { await RequestCoreAsync("command", "configure_browser", web, lifetime.Token, null, null).ConfigureAwait(false); }
                catch (Rejected error) { onDeliveryError?.Invoke(error.Message); }
            }
#endif
            await delivery.Attach(this, onDeliveryError).ConfigureAwait(false);
        }
        finally { startup.Release(); }
    }

    internal async Task<JsonNode?> RequestAsync(string kind, string type, JsonNode? content,
        CancellationToken cancel = default, long? after = null, string? knownIndex = null)
    {
        if (kind == "command")
        {
            using var owner = ownsDelivery ? CancellationTokenSource.CreateLinkedTokenSource(cancel, lifetime.Token) : null;
            return await delivery.Send(machine, type, content, owner?.Token ?? cancel).ConfigureAwait(false);
        }
        return await RequestCoreAsync(kind, type, content, cancel, after, null, knownIndex).ConfigureAwait(false);
    }

    internal sealed class Rejected(string? code, string message) : IOException(message)
    {
        internal string? Code { get; } = code;
    }

    private async Task<JsonNode?> RequestCoreAsync(string kind, string type, JsonNode? content,
        CancellationToken cancel, long? after, string? savedKey, string? knownIndex = null)
    {
        using var linked = CancellationTokenSource.CreateLinkedTokenSource(cancel, lifetime.Token);
        var token = linked.Token;
        token.ThrowIfCancellationRequested();
        var id = Interlocked.Increment(ref nextRequest);
        JsonObject payload = Tagged(type, content);
        if (kind is "subscribe" or "unsubscribe")
            payload = new JsonObject { ["topic"] = payload, ["after"] = after };
        if (knownIndex != null && kind == "subscribe" && type is "index" or "space_index")
            payload["known_index"] = knownIndex;
        var request = new JsonObject { ["id"] = id, ["payload"] = Tagged(kind, payload) };
        var key = kind == "command" ? savedKey ?? Guid.NewGuid().ToString("N") : null;
        if (key != null) request["key"] = key;
        var waiter = new TaskCompletionSource<JsonNode?>(TaskCreationOptions.RunContinuationsAsynchronously);
        pending[id] = waiter;
        if (kind == "subscribe") subscriptions[id] = 0;
        try
        {
            await WriteMessageAsync(request, token).ConfigureAwait(false);
            if (type == "write_upload" && (long?)content?["offset"] == 0)
                MobileDiagnostics.Record("attachment-first-write-flushed");
            var acknowledged = false;
            try
            {
                var result = await waiter.Task.WaitAsync(token).ConfigureAwait(false);
                acknowledged = true;
                return result;
            }
            catch (Rejected)
            {
                acknowledged = true;
                throw;
            }
            finally
            {
                if (acknowledged && savedKey != null)
                    await OutboxAsync(new() { ["op"] = "retire", ["key"] = key }, CancellationToken.None).ConfigureAwait(false);
            }
        }
        finally
        {
            pending.TryRemove(id, out _);
            subscriptions.TryRemove(id, out _);
        }
    }

    private async Task WriteMessageAsync(JsonObject request, CancellationToken token)
    {
        await writer.WaitAsync(token).ConfigureAwait(false);
        try
        {
            if (Closed) throw new OperationCanceledException(lifetime.Token);
            await WriteAsync(request.ToJsonString(), token).ConfigureAwait(false);
        }
        finally { writer.Release(); }
    }

    private async Task ReadLoopAsync(Action<JsonNode> onEvent, Action<string> onError, Action<bool>? onAvailability)
    {
        try
        {
            while (await ReadAsync(lifetime.Token).ConfigureAwait(false) is { } line)
            {
                var message = JsonNode.Parse(line);
                var content = message?["content"];
                if (content == null) throw new InvalidDataException("Missing host message content.");
                var kind = (string?)message?["type"];
                if (kind == "connection_path")
                {
                    Volatile.Write(ref transportPath, (string?)content["path"]);
                    if ((bool?)content["online"] is { } online && online != Available)
                    {
                        Volatile.Write(ref available, online);
                        onAvailability?.Invoke(online);
                    }
                    continue;
                }
                if (kind == "original")
                {
                    await HandleOriginalAsync(content).ConfigureAwait(false);
                    continue;
                }
                if (kind == "event")
                {
#if !TCODE_BROWSER
                    if (remote != null && (string?)content["event"]?["type"] == "scope_snapshot")
                        devices?.ObserveScope(remote, content["event"]?["content"]?["scope"]);
#endif
                    onEvent(content);
                    if (content["request_id"] is { } request &&
                        subscriptions.ContainsKey((long)request) && pending.TryRemove((long)request, out var subscription))
                        subscription.TrySetResult(Tagged("unit"));
                    continue;
                }
                if (kind is not ("ack" or "query_result")) continue;
                if (content["id"] is not { } id || !pending.TryRemove((long)id, out var waiter)) continue;
                if (content["result"]?["Err"] is { } error)
                    waiter.TrySetException(new Rejected((string?)error["code"], (string?)error["message"] ?? error.ToString()));
                else if (content["result"] is JsonObject result && result.TryGetPropertyValue("Ok", out var value))
                    waiter.TrySetResult(value);
                else waiter.TrySetException(new InvalidDataException("Invalid host response."));
            }
            if (!lifetime.IsCancellationRequested) throw new EndOfStreamException("Host connection closed.");
        }
        catch (Exception error)
        {
            await FailAsync(error, onError).ConfigureAwait(false);
        }
        finally
        {
            Volatile.Write(ref available, false);
            Volatile.Write(ref transportPath, null);
            await lifetime.CancelAsync().ConfigureAwait(false);
        }
    }

    private async Task FailAsync(Exception error, Action<string> onError)
    {
        if (lifetime.IsCancellationRequested || Interlocked.Exchange(ref failed, 1) != 0) return;
        Volatile.Write(ref available, false);
        Volatile.Write(ref transportPath, null);
        foreach (var waiter in pending.Values) waiter.TrySetException(error);
        if (!CanRetry || machine == "local") delivery.RejectAwaiting(error);
        await lifetime.CancelAsync().ConfigureAwait(false);
        onError(error.Message);
    }

    public async ValueTask DisposeAsync()
    {
        if (Interlocked.Exchange(ref disposed, 1) != 0)
        {
            await stopped.Task.ConfigureAwait(false);
            return;
        }
        try
        {
            await lifetime.CancelAsync().ConfigureAwait(false);
            await startup.WaitAsync().ConfigureAwait(false);
            try { await CloseAsync().ConfigureAwait(false); }
            finally { startup.Release(); }
            if (pump != null) await pump.ConfigureAwait(false);
            if (ownsDelivery) await delivery.FinishAsync().ConfigureAwait(false);
            stopped.TrySetResult();
        }
        catch (Exception error)
        {
            stopped.TrySetException(error);
            throw;
        }
    }
}
