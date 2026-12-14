#if TCODE_DESKTOP
using Fuju;
#if TCODE_WINDOWS
using DesktopPlatform = Fuju.Windows.WindowsPlatform;
#elif TCODE_MACOS
using DesktopPlatform = Fuju.Apple.ApplePlatform;
#else
using DesktopPlatform = Fuju.Linux.LinuxPlatform;
#endif

namespace Tcode;

internal static class DesktopMain
{
    [STAThread]
    private static int Main(string[] args)
    {
        try
        {
            int data = Array.IndexOf(args, "--data-dir");
            if (data >= 0)
            {
                if (data + 1 == args.Length) throw new ArgumentException("--data-dir requires a path.");
                Environment.SetEnvironmentVariable("TCODE_DATA_DIR", Path.GetFullPath(args[data + 1]));
            }
            if (args.Contains("--gui-host") || args.Contains("--stdio") || args.FirstOrDefault() == "serve")
                return DesktopHost.RunAsync(args).GetAwaiter().GetResult();
            if (args.FirstOrDefault() == "ssh-proxy")
            {
                // Opening the machine from Fuju renews its editor grant and updates old Zed configurations.
                Console.Error.WriteLine(new Locale().Get("editor.zed.proxy_update"));
                return 255;
            }
            int pair = Array.IndexOf(args, "--pair");
            if (pair >= 0)
            {
                if (args.Length != pair + 2) throw new ArgumentException("usage: tcode --pair <tcode://pair?...>");
                Console.WriteLine(Connection.PairAsync(args[pair + 1]).GetAwaiter().GetResult());
                return 0;
            }
            int connect = Array.IndexOf(args, "--connect");
            if (connect >= 0)
            {
                if (connect + 1 >= args.Length || string.IsNullOrWhiteSpace(args[connect + 1]) || args[connect + 1].StartsWith('-'))
                    throw new ArgumentException("usage: tcode --connect <machine-id>");
                var hosts = Connection.ListHostsAsync().GetAwaiter().GetResult();
                if (!hosts.Any(host => (string?)host?["host_id"] == args[connect + 1]))
                    throw new ArgumentException("No paired machine with this id. Add it from Machines or use tcode --pair.");
            }
        }
        catch (Exception error)
        {
            Console.Error.WriteLine("tcode: " + error.Message);
            return 1;
        }
        using var platform = new DesktopPlatform();
#if !TCODE_WINDOWS && !TCODE_MACOS
        DesignWindow.Wayland = platform.Backend == Fuju.Linux.LinuxBackend.Wayland;
#endif
        try { return App.Run(new MainApp(), platform); }
        finally { if (DesignWindow.Wayland) WaylandPreviewBridge.Leave(); }
    }
}
#endif
