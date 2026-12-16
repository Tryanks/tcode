using System.Buffers.Binary;
using System.Runtime.CompilerServices;
using System.Runtime.InteropServices;
using System.Text;
using static Tcode.Remote.IrohNative;

namespace Tcode.Remote;

[StructLayout(LayoutKind.Sequential)]
internal struct Status
{
    private sbyte code;
    private NativeBuffer error;

    internal void Check(CancellationToken cancel = default)
    {
        if (code == 0) return;
        var data = error.Take();
        if (code == 3) throw new OperationCanceledException(cancel);
        if (code == 1 && data.Length == 8)
        {
            Status messageStatus = default;
            var message = ErrorMessage(BinaryPrimitives.ReadUInt64BigEndian(data), ref messageStatus).Take();
            if (messageStatus.code == 0) throw new IOException(Encoding.UTF8.GetString(message));
            messageStatus.error.Take();
        }
        throw new IOException(data.Length == 0 ? $"iroh failed with status {code}." : Encoding.UTF8.GetString(data));
    }

}

[StructLayout(LayoutKind.Sequential)]
internal struct NativeBuffer
{
    private ulong capacity;
    private ulong length;
    private nint data;

    private static NativeBuffer Lower(byte[] bytes)
    {
        Status status = default;
        var result = RustbufferAlloc((ulong)bytes.Length, ref status);
        status.Check();
        if (bytes.Length != 0) Marshal.Copy(bytes, 0, result.data, bytes.Length);
        result.length = (ulong)bytes.Length;
        return result;
    }

    internal static NativeBuffer Text(string value) => Lower(Encoding.UTF8.GetBytes(value));

    internal static NativeBuffer Bytes(ReadOnlySpan<byte> value)
    {
        var bytes = GC.AllocateUninitializedArray<byte>(checked(value.Length + 4));
        BinaryPrimitives.WriteInt32BigEndian(bytes, value.Length);
        value.CopyTo(bytes.AsSpan(4));
        return Lower(bytes);
    }

    private static void Write(MemoryStream stream, string value)
    {
        var bytes = Encoding.UTF8.GetBytes(value);
        Span<byte> length = stackalloc byte[4];
        BinaryPrimitives.WriteInt32BigEndian(length, bytes.Length);
        stream.Write(length);
        stream.Write(bytes);
    }

    internal static NativeBuffer Strings(IReadOnlyList<string> items)
    {
        using var data = new MemoryStream();
        Span<byte> count = stackalloc byte[4];
        BinaryPrimitives.WriteInt32BigEndian(count, items.Count);
        data.Write(count);
        foreach (var item in items) Write(data, item);
        return Lower(data.ToArray());
    }

    internal static NativeBuffer Optional(string? item)
    {
        if (item is null) return Lower([0]);
        using var data = new MemoryStream();
        data.WriteByte(1);
        Write(data, item);
        return Lower(data.ToArray());
    }

    internal static NativeBuffer Relay(string url, ushort? quicPort)
    {
        using var data = new MemoryStream();
        Write(data, url);
        if (quicPort is ushort port)
        {
            data.WriteByte(1);
            data.WriteByte((byte)(port >> 8));
            data.WriteByte((byte)port);
        }
        else data.WriteByte(0);
        data.WriteByte(0);
        return Lower(data.ToArray());
    }

    internal byte[] Take()
    {
        if (data == 0) return [];
        try
        {
            if (length > capacity) throw new InvalidDataException("Invalid iroh buffer.");
            var array = GC.AllocateUninitializedArray<byte>(checked((int)length));
            if (array.Length > 0) Marshal.Copy(data, array, 0, array.Length);
            return array;
        }
        finally
        {
            Status status = default;
            RustbufferFree(this, ref status);
        }
    }

    internal byte[] Payload()
    {
        var bytes = Take();
        if (bytes.Length < 4 || BinaryPrimitives.ReadInt32BigEndian(bytes) != bytes.Length - 4)
            throw new InvalidDataException("Invalid iroh byte string length.");
        return bytes[4..];
    }
}

internal ref struct NativeReader(ReadOnlySpan<byte> source)
{
    private ReadOnlySpan<byte> remaining = source;

    internal ReadOnlySpan<byte> Read(int count)
    {
        if ((uint)count > remaining.Length) throw new InvalidDataException("Truncated iroh response.");
        var data = remaining[..count];
        remaining = remaining[count..];
        return data;
    }

    internal bool Flag() => Read(1)[0] != 0;
    internal int Int32() => BinaryPrimitives.ReadInt32BigEndian(Read(4));
    internal ulong UInt64() => BinaryPrimitives.ReadUInt64BigEndian(Read(8));
    internal string Text() => Encoding.UTF8.GetString(Read(Int32()));
    internal string? OptionalText() => Flag() ? Text() : null;

    internal string[] Strings()
    {
        int count = Int32();
        if ((uint)count > remaining.Length / 4) throw new InvalidDataException("Invalid iroh list length.");
        var results = new string[count];
        for (int i = 0; i < count; i++) results[i] = Text();
        return results;
    }
}

internal sealed class IrohHandle(ulong handle, IrohHandle.Clone clone, IrohHandle.Release release) : IDisposable
{
    internal delegate ulong Clone(ulong handle, ref Status status);
    internal delegate void Release(ulong handle, ref Status status);

    private readonly Lock gate = new();

    internal ulong Borrow()
    {
        lock (gate)
        {
            ObjectDisposedException.ThrowIf(handle == 0, this);
            Status status = default;
            var borrowed = clone(handle, ref status);
            status.Check();
            return borrowed;
        }
    }

    public void Dispose()
    {
        lock (gate)
        {
            if (handle == 0) return;
            Status status = default;
            release(handle, ref status);
            handle = 0;
            status.Check();
        }
    }
}

internal static class NativeFuture
{
    private delegate T Complete<T>(ulong id, ref Status status);

    [UnmanagedCallersOnly(CallConvs = [typeof(CallConvCdecl)])]
    private static void Resume(ulong data, sbyte state)
    {
        var handle = GCHandle.FromIntPtr((nint)data);
        var wake = (TaskCompletionSource<sbyte>)handle.Target!;
        handle.Free();
        wake.SetResult(state);
    }

    // SAFETY: UniFFI calls the static continuation exactly once for each poll, including cancellation.
    private static unsafe nint Callback => (nint)(delegate* unmanaged[Cdecl]<ulong, sbyte, void>)&Resume;

    private static async Task<T> Wait<T>(ulong id, Action<ulong, nint, ulong> poll, Complete<T> complete,
        Action<ulong> cancel, Action<ulong> free, CancellationToken cancellation)
    {
        try
        {
            using var registration = cancellation.Register(() => cancel(id));
            while (true)
            {
                var wake = new TaskCompletionSource<sbyte>(TaskCreationOptions.RunContinuationsAsynchronously);
                var state = GCHandle.Alloc(wake);
                try { poll(id, Callback, (ulong)GCHandle.ToIntPtr(state)); }
                catch { state.Free(); throw; }
                if (await wake.Task.ConfigureAwait(false) == 0) break;
            }
            Status status = default;
            var value = complete(id, ref status);
            status.Check(cancellation);
            return value;
        }
        finally { free(id); }
    }

    internal static Task<ulong> Handle(ulong id, CancellationToken cancel)
        => Wait<ulong>(id, RustFuturePollU64, RustFutureCompleteU64, RustFutureCancelU64, RustFutureFreeU64, cancel);

    internal static Task<NativeBuffer> Buffer(ulong id, CancellationToken cancel)
        => Wait<NativeBuffer>(id, RustFuturePollRustBuffer, RustFutureCompleteRustBuffer,
            RustFutureCancelRustBuffer, RustFutureFreeRustBuffer, cancel);

    internal static Task Done(ulong id, CancellationToken cancel)
        => Wait<bool>(id, RustFuturePollVoid, CompleteNothing, RustFutureCancelVoid, RustFutureFreeVoid, cancel);

    private static bool CompleteNothing(ulong id, ref Status status)
    {
        RustFutureCompleteVoid(id, ref status);
        return true;
    }

    internal static Task<sbyte> Boolean(ulong id, CancellationToken cancel)
        => Wait<sbyte>(id, RustFuturePollI8, RustFutureCompleteI8, RustFutureCancelI8, RustFutureFreeI8, cancel);
}
