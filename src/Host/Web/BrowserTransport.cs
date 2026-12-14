using System.Net.WebSockets;
using System.Text.Json.Nodes;

namespace Tcode.Host.Web;

internal sealed class BrowserTransport(WebSocket socket) : Stream
{
    private bool newline;
    private int size;

    internal async Task<JsonObject> HelloAsync(CancellationToken cancel)
    {
        var buffer = new byte[8192];
        int total = 0;
        do
        {
            if (total >= buffer.Length) throw new InvalidDataException("Browser hello is too large.");
            var packet = await socket.ReceiveAsync(buffer.AsMemory(total), cancel);
            if (packet.MessageType != WebSocketMessageType.Text) throw new InvalidDataException("Expected browser hello.");
            total += packet.Count;
            if (packet.EndOfMessage) break;
        } while (true);
        return JsonNode.Parse(buffer.AsSpan(0, total)) as JsonObject ?? throw new InvalidDataException("Expected browser hello.");
    }

    internal ValueTask SendAsync(JsonObject message, CancellationToken cancel)
        => WriteAsync(Frames.Encode(message), cancel);

    public override async ValueTask<int> ReadAsync(Memory<byte> buffer, CancellationToken cancel = default)
    {
        if (buffer.IsEmpty) return 0;
        while (true)
        {
            if (newline)
            {
                buffer.Span[0] = (byte)'\n';
                newline = false;
                return 1;
            }
            var packet = await socket.ReceiveAsync(buffer, cancel);
            if (packet.MessageType == WebSocketMessageType.Close) return 0;
            if (packet.MessageType != WebSocketMessageType.Text || (size += packet.Count) > Frames.MaxBytes)
                throw new InvalidDataException("Expected a bounded text message.");
            if (packet.EndOfMessage)
            {
                newline = true;
                size = 0;
            }
            if (packet.Count != 0) return packet.Count;
        }
    }

    public override ValueTask WriteAsync(ReadOnlyMemory<byte> buffer, CancellationToken cancel = default)
        => socket.SendAsync(buffer.Span[^1] == (byte)'\n' ? buffer[..^1] : buffer, WebSocketMessageType.Text, true, cancel);

    public override bool CanRead => true;
    public override bool CanWrite => true;
    public override bool CanSeek => false;
    public override long Length => throw new NotSupportedException();
    public override long Position { get => throw new NotSupportedException(); set => throw new NotSupportedException(); }
    public override void Flush() { }
    public override Task FlushAsync(CancellationToken cancel) => Task.CompletedTask;
    public override int Read(byte[] buffer, int offset, int count) => throw new NotSupportedException();
    public override void Write(byte[] buffer, int offset, int count) => throw new NotSupportedException();
    public override long Seek(long offset, SeekOrigin origin) => throw new NotSupportedException();
    public override void SetLength(long value) => throw new NotSupportedException();
}
