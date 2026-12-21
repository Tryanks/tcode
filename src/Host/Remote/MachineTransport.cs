using System.Collections.Concurrent;
using System.Text.Json;
using System.Text.Json.Nodes;
using Tcode.Remote;
using static Tcode.Remote.RemoteProtocol;

namespace Tcode.Host;

internal sealed partial class RemoteListener
{
    private const int MaxMessage = 16 * 1024 * 1024;
    private readonly ConcurrentDictionary<string, Lazy<Task<IrohLink>>> outbound = new();

    internal void WakeGroup()
    {
        try { groupWake.Release(); }
        catch (SemaphoreFullException) { }
    }

    internal async Task<(JsonObject Reply, NetworkPath Path)> ExchangeAsync(DialTarget target, JsonObject line, CancellationToken cancel)
    {
        using var budget = CancellationTokenSource.CreateLinkedTokenSource(lifetime.Token, cancel);
        budget.CancelAfter(TimeSpan.FromSeconds(15));
        var stop = budget.Token;
        using var link = await Network.ConnectAsync(Endpoint, target, IrohEndpoint.Group, stop).ConfigureAwait(false);
        using var stream = await link.OpenAsync(stop).ConfigureAwait(false);
        await WriteAsync(stream, line, stop, GroupLimit).ConfigureAwait(false);
        await stream.FinishAsync(stop).ConfigureAwait(false);
        var reply = await ReadMessageAsync(stream, stop, GroupLimit, 5).ConfigureAwait(false);
        return (reply, link.Path);
    }

    internal async Task InformAsync(DialTarget peer, JsonObject message, CancellationToken cancel)
    {
        try
        {
            var (reply, path) = await ExchangeAsync(peer, message, cancel).ConfigureAwait(false);
            if ((string?)reply["type"] != "sync" || reply["state"] is not JsonObject theirs) return;
            await host.OnHostAsync(() => owner.EditAsync(this, next =>
            {
                next.Absorb(peer.Id, theirs, path);
                return true;
            }, cancel)).ConfigureAwait(false);
        }
        catch (OperationCanceledException) when (!cancel.IsCancellationRequested)
        { Trace("machine sync", new TimeoutException("Machine did not answer.")); }
        catch (Exception error) when (error is not OperationCanceledException) { Trace("machine sync", error); }
    }

    private async Task GroupLoopAsync(CancellationToken cancel)
    {
        while (!cancel.IsCancellationRequested)
        {
            var work = await host.OnHostAsync(() =>
            {
                var state = owner.Registry;
                return state?.Group == null ? null
                    : state.OtherMachines().Select(peer => (Target: RemoteRegistry.Target(peer), Message: state.GroupLine())).ToList();
            });
            if (work != null)
                await Parallel.ForEachAsync(work, new ParallelOptions { CancellationToken = cancel, MaxDegreeOfParallelism = 4 },
                    async (item, ct) => await InformAsync(item.Target, item.Message, ct));
            await groupWake.WaitAsync(TimeSpan.FromSeconds(30), cancel);
        }
    }

    private void DropMachine(string id, Lazy<Task<IrohLink>>? known = null)
    {
        if (!outbound.TryGetValue(id, out var current) || known != null && current != known ||
            !outbound.TryRemove(new KeyValuePair<string, Lazy<Task<IrohLink>>>(id, current)) || !current.IsValueCreated) return;
        _ = current.Value.ContinueWith(t => t.Result.Dispose(), CancellationToken.None,
            TaskContinuationOptions.OnlyOnRanToCompletion | TaskContinuationOptions.ExecuteSynchronously, TaskScheduler.Default);
    }

    private async Task<IrohLink> MachineLinkAsync(DialTarget peer)
    {
        using var dial = Timeout(lifetime.Token, 20);
        return await Network.ConnectAsync(Endpoint, peer, IrohEndpoint.Main, dial.Token).ConfigureAwait(false);
    }

    private static async Task<IrohLink> AwaitLinkAsync(Task<IrohLink> dial, JsonObject request, CancellationToken stop)
    {
        if ((string?)request["type"] != "control" || (string?)request["content"]?["tool"] != "control_thread")
            return await dial.WaitAsync(stop).ConfigureAwait(false);
        using var probe = Timeout(stop);
        try { return await dial.WaitAsync(probe.Token).ConfigureAwait(false); }
        catch (OperationCanceledException) when (probe.IsCancellationRequested && !stop.IsCancellationRequested)
        {
            throw new ProtocolException("machine_unreachable", "The machine has not connected yet.");
        }
    }

    internal async Task<(JsonObject Result, NetworkPath Path)> SendAsync(DialTarget peer, JsonObject request,
        CancellationToken cancel)
    {
        using var budget = CancellationTokenSource.CreateLinkedTokenSource(cancel, lifetime.Token);
        budget.CancelAfter(TimeSpan.FromSeconds(120));
        var stop = budget.Token;
        if (outbound.TryGetValue(peer.Id, out var prior) && prior.IsValueCreated && prior.Value.IsCompleted &&
            !prior.Value.IsCompletedSuccessfully) DropMachine(peer.Id, prior);
        var slot = outbound.GetOrAdd(peer.Id, _ => new Lazy<Task<IrohLink>>(() => MachineLinkAsync(peer)));
        try
        {
            var link = await AwaitLinkAsync(slot.Value, request, stop).ConfigureAwait(false);
            JsonObject reply;
            int offered = ProtocolVersion.Current;
            while (true)
            {
                using var stream = await link.OpenAsync(stop).ConfigureAwait(false);
                await WriteAsync(stream, ProtocolVersion.Header("machine", offered), stop).ConfigureAwait(false);
                await WriteAsync(stream, request, stop, MaxMessage).ConfigureAwait(false);
                await stream.FinishAsync(stop).ConfigureAwait(false);
                reply = await ReadMessageAsync(stream, stop, MaxMessage, 120).ConfigureAwait(false);
                // Never replay a machine operation on a timeout or an application error.
                offered = ProtocolVersion.LegacyMachineVersion(reply, offered);
                if (offered == 0) break;
            }
            if ((string?)reply["type"] is "hello_rejected" or "refused")
                throw new ProtocolException("not_member", "The remote machine has not admitted this machine.");
            if ((string?)reply["type"] != "machine_reply" || reply["result"] is not JsonObject result)
                throw new ProtocolException("unexpected_reply", "Unexpected machine reply.");
            if (result["Err"] is JsonObject reason)
                throw new ProtocolException(reason.String("code"), reason.String("message"));
            return (result["Ok"]?.AsObject() ?? throw new InvalidDataException("Missing machine response."), link.Path);
        }
        catch (Exception e) when (e is IOException or InvalidDataException or TimeoutException or ObjectDisposedException
            || e is OperationCanceledException && !cancel.IsCancellationRequested)
        {
            DropMachine(peer.Id, slot);
            throw new ProtocolException("machine_unreachable", e.Message);
        }
    }

    private async Task ServeMachineAsync(HostPeer peer, BufferedStream input, IrohStream stream, JsonObject header,
        CancellationToken cancel)
    {
        await machineSlots.WaitAsync(cancel);
        try
        {
            var result = new JsonObject();
            try
            {
                var request = await ReadMessageAsync(input, cancel, MaxMessage, 30);
                if (!ProtocolVersion.Accept(header, out _))
                    throw new ProtocolException("protocol_mismatch", $"This machine speaks protocol {Wire.Version}.");
                var response = await host.OnHostAsync(async () =>
                {
                    if (!owner.Access.Current(peer) || owner.Registry == null)
                        throw new ProtocolException("not_member", "Unknown group machine.");
                    switch (request.Required("type"))
                    {
                        case "ping" or "callback" or "report_taken": break;
                        case "control" when !owner.Registry.AcceptThreads:
                            throw new ProtocolException("machine_refuses", "This machine is not accepting remote threads.");
                        case "control": break;
                        default:
                            if (!owner.Registry.AcceptProjects)
                                throw new ProtocolException("machine_refuses", "This machine is not accepting projects.");
                            break;
                    }
                    return await host.InvokeAsync(peer, "query", "machine", request, cancel);
                });
                if ((string?)response["type"] != "machine" || response["content"] is not JsonObject value)
                    throw new ProtocolException("unexpected_reply", "Missing machine response.");
                result["Ok"] = value.DeepClone();
            }
            catch (ProtocolException e) { result["Err"] = e.ToJson(); }
            catch (Exception e) when (e is InvalidDataException or InvalidOperationException or JsonException or FormatException)
            { result["Err"] = new ProtocolException("decode_error", e.Message).ToJson(); }
            await FinishAsync(stream, new JsonObject { ["type"] = "machine_reply", ["result"] = result, ["version"] = ProtocolVersion.Description() }, cancel, MaxMessage);
        }
        finally { machineSlots.Release(); }
    }
}
