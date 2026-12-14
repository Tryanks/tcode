using System.Diagnostics;

namespace Tcode;

// Simulator checks must wait for a mounted frame and an authenticated connection.
// Never include launch arguments, exceptions' messages, device names or pairing links.
internal static class MobileDiagnostics
{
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
