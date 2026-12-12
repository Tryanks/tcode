#if !TCODE_BROWSER
using System.Collections.Concurrent;
using System.Text.Json.Nodes;
using System.Threading.Channels;

namespace Tcode;

internal sealed partial class Connection
{
    private readonly ConcurrentDictionary<long, Channel<JsonNode>> originals = new();

    private async Task HandleOriginalAsync(JsonNode content)
    {
        if (content["id"] is not { } id || !originals.TryGetValue((long)id, out var blocks)) return;
        if (content["error"] is { } error)
            blocks.Writer.TryComplete(new IOException(error.ToString()));
        else if ((bool?)content["complete"] == true)
            blocks.Writer.TryComplete();
        else if (content["block"] != null || content["metadata"] != null)
        {
            try { await blocks.Writer.WriteAsync(content, lifetime.Token).ConfigureAwait(false); }
            catch (ChannelClosedException) { }
        }
    }

    internal async Task CopyOriginalAsync(JsonNode target, Stream destination, CancellationToken cancel, Action<ImageTransferProgress>? progress = null)
    {
        using var linked = CancellationTokenSource.CreateLinkedTokenSource(cancel, lifetime.Token);
        var token = linked.Token;
        token.ThrowIfCancellationRequested();
        var id = Interlocked.Increment(ref nextRequest);
        var blocks = Channel.CreateBounded<JsonNode>(4);
        originals[id] = blocks;
        var requested = false;
        var finished = false;
        try
        {
            await WriteMessageAsync(new JsonObject { ["id"] = id, ["original"] = target.DeepClone() }, token).ConfigureAwait(false);
            requested = true;
            ImageTransferProgress status = default;
            await foreach (var packet in blocks.Reader.ReadAllAsync(token).ConfigureAwait(false))
            {
                if (packet["metadata"] is { } metadata)
                {
                    var dimensions = metadata["dimensions"] as JsonArray;
                    status = new(0, (long?)metadata["len"], dimensions?.Count == 2
                        ? new Fuju.Size((int)dimensions[0]!, (int)dimensions[1]!) : null, (string?)metadata["mime"]);
                }
                else
                {
                    var bytes = Convert.FromBase64String((string)packet["block"]!);
                    status = status.Receive(bytes.Length);
                    await destination.WriteAsync(bytes, token).ConfigureAwait(false);
                }
                progress?.Invoke(status);
            }
            status.VerifyComplete();
            finished = true;
        }
        finally
        {
            originals.TryRemove(id, out _);
            blocks.Writer.TryComplete();
            if (requested && !finished && !lifetime.IsCancellationRequested)
            {
                try { await WriteMessageAsync(new JsonObject { ["id"] = id, ["cancel_original"] = true }, lifetime.Token).ConfigureAwait(false); }
                catch (IOException) { }
            }
        }
    }
}
#endif
