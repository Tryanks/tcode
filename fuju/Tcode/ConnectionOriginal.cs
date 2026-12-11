#if !TCODE_BROWSER
using System.Collections.Concurrent;
using System.Text.Json.Nodes;
using System.Threading.Channels;

namespace Tcode;

internal sealed partial class Connection
{
    private readonly ConcurrentDictionary<long, Channel<string>> originals = new();

    private async Task HandleOriginalAsync(JsonNode content)
    {
        if (content["id"] is not { } id || !originals.TryGetValue((long)id, out var blocks)) return;
        if (content["error"] is { } error)
            blocks.Writer.TryComplete(new IOException(error.ToString()));
        else if ((bool?)content["complete"] == true)
            blocks.Writer.TryComplete();
        else if (content["block"] is { } block)
        {
            try { await blocks.Writer.WriteAsync((string)block!, lifetime.Token); }
            catch (ChannelClosedException) { }
        }
    }

    internal async Task CopyOriginalAsync(JsonNode target, Stream destination, CancellationToken cancel)
    {
        using var linked = CancellationTokenSource.CreateLinkedTokenSource(cancel, lifetime.Token);
        var token = linked.Token;
        token.ThrowIfCancellationRequested();
        var id = Interlocked.Increment(ref nextRequest);
        var blocks = Channel.CreateBounded<string>(4);
        originals[id] = blocks;
        var requested = false;
        var finished = false;
        try
        {
            await WriteMessageAsync(new JsonObject { ["id"] = id, ["original"] = target.DeepClone() }, token);
            requested = true;
            await foreach (var block in blocks.Reader.ReadAllAsync(token))
                await destination.WriteAsync(Convert.FromBase64String(block), token);
            finished = true;
        }
        finally
        {
            originals.TryRemove(id, out _);
            blocks.Writer.TryComplete();
            if (requested && !finished && !lifetime.IsCancellationRequested)
            {
                try { await WriteMessageAsync(new JsonObject { ["id"] = id, ["cancel_original"] = true }, lifetime.Token); }
                catch (IOException) { }
            }
        }
    }
}
#endif
