#if IOS
using System.Collections.Concurrent;
using System.Runtime.InteropServices;
using System.Text;
using System.Text.Json.Nodes;

namespace Tcode;

internal sealed partial class NativeDictationSession : IDisposable
{
    private static long nextId;
    private static readonly ConcurrentDictionary<ulong, Action<JsonNode>> listeners = new();
    private readonly ulong id;

    private NativeDictationSession(ulong id) => this.id = id;

    [LibraryImport("__Internal", EntryPoint = "tcode_mobile_speech_begin")]
    private static unsafe partial void Begin(ulong id, byte* language, nint length,
        delegate* unmanaged<ulong, uint, byte*, nint, void> callback);

    [LibraryImport("__Internal", EntryPoint = "tcode_ios_host_speech_stop")]
    private static partial void End(ulong id, byte finish);

    internal static unsafe NativeDictationSession Start(string locale, Action<JsonNode> onEvent)
    {
        var id = (ulong)Interlocked.Increment(ref nextId);
        var language = Encoding.UTF8.GetBytes(locale);
        listeners[id] = onEvent;
        fixed (byte* bytes = language) Begin(id, bytes, language.Length, &Receive);
        return new(id);
    }

    [UnmanagedCallersOnly]
    private static unsafe void Receive(ulong id, uint kind, byte* bytes, nint length)
    {
        if (!listeners.TryGetValue(id, out var listener)) return;
        var text = bytes == null ? "" : Encoding.UTF8.GetString(new ReadOnlySpan<byte>(bytes, checked((int)length)));
        if (kind >= 3) listeners.TryRemove(id, out _);
        listener(kind switch
        {
            0 => new JsonObject { ["type"] = "ready" },
            1 => new JsonObject { ["type"] = "hypothesis", ["text"] = text },
            2 => new JsonObject { ["type"] = "phrase", ["text"] = text },
            3 => new JsonObject { ["type"] = "finished" },
            _ => new JsonObject { ["type"] = "error", ["message"] = kind switch
                { 5 => "permission_denied", 6 => "unsupported", _ => text } }
        });
    }

    internal void Finish() => Foundation.NSRunLoop.Main.BeginInvokeOnMainThread(() => End(id, 1));
    public void Dispose()
    {
        if (listeners.TryRemove(id, out _))
            Foundation.NSRunLoop.Main.BeginInvokeOnMainThread(() => End(id, 0));
    }
}
#endif
