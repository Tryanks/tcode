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
            if (args.FirstOrDefault() == "ssh-proxy")
            {
                // Opening the machine from Fuju renews its editor grant and updates old Zed configurations.
                Console.Error.WriteLine(new Locale().Get("editor.zed.proxy_update"));
                return 255;
            }
            if (args.Contains("--cu-smoke"))
            {
                Console.Write(Connection.ComputerUseSmokeAsync().GetAwaiter().GetResult());
                return 0;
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
#if TCODE_WINDOWS || TCODE_MACOS
        using var platform = new DesktopPlatform();
        Fuju.Platform.IPlatform graphics = platform;
#else
        using var fonts = new Fuju.Linux.Typography.LinuxTextSystem();
        using var text = new LinuxTextSystem(fonts);
        using var platform = new DesktopPlatform(text);
        text.InterfaceFamily = () => platform.Appearance.InterfaceFontFamily;
        DesignWindow.Wayland = platform.Backend == Fuju.Linux.LinuxBackend.Wayland;
        var graphics = new LinuxTextPlatform(platform, text);
#endif
        try { return App.Run(new MainApp(), graphics); }
        finally { if (DesignWindow.Wayland) WaylandPreviewBridge.Leave(); }
    }
}

internal sealed partial class Connection
{
    internal static Task<string> ComputerUseSmokeAsync() => OneShotAsync(null, "--cu-smoke");
}
#endif
