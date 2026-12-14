#if TCODE_DESKTOP
using Fuju;
using System.Reflection;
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
    internal static DesktopOptions Options { get; private set; } = new([]);
    private static readonly Lazy<Remote.EditorBridge> EditorService = new(() => new(Host.ProfilePaths.DataDirectory));
    internal static Remote.EditorBridge Editor => EditorService.Value;

    [STAThread]
    private static int Main(string[] args)
    {
        try
        {
            bool container = args.FirstOrDefault() == "--container";
            if (container) args = ContainerStartup.Enter(args);
            Options = new DesktopOptions(args);
            if (Options.Has("--help") || Options.Has("-h"))
            {
                Console.WriteLine(DesktopOptions.Help);
                return 0;
            }
            if (Options.Has("--version") || Options.Has("-V"))
            {
                var version = typeof(MainApp).Assembly.GetCustomAttribute<AssemblyInformationalVersionAttribute>()!;
                Console.WriteLine($"Tcode {version.InformationalVersion.Split('+')[0]} / protocol {Host.Wire.Version}");
                return 0;
            }
            if (Options["--data-dir"] is { } directory)
                Environment.SetEnvironmentVariable("TCODE_DATA_DIR", Path.GetFullPath(directory));
            string? password = Options.ReadPassword();
            if (container && Options.Command == "serve") ContainerStartup.PrepareAgents();
            if (Options.ProxyHost is { } proxy)
            {
                Remote.EditorBridge.ProxyAsync(Host.ProfilePaths.DataDirectory, proxy,
                    Console.OpenStandardInput(), Console.OpenStandardOutput()).GetAwaiter().GetResult();
                return 0;
            }
            if (Options.Has("--cu-smoke"))
            {
                Console.Write(Host.ToolsModule.ComputerUseSmokeAsync().GetAwaiter().GetResult());
                return 0;
            }
            if (Options.Command == "desktop") LoginShell.ImportAsync().GetAwaiter().GetResult();
            if (Options.Command != "desktop" || Options.Has("--pair") || Options.Has("--list-hosts") ||
                Options.Has("--forget") || Options.Has("--connect"))
            {
                var result = DesktopCommands.RunAsync(Options, password).GetAwaiter().GetResult();
                if (result >= 0) return result;
            }
            Options.Hosting();
        }
        catch (Exception error)
        {
            Console.Error.WriteLine("tcode: " + error.Message);
            return Options.Command == "ssh-proxy" ? 255 : 1;
        }
        using var platform = new DesktopPlatform();
#if !TCODE_WINDOWS && !TCODE_MACOS
        DesignWindow.Wayland = platform.Backend == Fuju.Linux.LinuxBackend.Wayland;
#endif
        try { return App.Run(new MainApp(), platform); }
        finally
        {
            if (DesignWindow.Wayland) WaylandPreviewBridge.Leave();
            if (EditorService.IsValueCreated) Editor.DisposeAsync().AsTask().GetAwaiter().GetResult();
        }
    }
}
#endif
