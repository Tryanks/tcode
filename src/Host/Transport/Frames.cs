using System.Buffers;
using System.IO.Pipelines;
using System.Runtime.CompilerServices;
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;

namespace Tcode.Host;

internal static class Frames
{
    internal const int MaxBytes = 16 * 1024 * 1024;

    internal static async IAsyncEnumerable<JsonObject> ReadAsync(Stream input,
        [EnumeratorCancellation] CancellationToken cancel)
    {
        var reader = PipeReader.Create(input, new(leaveOpen: true));
        try
        {
            while (true)
            {
                var result = await reader.ReadAsync(cancel).ConfigureAwait(false);
                var data = result.Buffer;
                while (data.PositionOf((byte)'\n') is { } end)
                {
                    var line = data.Slice(0, end);
                    data = data.Slice(data.GetPosition(1, end));
                    if (!line.IsEmpty) yield return Parse(line);
                }
                if (data.Length > MaxBytes) throw new InvalidDataException("Tcode message exceeds 16 MiB.");
                if (result.IsCompleted)
                {
                    if (!data.IsEmpty) yield return Parse(data);
                    reader.AdvanceTo(data.End);
                    yield break;
                }
                reader.AdvanceTo(data.Start, data.End);
            }
        }
        finally { await reader.CompleteAsync().ConfigureAwait(false); }
    }

    private static JsonObject Parse(ReadOnlySequence<byte> line)
    {
        if (line.Length > MaxBytes) throw new InvalidDataException("Tcode message exceeds 16 MiB.");
        var reader = new Utf8JsonReader(line, new JsonReaderOptions { MaxDepth = 128 });
        var message = JsonNode.Parse(ref reader) as JsonObject;
        if (message is null || reader.Read()) throw new InvalidDataException("Expected one JSON object.");
        return message;
    }

    internal static byte[] Encode(JsonObject message)
    {
        var bytes = Encoding.UTF8.GetBytes(message.ToJsonString() + "\n");
        if (bytes.Length > MaxBytes + 1)
            throw new ProtocolException("message_too_large", "Tcode message exceeds 16 MiB.");
        return bytes;
    }
}
