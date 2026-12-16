#if TCODE_DESKTOP
using System.Net;
using System.Text.Json.Nodes;
using Tcode.Host;
using Tcode.Host.Web;

namespace Tcode;

internal sealed class DesktopOptions
{
    internal const string Help = """
        Tcode [folder] [--open-latest] [--connect ID] [--web]
        Tcode [folder] --web | --browser-only [--listen IP] [--port PORT]
        Tcode --pair LINK [--address ADDRESS] | --list-hosts | --forget ID
        Tcode serve [--name NAME] [--port PORT] [--traverse official|off|URL]...
                    [--browser-listen IP:PORT] [--browser-name HOSTNAME]
                    [--browser-cert CERT.pfx | --browser-cert CERT.pem --browser-key KEY.pem]
                    [--browser-only | --no-web] [--password-stdin] [--exit-on-stdin-close]
        Tcode pair [--new | --browser [--space ID]]
        Tcode status
        Tcode --cu-smoke [--pid PROCESS_ID]
        Tcode set-password [--password-stdin] [--revoke-tokens]

        Use --data-dir DIRECTORY with any command to select the profile.
        --web enables HTTPS in the desktop host. serve runs the same host without a window.
        For a supervised server, --exit-on-stdin-close stops it when its parent closes the input pipe.
        The default browser listener is https://127.0.0.1:47420/. Check the certificate
        fingerprint on this computer. Other addresses need a certificate and a password.
        A new local profile can set its password on first visit. To provision an existing
        password, use --password-stdin or TCODE_PASSWORD_FILE (or TCODE_PASSWORD).
        With serve, --port sets the iroh UDP port. The desktop --web and --browser-only
        shortcuts retain the original HTTPS port syntax. status checks the local host.
        pair displays the active single-use invitation of a running host.
        pair --new replaces the current native invitation and prints its replacement.
        pair --browser creates a one-use code for read-only access or the specified space.
        Enter it in the browser password field within 10 minutes. Each code replaces the previous one.
        """;
    private readonly Dictionary<string, string> values = new(StringComparer.Ordinal);
    private readonly List<string> sources = [];
    internal readonly List<string> Forward = ["--gui-host"];
    private readonly bool browserShortcut;
    private int browserRequested;
    internal int? SmokeProcessId { get; }
    internal string? Directory { get; private set; }
    internal string? ProxyHost { get; }
    internal string Command { get; }
    internal string? this[string key] => values.GetValueOrDefault(key);
    internal bool Has(string key) => values.ContainsKey(key);

    internal DesktopOptions(string[] args)
    {
        var start = 0;
        if (args.FirstOrDefault() is "serve" or "pair" or "status" or "set-password" or "ssh-proxy") Command = args[start++];
        else Command = "desktop";
        if (Command == "ssh-proxy")
        {
            if (args.Length < 2 || args[1].Length != 64 || !args[1].All(char.IsAsciiHexDigit))
                throw new ArgumentException("Tcode ssh-proxy <machine-id> [--data-dir DIRECTORY]");
            ProxyHost = args[start++];
        }
        for (int i = start; i < args.Length; i++)
        {
            var key = args[i];
            if (key is "--gui-host" or "--stdio") Command = key;
            bool forward = key is "--web" or "--listen" or "--browser-listen" or "--browser-cert" or "--browser-key"
                or "--browser-name" or "--name" or "--port" or "--traverse" or "--no-web" or "--no-advertise";
            if (forward) Forward.Add(key);
            switch (key)
            {
                case "--data-dir": case "--connect": case "--pair": case "--address": case "--forget":
                case "--password": case "--listen": case "--browser-listen": case "--browser-cert": case "--browser-key":
                case "--browser-name": case "--name": case "--port": case "--traverse": case "--space": case "--pid":
                    if (++i == args.Length || string.IsNullOrWhiteSpace(args[i]))
                        throw new ArgumentException($"{key} needs a value.");
                    if (forward) Forward.Add(args[i]);
                    if (key == "--traverse") sources.Add(args[i]);
                    else if (!values.TryAdd(key, args[i])) throw new ArgumentException($"Supply {key} only once.");
                    break;
                case "--stdio": case "--gui-host": case "--web": case "--no-web": case "--browser-only": case "--browser": case "--new":
                case "--open-latest": case "--list-hosts": case "--password-stdin": case "--revoke-tokens": case "--exit-on-stdin-close":
                case "--no-advertise": case "--cu-smoke": case "--version": case "-V": case "-h": case "--help":
                    values[key] = "";
                    break;
                default:
                    if (Command == "desktop" && PairLinks.IsInvitation(key)) break;
                    if (Command != "desktop" || key.StartsWith('-') || Directory != null || !System.IO.Directory.Exists(key))
                        throw new ArgumentException("Unknown argument or missing directory. See Tcode --help.");
                    Directory = Path.GetFullPath(key);
                    break;
            }
        }
        if (this["--pid"] is { } process)
        {
            if (!Has("--cu-smoke") || !int.TryParse(process, out var pid) || pid <= 0)
                throw new ArgumentException("Use Tcode --cu-smoke --pid with a positive process ID.");
            SmokeProcessId = pid;
        }
        if (Has("--browser") && Command != "pair" || Has("--space") && !Has("--browser"))
            throw new ArgumentException("Use Tcode pair --browser [--space ID].");
        if (Has("--new") && (Command != "pair" || Has("--browser")))
            throw new ArgumentException("Use Tcode pair --new for native invitations.");
        browserShortcut = Command is "desktop" or "--gui-host" && (Has("--web") || Has("--browser-only")) && !Has("--browser-listen");
        if (Has("--listen") && !browserShortcut)
            throw new ArgumentException("Use --listen with the --web or --browser-only shortcut, or use --browser-listen IP:PORT.");
        if (Command == "desktop" && Has("--browser-only")) Command = "serve";
        if (Has("--exit-on-stdin-close") && Command != "serve")
            throw new ArgumentException("Use --exit-on-stdin-close with Tcode serve.");
        if (Has("--password") && Has("--password-stdin"))
            throw new ArgumentException("Use just one password input.");
        if (Command is not ("serve" or "set-password") && (Has("--password") || Has("--password-stdin")))
            throw new ArgumentException("Use Tcode set-password to change the password.");
        if (Has("--no-web") && (Has("--browser-only") || Has("--web") || Has("--browser-listen")))
            throw new ArgumentException("--no-web cannot be combined with browser access.");
        if (Has("--browser-only") && Command != "serve") throw new ArgumentException("Use Tcode serve --browser-only.");
        if (Has("--browser-key") && !Has("--browser-cert")) throw new ArgumentException("--browser-key requires --browser-cert.");
    }

    internal string? ReadPassword()
    {
        var fromEnvironment = Environment.GetEnvironmentVariable("TCODE_PASSWORD");
        var file = Environment.GetEnvironmentVariable("TCODE_PASSWORD_FILE");
        Environment.SetEnvironmentVariable("TCODE_PASSWORD", null);
        Environment.SetEnvironmentVariable("TCODE_PASSWORD_FILE", null);
        if (Command is not ("serve" or "set-password")) return null;
        if (Has("--password-stdin"))
            return Console.ReadLine() ?? throw new ArgumentException("Expected a password on standard input.");
        if (Has("--password"))
            Console.Error.WriteLine("Prefer --password-stdin to keep the password out of the process list.");
        if (Has("--password") || string.IsNullOrEmpty(file)) return this["--password"] ?? fromEnvironment;
        if (!string.IsNullOrEmpty(fromEnvironment)) throw new ArgumentException("Set only one of TCODE_PASSWORD and TCODE_PASSWORD_FILE.");
        return File.ReadAllText(file).TrimEnd('\r', '\n');
    }

    internal HostOptions Hosting()
    {
        bool serving = Command == "serve";
        bool? browser = Has("--no-web") ? false : serving || Has("--web") || Has("--browser-listen") ? true : null;
        var listen = BrowserOptions.Local.Listen;
        if (this["--browser-listen"] is { } address &&
            (!IPEndPoint.TryParse(address, out listen) || listen.Port == 0))
            throw new ArgumentException("--browser-listen must be an IP address and port.");
        var name = this["--browser-name"];
        if (name != null && Uri.CheckHostName(name) == UriHostNameType.Unknown)
            throw new ArgumentException("Invalid --browser-name.");
        ushort? port = null;
        if (this["--port"] is { } text)
        {
            if (!ushort.TryParse(text, out var parsed) || parsed == 0 && !browserShortcut)
                throw new ArgumentException(browserShortcut ? "--port must be 0-65535." : "--port must be 1-65535.");
            port = parsed;
        }
        if (browserShortcut)
        {
            var ip = IPAddress.Loopback;
            if (this["--listen"] is { } requested && !IPAddress.TryParse(requested, out ip))
                throw new ArgumentException("--listen requires an IP address.");
            listen = new IPEndPoint(ip, port ?? listen.Port);
            port = null;
        }
        return new(BrowserOptions.Local with
        {
            Listen = listen, Certificate = this["--browser-cert"] is { } cert ? Path.GetFullPath(cert) : null,
            Key = this["--browser-key"] is { } key ? Path.GetFullPath(key) : null, PublicName = name
        }, browser, port, serving ? !Has("--browser-only") : null, Advertise: !Has("--no-advertise"),
            Name: this["--name"], Traverse: Traverse(),
            StartChecks: Command != "--stdio" && Environment.GetEnvironmentVariable("TCODE_DISABLE_STARTUP_CHECKS") != "1");
    }

    internal JsonObject? TakeBrowserRequest()
    {
        if (Command != "desktop" || !Has("--web") && !Has("--browser-listen") ||
            Interlocked.Exchange(ref browserRequested, 1) != 0) return null;
        var options = Hosting().Browser!;
        var request = new JsonObject { ["action"] = "start_once" };
        if (Has("--browser-listen") || Has("--listen") || Has("--port") || options.Certificate != null || options.PublicName != null)
        {
            request["listen"] = options.Listen.ToString();
            request["certificate"] = options.Certificate;
            request["key"] = options.Key;
            request["name"] = options.PublicName;
        }
        return request;
    }

    private JsonArray? Traverse()
    {
        if (sources.Count == 0) return null;
        if (sources.Contains("off") && sources.Count != 1)
            throw new ArgumentException("--traverse off cannot be combined with another source.");
        var result = new JsonArray();
        foreach (var item in sources.Distinct())
        {
            if (item == "off") break;
            var entry = new JsonObject { ["enabled"] = true, ["kind"] = "official" };
            if (item != "official")
            {
                if (!Uri.TryCreate(item, UriKind.Absolute, out var url) || url.Scheme is not ("https" or "http") ||
                    url.UserInfo.Length != 0 || url.Fragment.Length != 0)
                    throw new ArgumentException("Invalid --traverse URL.");
                entry["kind"] = "custom";
                entry["url"] = url.AbsoluteUri;
            }
            result.Add(entry);
        }
        return result;
    }
}
#endif
