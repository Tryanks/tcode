#if IOS || ANDROID
namespace Tcode;

internal static partial class PairingCamera
{
    private static readonly Lock Gate = new();
    private static long current;
    private static TaskCompletionSource<string?>? pending;

    internal static Task<string?> Scan(string cancel, string hint)
    {
        long id;
        TaskCompletionSource<string?> result;
        lock (Gate)
        {
            if (pending != null) throw new IOException("busy");
            id = ++current;
            pending = result = new(TaskCreationOptions.RunContinuationsAsynchronously);
        }
        try { Start(id, cancel, hint); }
        catch { Complete(id, null, "cannot_open"); }
        return result.Task;
    }

    internal static void Complete(long id, string? value, string? error)
    {
        TaskCompletionSource<string?>? result;
        lock (Gate)
        {
            if (id != current || pending == null) return;
            result = pending;
            pending = null;
        }
        if (error != null) result.TrySetException(new IOException(error));
        else result.TrySetResult(value);
    }
}
#endif
