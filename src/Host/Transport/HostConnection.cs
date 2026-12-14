using System.Collections.Concurrent;
using System.Text.Json;
using System.Text.Json.Nodes;
using System.Threading.Channels;

namespace Tcode.Host;

public sealed partial class HostRuntime
{
    public Task ServeAsync(HostPeer peer, Stream input, Stream output, CancellationToken cancel = default)
        => new HostConnection(this, peer).RunAsync(input, output, cancel);

    public Task ServeStdioAsync(Stream input, Stream output, CancellationToken cancel = default)
        => new HostConnection(this, new HostPeer($"local:{Guid.NewGuid():N}")).RunAsync(input, output, cancel, drainOnEnd: true);
}

internal sealed class HostConnection(HostRuntime host, HostPeer peer)
{
    private readonly Dictionary<string, IDisposable> subscriptions = new(StringComparer.Ordinal);
    private readonly ConcurrentDictionary<ulong, CancellationTokenSource> originals = new();
    private readonly Channel<byte[]> outbound = Channel.CreateBounded<byte[]>(new BoundedChannelOptions(4096)
    {
        SingleReader = true,
        FullMode = BoundedChannelFullMode.Wait
    });
    private readonly CancellationTokenSource interrupted = new();
    private long queuedBytes;
    private const long QueueLimit = 64L * 1024 * 1024;

    internal async Task RunAsync(Stream input, Stream output, CancellationToken cancel, bool drainOnEnd = false, bool localPipe = false)
    {
        using var stopped = CancellationTokenSource.CreateLinkedTokenSource(host.Stopping, cancel, interrupted.Token);
        var writing = WriteLoopAsync(output, stopped.Token);
        var pending = new List<Task>();
        var complete = false;
        try
        {
            await foreach (var request in Frames.ReadAsync(input, stopped.Token).ConfigureAwait(false))
            {
                if (localPipe && request.Count == 1 && request["disconnect"] is JsonValue marker &&
                    marker.TryGetValue<bool>(out var close) && close) break;
                pending.RemoveAll(static task => task.IsCompletedSuccessfully);
                if (pending.Count >= 512) throw new InvalidDataException("Too many concurrent Tcode requests.");
                var work = HandleAsync(request, stopped.Token);
                if (!work.IsCompletedSuccessfully) pending.Add(work);
            }
            complete = drainOnEnd;
        }
        finally
        {
            try
            {
                if (!complete) await stopped.CancelAsync();
                await Task.WhenAll(pending);
            }
            finally
            {
                await host.OnHostAsync(() => host.Disconnect(peer));
                outbound.Writer.TryComplete();
                try { await writing; }
                catch (OperationCanceledException) when (stopped.IsCancellationRequested) { }
                finally
                {
                    await stopped.CancelAsync();
                    interrupted.Dispose();
                }
            }
        }
    }

    private async Task WriteLoopAsync(Stream output, CancellationToken cancel)
    {
        try
        {
            await foreach (var packet in outbound.Reader.ReadAllAsync(cancel).ConfigureAwait(false))
            {
                await output.WriteAsync(packet, cancel).ConfigureAwait(false);
                await output.FlushAsync(cancel).ConfigureAwait(false);
                Interlocked.Add(ref queuedBytes, -packet.Length);
            }
        }
        catch
        {
            await interrupted.CancelAsync();
            throw;
        }
    }

    private void Send(JsonObject envelope) => Queue(Frames.Encode(envelope));

    private void Queue(byte[] packet, Queue<byte[]>? waiting = null)
    {
        if (Interlocked.Add(ref queuedBytes, packet.Length) <= QueueLimit)
        {
            if (waiting == null && outbound.Writer.TryWrite(packet)) return;
            if (waiting is { Count: < 4096 }) { waiting.Enqueue(packet); return; }
        }
        Interlocked.Add(ref queuedBytes, -packet.Length);
        interrupted.Cancel();
    }

    private async Task HandleAsync(JsonObject message, CancellationToken cancel)
    {
        ulong id = 0;
        var response = "ack";
        try
        {
            id = message["id"]?.GetValue<ulong>() ?? throw Decode("Missing request id.");
            if (message["principal"] is not null)
                throw new ProtocolException("unauthorized", "Only the transport can assign the client identity.");
            if (message["cancel_original"]?.GetValue<bool>() == true)
            {
                if (originals.TryGetValue(id, out var transfer)) await transfer.CancelAsync();
                return;
            }
            if (message["original"] is JsonObject target)
            {
                await TransferAsync(id, target, cancel);
                return;
            }
            if (message["payload"] is not JsonObject payload) throw Decode("Missing request payload.");
            var kind = payload.Required("type");
            if (kind == "query") response = "query_result";
            if (kind is not ("command" or "query" or "subscribe" or "unsubscribe"))
                throw Decode("Unknown request payload type.");
            var content = payload["content"] as JsonObject ?? throw Decode("Missing request content.");
            var subscription = kind is "subscribe" or "unsubscribe";
            var operation = subscription ? content["topic"] as JsonObject ?? throw Decode("Missing topic.") : content;
            var type = operation.Required("type");
            var args = operation["content"] switch
            {
                null => new JsonObject(),
                JsonObject fields => fields,
                _ => throw Decode("Expected an object payload.")
            };
            var request = new HostCall(peer, type, args, cancel, (string?)message["key"],
                (ulong?)content["after"], (string?)content["known_index"]);
            JsonObject result;
            if (subscription)
            {
                await host.OnHostAsync(() => SubscribeAsync(id, kind, operation, request));
                return;
            }
            result = await host.InvokeAsync(peer, kind, type, args, cancel, request.Key);
            Reply(id, response, "Ok", result);
        }
        catch (OperationCanceledException) when (cancel.IsCancellationRequested) { }
        catch (Exception error)
        {
            var failure = Failure(error);
            Reply(id, response, "Err", failure.ToJson());
        }
    }

    private static ProtocolException Decode(string text) => new("decode_error", text);

    private static ProtocolException Failure(Exception error) => error switch
    {
        ProtocolException protocol => protocol,
        InvalidOperationException or ArgumentException or FormatException or OverflowException or JsonException
            => Decode(error.Message),
        OperationCanceledException => new("cancelled", "The operation was cancelled."),
        IOException or UnauthorizedAccessException => new("io", error.Message),
        _ => new("operation_failed", error.Message)
    };

    private void Reply(ulong id, string type, string result, JsonObject content)
        => Send(Wire.Tag(type, new JsonObject
        {
            ["id"] = id, ["result"] = new JsonObject { [result] = content.DeepClone() }
        }));

    private async Task SubscribeAsync(ulong id, string kind, JsonObject topic, HostCall call)
    {
        string key = Canonical(topic);
        if (subscriptions.Remove(key, out var previous)) previous.Dispose();
        if (kind == "unsubscribe")
        {
            Reply(id, "ack", "Ok", Wire.Unit());
            return;
        }
        // Subscribe before reading the snapshot so a concurrent append is never
        // lost. Hold live frames against the normal connection budget until the
        // matching initial event (or ack for an event-only topic) is on the wire.
        Queue<byte[]>? waiting = new();
        void SendEvent(JsonObject data, ulong? requestId)
        {
            var envelope = new JsonObject { ["topic"] = topic.DeepClone(), ["event"] = data.DeepClone() };
            if (requestId is not null) envelope["request_id"] = requestId;
            Queue(Frames.Encode(Wire.Tag("event", envelope)), requestId == null ? waiting : null);
        }

        HostRuntime.Subscription? sub = null;
        try
        {
            sub = host.Subscribe(call, data => SendEvent(data, null), loading: true);
            subscriptions.Add(key, sub);
            var snapshot = await host.InvokeCoreAsync(kind, call);
            if (!ReferenceEquals(subscriptions.GetValueOrDefault(key), sub))
            {
                Reply(id, "ack", "Ok", Wire.Unit());
                return;
            }
            // The host can revoke access while the snapshot is awaiting I/O.
            host.CheckAccess(call, "subscribe");
            if ((string?)snapshot["type"] == "unit") Reply(id, "ack", "Ok", Wire.Unit());
            else SendEvent(snapshot, id);
            while (waiting.TryDequeue(out var packet))
            {
                if (outbound.Writer.TryWrite(packet)) continue;
                Interlocked.Add(ref queuedBytes, -packet.Length);
                interrupted.Cancel();
                return;
            }
            waiting = null;
            sub.SnapshotSent();
        }
        catch
        {
            if (ReferenceEquals(subscriptions.GetValueOrDefault(key), sub)) subscriptions.Remove(key);
            sub?.Dispose();
            throw;
        }
        finally
        {
            if (waiting != null)
                foreach (var packet in waiting) Interlocked.Add(ref queuedBytes, -packet.Length);
        }
    }

    private static string Canonical(JsonNode? value) => value switch
    {
        JsonObject obj => "{" + string.Join(",", obj.OrderBy(f => f.Key, StringComparer.Ordinal)
            .Select(f => JsonValue.Create(f.Key)!.ToJsonString() + ":" + Canonical(f.Value))) + "}",
        JsonArray list => "[" + string.Join(",", list.Select(Canonical)) + "]",
        _ => value?.ToJsonString() ?? "null"
    };

    private async Task TransferAsync(ulong id, JsonObject target, CancellationToken cancel)
    {
        using var transfer = CancellationTokenSource.CreateLinkedTokenSource(cancel);
        if (!originals.TryAdd(id, transfer)) throw Decode("Duplicate original request id.");
        async Task PacketAsync(JsonObject fields)
        {
            fields["id"] = id;
            var bytes = Frames.Encode(Wire.Tag("original", fields));
            Interlocked.Add(ref queuedBytes, bytes.Length);
            await outbound.Writer.WriteAsync(bytes, transfer.Token);
        }
        try
        {
            await using var data = await host.OpenOriginalAsync(peer, target, transfer.Token);
            await PacketAsync(new()
            {
                ["metadata"] = new JsonObject
                {
                    ["len"] = data.Length, ["mime"] = data.Mime,
                    ["dimensions"] = data.Width is int w && data.Height is int h ? new JsonArray(w, h) : null
                }
            });
            var buffer = new byte[64 * 1024];
            long remaining = data.Length;
            while (remaining != 0)
            {
                int n = await data.Input.ReadAsync(buffer.AsMemory(0, (int)Math.Min(buffer.Length, remaining)), transfer.Token);
                if (n == 0) throw new EndOfStreamException("The original ended before its declared size.");
                await PacketAsync(new() { ["block"] = Convert.ToBase64String(buffer, 0, n) });
                remaining -= n;
            }
            await PacketAsync(new() { ["complete"] = true });
        }
        catch (OperationCanceledException) when (transfer.IsCancellationRequested) { }
        catch (Exception e)
        {
            if (!transfer.IsCancellationRequested) await PacketAsync(new() { ["error"] = Failure(e).ToJson() });
        }
        finally { originals.TryRemove(id, out _); }
    }
}
