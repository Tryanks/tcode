using System.Security.Cryptography;
using System.Text;
using System.Text.Json.Nodes;

namespace Tcode.Host;

public sealed partial class HostRuntime
{
    private sealed record PendingDelivery(string Digest, TaskCompletionSource<JsonObject> Completion);
    private readonly Dictionary<string, PendingDelivery> inFlight = new(StringComparer.Ordinal);

    private static string Digest(string data)
        => Convert.ToHexStringLower(SHA256.HashData(Encoding.UTF8.GetBytes(data)));

    private async Task<JsonObject> DeliverCommandAsync(HostCall request, Func<HostCall, Task<JsonObject>> operation)
    {
        if (request.Key is null || !DeliveryPolicy.Save(request.Type))
        {
            var direct = await operation(request);
            Changed();
            return direct;
        }

        if (request.Key.Length is 0 or > 256) throw new ProtocolException("invalid_key", "Invalid command delivery key.");
        var owner = new JsonArray(request.Peer.DeviceId, request.Peer.SpaceId, request.Peer.MachineId, request.Key);
        var key = Digest(owner.ToJsonString());
        var digest = Digest(Wire.Tag(request.Type, request.Args).ToJsonString());
        if (inFlight.TryGetValue(key, out var pending))
        {
            Match(pending.Digest);
            return (JsonObject)(await pending.Completion.Task.WaitAsync(request.Cancel)).DeepClone();
        }
        if (Extras["receipts"]?[key] is JsonObject previous)
        {
            Match((string?)previous["digest"]);
            await FlushAsync(request.Cancel);
            return (JsonObject)previous["response"]!.DeepClone();
        }

        var done = new TaskCompletionSource<JsonObject>(TaskCreationOptions.RunContinuationsAsynchronously);
        inFlight.Add(key, new(digest, done));
        try
        {
            var response = await operation(request with { Cancel = Stopping });
            var receipts = (JsonObject)(Extras["receipts"] ??= new JsonObject());
            while (receipts.Count >= 4 * DeliveryPolicy.MaxItems) receipts.RemoveAt(0);
            receipts.Add(key, new JsonObject { ["digest"] = digest, ["response"] = response.DeepClone() });
            Changed();
            await FlushAsync(Stopping);
            done.SetResult(response);
            return response;
        }
        catch (Exception e)
        {
            done.TrySetException(e);
            _ = done.Task.Exception;
            throw;
        }
        finally { inFlight.Remove(key); }

        void Match(string? saved)
        {
            if (!string.Equals(saved, digest, StringComparison.Ordinal))
                throw new ProtocolException("key_reused", "This delivery key was already used for another command.");
        }
    }
}
