using static Tcode.Remote.IrohNative;

namespace Tcode.Remote;

internal sealed class IrohStream : Stream
{
    private readonly IrohHandle send;
    private readonly IrohHandle receive;
    private readonly CancellationTokenSource lifetime = new();
    private int finished;
    private int disposed;

    internal IrohStream(ulong handle)
    {
        using var pair = new IrohHandle(handle, CloneBiStream, FreeBiStream);
        Status status = default;
        var sender = BiStreamSend(pair.Borrow(), ref status);
        status.Check();
        send = new(sender, CloneSendStream, FreeSendStream);
        try
        {
            var receiver = BiStreamRecv(pair.Borrow(), ref status);
            status.Check();
            receive = new(receiver, CloneRecvStream, FreeRecvStream);
        }
        catch { send.Dispose(); throw; }
    }

    public override bool CanRead => disposed == 0;
    public override bool CanSeek => false;
    public override bool CanWrite => disposed == 0 && finished == 0;
    public override long Length => throw new NotSupportedException();
    public override long Position { get => throw new NotSupportedException(); set => throw new NotSupportedException(); }
    public override long Seek(long offset, SeekOrigin origin) => throw new NotSupportedException();
    public override void SetLength(long value) => throw new NotSupportedException();
    public override void Flush() { }
    public override Task FlushAsync(CancellationToken cancel) => Task.CompletedTask;

    public override int Read(byte[] buffer, int offset, int count)
        => ReadAsync(buffer.AsMemory(offset, count)).AsTask().GetAwaiter().GetResult();

    public override void Write(byte[] buffer, int offset, int count)
        => WriteAsync(buffer.AsMemory(offset, count)).AsTask().GetAwaiter().GetResult();

    public override Task<int> ReadAsync(byte[] buffer, int offset, int count, CancellationToken cancel)
        => ReadAsync(buffer.AsMemory(offset, count), cancel).AsTask();

    public override Task WriteAsync(byte[] buffer, int offset, int count, CancellationToken cancel)
        => WriteAsync(buffer.AsMemory(offset, count), cancel).AsTask();

    public override async ValueTask<int> ReadAsync(Memory<byte> buffer, CancellationToken cancel = default)
    {
        if (buffer.IsEmpty) return 0;
        using var stop = CancellationTokenSource.CreateLinkedTokenSource(cancel, lifetime.Token);
        var read = RecvStreamRead(receive.Borrow(), (uint)Math.Min(buffer.Length, 65536));
        var data = (await NativeFuture.Buffer(read, stop.Token).ConfigureAwait(false)).Payload();
        data.AsMemory().CopyTo(buffer);
        return data.Length;
    }

    public override async ValueTask WriteAsync(ReadOnlyMemory<byte> buffer, CancellationToken cancel = default)
    {
        ObjectDisposedException.ThrowIf(!CanWrite, this);
        using var stop = CancellationTokenSource.CreateLinkedTokenSource(cancel, lifetime.Token);
        while (!buffer.IsEmpty)
        {
            var count = Math.Min(buffer.Length, 65536);
            var write = SendStreamWriteAll(send.Borrow(), NativeBuffer.Bytes(buffer.Span[..count]));
            await NativeFuture.Done(write, stop.Token).ConfigureAwait(false);
            buffer = buffer[count..];
        }
    }

    internal async Task FinishAsync(CancellationToken cancel)
    {
        if (Interlocked.Exchange(ref finished, 1) == 0)
            await NativeFuture.Done(SendStreamFinish(send.Borrow()), cancel).ConfigureAwait(false);
    }

    internal async Task WaitSentAsync(CancellationToken cancel)
    {
        var stopped = (await NativeFuture.Buffer(SendStreamStopped(send.Borrow()), cancel).ConfigureAwait(false)).Take();
        if (new NativeReader(stopped).Flag()) throw new IOException("The receiver stopped the transfer.");
    }

    protected override void Dispose(bool disposing)
    {
        if (disposing && Interlocked.Exchange(ref disposed, 1) == 0)
        {
            lifetime.Cancel();
            send.Dispose();
            receive.Dispose();
            lifetime.Dispose();
        }
        base.Dispose(disposing);
    }
}
