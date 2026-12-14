using System.Diagnostics;

namespace Tcode;

// Simulator checks must wait for a mounted frame and an authenticated connection.
// Never include launch arguments, exceptions' messages, device names or pairing links.
internal static class MobileDiagnostics
{
#if ANDROID && DEBUG
    // Android has no process argv for an activity. Only a debugger with access
    // to private app storage can supply the simulator's one-use invitation.
    // An external intent must still go through the confirmation form.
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
            {
                var method = new StackTrace(e).GetFrame(0)?.GetMethod();
                line += $" {e.GetType().Name} {method?.DeclaringType?.Name}.{method?.Name}";
            }
            File.AppendAllText(Path.Combine(root, "connection.log"), line + "\n");
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException) { }
#endif
    }
}
