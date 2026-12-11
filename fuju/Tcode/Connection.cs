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
    private int disposed;
    private string? transportPath;
    internal string? Path => Volatile.Read(ref transportPath);
    internal bool Closed => lifetime.IsCancellationRequested;
    internal bool CanRetry { get; private set; } = true;

    private static JsonObject Tagged(string type, JsonNode? content = null)
    {
        var message = new JsonObject { ["type"] = type };
        if (content != null) message["content"] = content.DeepClone();
        return message;
    }

    internal async Task StartAsync(string? hostId, Action<JsonNode> onEvent, Action<string> onError,
        Action<string>? onDeliveryError = null)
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
            pump = ReadLoopAsync(onEvent, onError);
#if !IOS && !ANDROID
            var entries = await OutboxAsync(new() { ["op"] = "list" }, lifetime.Token).ConfigureAwait(false);
            foreach (var entry in (entries?["entries"] as JsonArray ?? []).OfType<JsonObject>())
            {
                var command = entry["command"];
                if ((string?)entry["key"] is not { Length: > 0 } key || (string?)command?["type"] is not { } type)
                    throw new InvalidDataException("Invalid saved command.");
                _ = RestoreCommandAsync(key, type, command["content"], onDeliveryError);
            }
#endif
        }
        finally { startup.Release(); }
    }

#if !IOS && !ANDROID
    private async Task RestoreCommandAsync(string key, string type, JsonNode? content, Action<string>? report)
    {
        try { await RequestCoreAsync("command", type, content, lifetime.Token, null, key).ConfigureAwait(false); }
        catch (OperationCanceledException) when (lifetime.IsCancellationRequested) { }
        catch (Exception error) { report?.Invoke(error.Message); }
    }
#endif

    internal Task<JsonNode?> RequestAsync(string kind, string type, JsonNode? content,
        CancellationToken cancel = default, long? after = null)
        => RequestCoreAsync(kind, type, content, cancel, after, null);

    private sealed class Rejected(string message) : IOException(message);

    private async Task<JsonNode?> RequestCoreAsync(string kind, string type, JsonNode? content,
        CancellationToken cancel, long? after, string? savedKey)
    {
        using var linked = CancellationTokenSource.CreateLinkedTokenSource(cancel, lifetime.Token);
        var token = linked.Token;
        token.ThrowIfCancellationRequested();
        var id = Interlocked.Increment(ref nextRequest);
        JsonObject payload = Tagged(type, content);
        if (kind is "subscribe" or "unsubscribe")
            payload = new JsonObject { ["topic"] = payload, ["after"] = after };
        var request = new JsonObject { ["id"] = id, ["payload"] = Tagged(kind, payload) };
        var key = kind == "command" ? savedKey ?? Guid.NewGuid().ToString("N") : null;
        if (key != null) request["key"] = key;
        var waiter = new TaskCompletionSource<JsonNode?>(TaskCreationOptions.RunContinuationsAsynchronously);
        pending[id] = waiter;
        if (kind == "subscribe") subscriptions[id] = 0;
        try
        {
            var stored = savedKey != null;
            await writer.WaitAsync(token).ConfigureAwait(false);
            try
            {
#if !IOS && !ANDROID
                if (key != null && !stored)
                {
                    var put = new JsonObject { ["op"] = "put", ["key"] = key, ["command"] = payload.DeepClone() };
                    var reply = await OutboxAsync(put, token).ConfigureAwait(false);
                    stored = (bool?)reply?["saved"] == true;
                }
#endif
                await WriteAsync(request.ToJsonString(), token).ConfigureAwait(false);
            }
            finally { writer.Release(); }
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
#if !IOS && !ANDROID
                if (acknowledged && stored)
                    await OutboxAsync(new() { ["op"] = "retire", ["key"] = key }, CancellationToken.None).ConfigureAwait(false);
#else
                _ = (acknowledged, stored);
#endif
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
        try { await WriteAsync(request.ToJsonString(), token).ConfigureAwait(false); }
        finally { writer.Release(); }
    }

    private async Task ReadLoopAsync(Action<JsonNode> onEvent, Action<string> onError)
    {
        try
        {
            while (await ReadAsync(lifetime.Token).ConfigureAwait(false) is { } line)
            {
                var message = JsonNode.Parse(line);
                var content = message?["content"];
                if (content == null) throw new InvalidDataException("Missing host message content.");
                var kind = (string?)message?["type"];
#if !TCODE_BROWSER
                if (kind == "connection_path")
                {
                    Volatile.Write(ref transportPath, (string?)content["path"]);
                    continue;
                }
                if (kind == "original")
                {
                    await HandleOriginalAsync(content);
                    continue;
                }
#endif
                if (kind == "event")
                {
                    onEvent(content);
                    if (content["request_id"] is { } request &&
                        subscriptions.ContainsKey((long)request) && pending.TryRemove((long)request, out var subscription))
                        subscription.TrySetResult(Tagged("unit"));
                    continue;
                }
                if (kind is not ("ack" or "query_result")) continue;
                if (content["id"] is not { } id || !pending.TryRemove((long)id, out var waiter)) continue;
                if (content["result"]?["Err"] is { } error)
                    waiter.TrySetException(new Rejected((string?)error["message"] ?? error.ToString()));
                else if (content["result"] is JsonObject result && result.TryGetPropertyValue("Ok", out var value))
                    waiter.TrySetResult(value);
                else waiter.TrySetException(new InvalidDataException("Invalid host response."));
            }
            if (!lifetime.IsCancellationRequested) throw new EndOfStreamException("Host connection closed.");
        }
        catch (Exception error)
        {
            if (!lifetime.IsCancellationRequested)
            {
                foreach (var waiter in pending.Values) waiter.TrySetException(error);
                onError(error.Message);
            }
        }
        finally
        {
            Volatile.Write(ref transportPath, null);
            await lifetime.CancelAsync();
        }
    }

    public async ValueTask DisposeAsync()
    {
        if (Interlocked.Exchange(ref disposed, 1) != 0) return;
        await lifetime.CancelAsync();
        await startup.WaitAsync().ConfigureAwait(false);
        try { await CloseAsync().ConfigureAwait(false); }
        finally { startup.Release(); }
        if (pump != null) await pump.ConfigureAwait(false);
    }
}
