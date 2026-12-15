using System.Diagnostics;

namespace Tcode;

internal static class MobileDiagnostics
{
#if (IOS || ANDROID) && DEBUG
    private static readonly Lock Log = new();
#endif

#if ANDROID && DEBUG
    internal static string[] LaunchArguments()
    {
        var root = Connection.DeviceDataDirectory;
        var file = Path.Combine(root, "pair-once");
        if (!File.Exists(Path.Combine(root, "diagnostics.enabled")) || !File.Exists(file)) return [];
        var values = File.ReadAllLines(file);
        File.Delete(file);
        return values is [var link, var address] && PairLinks.CanPair(link)
            ? ["Tcode", "--pair", link, "--address", address] : [];
    }
#endif

    [Conditional("DEBUG")]
    internal static void Record(string stage, Exception? error = null)
    {
#if (IOS || ANDROID) && DEBUG
        try
        {
            string root = Connection.DeviceDataDirectory;
            if (!File.Exists(Path.Combine(root, "diagnostics.enabled"))) return;
            string line = stage;
            for (var e = error; e != null; e = e.InnerException)
                line += $" {e.GetType().Name}";
            lock (Log) File.AppendAllText(Path.Combine(root, "connection.log"), line + "\n");
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException) { }
#endif
    }
}
