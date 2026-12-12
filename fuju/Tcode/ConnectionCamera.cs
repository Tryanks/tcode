#if IOS || ANDROID
using System.Collections.Concurrent;
using System.Text;
using System.Runtime.InteropServices;

namespace Tcode;

internal static partial class PairingCamera
{
    private static long nextId;
    private static readonly ConcurrentDictionary<long, TaskCompletionSource<string?>> requests = new();

    internal static Task<string?> Scan(string cancel, string hint)
    {
        var id = Interlocked.Increment(ref nextId);
        var result = new TaskCompletionSource<string?>(TaskCreationOptions.RunContinuationsAsynchronously);
        requests[id] = result;
        try { Start(id, cancel, hint); }
        catch { requests.TryRemove(id, out _); throw; }
        return result.Task;
    }

    internal static void Complete(long id, string? value, string? error)
    {
        if (!requests.TryRemove(id, out var result)) return;
        if (error != null) result.TrySetException(new IOException(error));
        else result.TrySetResult(value);
    }

#if IOS
    [LibraryImport("__Internal", EntryPoint = "tcode_mobile_camera_scan")]
    private static unsafe partial void ScanNative(long id, byte* cancel, nint cancelLength, byte* hint, nint hintLength,
        delegate* unmanaged<long, byte*, nint, byte*, nint, void> callback);

    private static unsafe void Start(long id, string cancel, string hint)
    {
        var button = Encoding.UTF8.GetBytes(cancel);
        var help = Encoding.UTF8.GetBytes(hint);
        fixed (byte* b = button, h = help) ScanNative(id, b, button.Length, h, help.Length, &OnResult);
    }

    [UnmanagedCallersOnly]
    private static unsafe void OnResult(long id, byte* value, nint valueLength, byte* error, nint errorLength)
        => Complete(id, Read(value, valueLength), Read(error, errorLength));

    private static unsafe string? Read(byte* bytes, nint count)
        => bytes == null ? null : Encoding.UTF8.GetString(new ReadOnlySpan<byte>(bytes, checked((int)count)));
#else
    private static void Start(long id, string cancel, string hint)
    {
        var context = Android.App.Application.Context;
        using var intent = new Android.Content.Intent(context, typeof(ScanActivity));
        intent.AddFlags(Android.Content.ActivityFlags.NewTask);
        intent.PutExtra("request", id);
        intent.PutExtra("cancel", cancel);
        intent.PutExtra("hint", hint);
        context.StartActivity(intent);
    }
#endif
}

#if ANDROID
[Android.App.Activity(Exported = false, ExcludeFromRecents = true, Theme = "@android:style/Theme.Translucent.NoTitleBar")]
public sealed class ScanActivity : Android.App.Activity
{
    protected override void OnCreate(Android.OS.Bundle? state)
    {
        base.OnCreate(state);
        if (state != null) return;
        using var scanner = new Android.Content.Intent();
        scanner.SetClassName(this, "com.tryanks.tcode.QrScannerActivity");
        scanner.PutExtra("cancel", Intent?.GetStringExtra("cancel"));
        scanner.PutExtra("hint", Intent?.GetStringExtra("hint"));
        try { StartActivityForResult(scanner, 1); }
        catch (Android.Content.ActivityNotFoundException)
        {
            PairingCamera.Complete(Intent?.GetLongExtra("request", 0) ?? 0, null, "cannot_open");
            Finish();
        }
    }

    protected override void OnActivityResult(int code, Android.App.Result result, Android.Content.Intent? data)
    {
        base.OnActivityResult(code, result, data);
        if (code != 1) return;
        PairingCamera.Complete(Intent?.GetLongExtra("request", 0) ?? 0, data?.GetStringExtra("value"), data?.GetStringExtra("error"));
        Finish();
    }
}
#endif
#endif
