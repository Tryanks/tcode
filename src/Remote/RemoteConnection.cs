using System.Buffers.Binary;
using System.IO.Compression;
using System.Text.Json.Nodes;
using static Tcode.Remote.RemoteProtocol;

namespace Tcode.Remote;

public sealed class RemoteConnection : IAsyncDisposable
{
    private readonly IrohLink link;
    private readonly IrohStream stream;
    private readonly Func<RemoteConnection, ValueTask> release;
    private int disposed;
    public Stream Input { get; }
    public string HostId => link.RemoteId;
    public Stream Output { get; }
    public JsonObject Path => link.Path.ToJson();

    internal RemoteConnection(IrohLink link, BufferedStream input, IrohStream stream, Func<RemoteConnection, ValueTask> release)
    {
        this.link = link;
        this.stream = stream;
        this.release = release;
        Input = new DeflateStream(input, CompressionMode.Decompress, leaveOpen: true);
        Output = new DeflateStream(stream, CompressionLevel.Fastest, leaveOpen: true);
    }

    public Task<Stream> OpenTunnelAsync(string host, ushort port, CancellationToken cancel = default)
    {
        if (!ValidTarget(host, port)) throw new ArgumentException("Invalid tunnel target.");
        return TunnelAsync(new JsonObject { ["type"] = "connect", ["host"] = host, ["port"] = port }, cancel);
    }

    public Task<Stream> OpenSshAsync(CancellationToken cancel = default)
        => TunnelAsync(new JsonObject { ["type"] = "ssh" }, cancel);

    private async Task<Stream> TunnelAsync(JsonObject request, CancellationToken cancel)
    {
        using var timeout = Timeout(cancel, 15);
        var tunnel = await link.OpenAsync(timeout.Token).ConfigureAwait(false);
        try
        {
            var input = new BufferedStream(tunnel);
            await WriteAsync(tunnel, request, timeout.Token).ConfigureAwait(false);
            var reply = await ReadAsync(input, timeout.Token, seconds: 15).ConfigureAwait(false);
            if ((string?)reply["type"] != "connected") throw new IOException((string?)reply["reason"] ?? "Tunnel refused.");
            return new RemoteDuplex(input, tunnel);
        }
        catch { tunnel.Dispose(); throw; }
    }

    public async Task<RemoteOriginal> OpenOriginalAsync(JsonObject target, CancellationToken cancel = default)
    {
        var body = await link.OpenAsync(cancel).ConfigureAwait(false);
        try
        {
            var input = new BufferedStream(body);
            var request = new JsonObject { ["type"] = "original", ["target"] = target.DeepClone() };
            await WriteAsync(body, request, cancel).ConfigureAwait(false);
            var reply = await ReadAsync(input, cancel, seconds: 60).ConfigureAwait(false);
            if ((string?)reply["type"] != "original_ready")
                throw new IOException((string?)reply["error"]?["message"] ?? (string?)reply["reason"] ?? "Original refused.");
            if ((long?)reply["len"] is not long length || length < 0) throw new InvalidDataException("Invalid original length.");
            var prefix = new byte[8];
            await input.ReadExactlyAsync(prefix, cancel).ConfigureAwait(false);
            if (BinaryPrimitives.ReadInt64BigEndian(prefix) != length)
                throw new InvalidDataException("Original length prefix disagrees with metadata.");
            var dimensions = reply["dimensions"] as JsonArray;
            var reader = new OriginalStream(input, length);
            if (length == 0) await reader.CompleteAsync(cancel).ConfigureAwait(false);
            return new RemoteOriginal(reader, length, (string?)reply["mime"], (int?)dimensions?[0], (int?)dimensions?[1]);
        }
        catch { body.Dispose(); throw; }
    }

    public async ValueTask DisposeAsync()
    {
        if (Interlocked.Exchange(ref disposed, 1) != 0) return;
        try
        {
            link.Dispose();
            stream.Dispose();
            Input.Dispose();
            try { await Output.DisposeAsync().ConfigureAwait(false); }
            catch (Exception e) when (e is ObjectDisposedException or IOException or OperationCanceledException) { }
        }
        finally { await release(this).ConfigureAwait(false); }
    }
}

public sealed record RemoteOriginal(Stream Input, long Length, string? Mime, int? Width, int? Height) : IAsyncDisposable
{
    public ValueTask DisposeAsync() => Input.DisposeAsync();
}

internal class RemoteDuplex(BufferedStream input, IrohStream? output) : Stream
{
    protected BufferedStream Reader { get; } = input;
    public override bool CanRead => Reader.CanRead;
    public override bool CanSeek => false;
    public override bool CanWrite => output?.CanWrite == true;
    public override long Length => throw new NotSupportedException();
    public override long Position { get => throw new NotSupportedException(); set => throw new NotSupportedException(); }
    public override long Seek(long offset, SeekOrigin origin) => throw new NotSupportedException();
    public override void SetLength(long value) => throw new NotSupportedException();
    public override void Flush() => output?.Flush();
    public override Task FlushAsync(CancellationToken cancel) => output?.FlushAsync(cancel) ?? Task.CompletedTask;
    public override int Read(byte[] buffer, int offset, int count) => ReadAsync(buffer, offset, count).GetAwaiter().GetResult();
    public override void Write(byte[] buffer, int offset, int count) => WriteAsync(buffer, offset, count).GetAwaiter().GetResult();
    public override Task<int> ReadAsync(byte[] buffer, int offset, int count, CancellationToken cancel)
        => ReadAsync(buffer.AsMemory(offset, count), cancel).AsTask();
    public override Task WriteAsync(byte[] buffer, int offset, int count, CancellationToken cancel)
        => WriteAsync(buffer.AsMemory(offset, count), cancel).AsTask();
    public override ValueTask<int> ReadAsync(Memory<byte> buffer, CancellationToken cancel = default)
        => Reader.ReadAsync(buffer, cancel);
    public override ValueTask WriteAsync(ReadOnlyMemory<byte> buffer, CancellationToken cancel = default)
        => output?.WriteAsync(buffer, cancel) ?? throw new NotSupportedException();

    internal Task FinishAsync(CancellationToken cancel) => output?.FinishAsync(cancel) ?? Task.CompletedTask;
    protected override void Dispose(bool disposing)
    {
        if (disposing) Reader.Dispose();
        base.Dispose(disposing);
    }
}

internal sealed class OriginalStream(BufferedStream input, long length) : RemoteDuplex(input, null)
{
    private long remaining = length;
    internal async Task CompleteAsync(CancellationToken cancel)
    {
        var trailer = await RemoteProtocol.ReadAsync(Reader, cancel).ConfigureAwait(false);
        if ((string?)trailer["type"] != "original_complete"
            || await Reader.ReadAsync(new byte[1], cancel).ConfigureAwait(false) != 0)
            throw new InvalidDataException("Original completion was missing or followed by unexpected data.");
    }

    public override async ValueTask<int> ReadAsync(Memory<byte> buffer, CancellationToken cancel = default)
    {
        if (remaining == 0 || buffer.IsEmpty) return 0;
        var count = await Reader.ReadAsync(buffer[..(int)Math.Min(remaining, buffer.Length)], cancel).ConfigureAwait(false);
        if (count == 0) throw new EndOfStreamException("Original ended inside its body.");
        remaining -= count;
        if (remaining == 0) await CompleteAsync(cancel).ConfigureAwait(false);
        return count;
    }
}
