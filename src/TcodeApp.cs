using System.Net;
using Fuju;
using Fuju.Theming;
using Tryanks.Fuju.Web.Remote;

namespace Tcode;

internal sealed record Launch(string? Directory, bool Web, bool BrowserOnly, RemoteBrowserOptions Options)
{
    public static Launch Parse(string[] args)
    {
        string? project = null;
        bool web = false, browserOnly = false;
        var address = IPAddress.Loopback;
        int port = 0;
        for (int i = 0; i < args.Length; i++)
        {
            switch (args[i])
            {
                case "--web": web = true; break;
                case "--browser-only": browserOnly = true; break;
                case "--listen" when i + 1 < args.Length:
                    address = IPAddress.Parse(args[++i]);
                    break;
                case "--port" when i + 1 < args.Length:
                    if (!int.TryParse(args[++i], out port) || port is < 0 or > 65535)
                        throw new ArgumentException("Expected a port between 0 and 65535.");
                    break;
                default:
                    if (project != null || args[i].StartsWith('-')) throw new ArgumentException($"Unexpected argument: {args[i]}");
                    project = Path.GetFullPath(args[i]);
                    break;
            }
        }
        return new(project, web, browserOnly, new RemoteBrowserOptions
        {
            Address = address, Port = port, Title = "Tcode", MaxConnections = 8
        });
    }
}

internal sealed class TcodeApp(Workspace workspace, Launch launch) : App
{
    public Signal<RemoteBrowserServer?> Server { get; } = new(null);
    public Signal<string> Notice { get; } = new("");
    public AppWindow? Desktop { get; private set; }
    private readonly Setting<string> theme = AppSettings.String("appearance", "System");
    public Signal<ThemeMode> Appearance { get; } = new(AppTheme.Mode);

    public void SetTheme(ThemeMode value)
    {
        AppTheme.Mode = Appearance.Value = value;
        theme.Value = value.ToString();
    }

    [STAThread]
    private static int Main(string[] args)
    {
        if (args.Contains("--help"))
        {
            Console.WriteLine("Tcode [project] [--web | --browser-only] [--listen IP] [--port PORT]");
            return 0;
        }
        try
        {
            var options = Launch.Parse(args);
            using var workspace = new Workspace(new(LibraryStore.DefaultPath()), new CliAgent());
            if (options.Directory != null) workspace.Open(options.Directory);
            var app = new TcodeApp(workspace, options);
            if (options.BrowserOnly) return RemoteBrowserServer.Run(app, options.Options);
            using var platform = new DesktopPlatform();
            return Run(app, platform);
        }
        catch (Exception ex)
        {
            Console.Error.WriteLine($"Tcode: {ex.Message}");
            return 1;
        }
    }

    protected override Window MainWindow() =>
        Window("Tcode", new(1200, 800), () => new Shell(this, workspace));

    protected override void OnStarted()
    {
        if (Enum.TryParse<ThemeMode>(theme.Value, out var saved) && Enum.IsDefined(saved))
            AppTheme.Mode = Appearance.Value = saved;
        if (launch.BrowserOnly) return;
        Desktop = AppWindow.Current;
        if (launch.Web)
        {
            StartWeb();
            if (Server.Value is { } instance) Console.WriteLine($"Serving at {instance.Url}");
            else Console.Error.WriteLine(Notice.Value);
        }
    }

    public void StartWeb()
    {
        if (Server.Value != null || Desktop != AppWindow.Current) return;
        try
        {
            Server.Value = RemoteBrowserServer.Start(this, launch.Options);
            Notice.Value = "";
        }
        catch (Exception ex) { Notice.Value = ex.Message; }
    }

    public void StopWeb()
    {
        if (Desktop != AppWindow.Current) return;
        var current = Server.Value;
        Server.Value = null;
        Notice.Value = "";
        current?.Dispose();
    }
}
