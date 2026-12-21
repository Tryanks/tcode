#if TCODE_DESKTOP
using System.Text;
using System.Text.Json.Nodes;
using Net.Codecrete.QrCodeGenerator;
using Tcode.Host;

namespace Tcode;

internal static class DesktopCommands
{
    internal static async Task<int> RunAsync(DesktopOptions options, string? password)
    {
        if (options.Command == "status")
        {
            using var timeout = new CancellationTokenSource(TimeSpan.FromSeconds(5));
            await using var host = await LocalEndpoint.ConnectAsync(ProfilePaths.DataDirectory, 500, timeout.Token)
                ?? throw new IOException("No local Tcode host is running.");
            Console.WriteLine($"Tcode host ready (protocol {Wire.Version})");
            return 0;
        }
        if (options.Command == "pair")
        {
            await InvitationAsync(options);
            return 0;
        }
        if (options.Command == "set-password")
        {
            if (password == null) throw new ArgumentException("Supply --password-stdin or TCODE_PASSWORD.");
            await ApplicationHost.SetPasswordAsync(ProfilePaths.DataDirectory, password, options.Has("--revoke-tokens"));
            Console.WriteLine("Browser password updated.");
            return 0;
        }
        if (options.Command != "desktop") return await DesktopHost.RunAsync(options, password);
        if (options["--pair"] is { } invitation)
        {
            Console.WriteLine(await Connection.PairAsync(invitation, options["--address"]));
            return 0;
        }
        if (options["--forget"] is { } id)
        {
            await Connection.ForgetAsync(id);
            return 0;
        }
        var hosts = await Connection.ListHostsAsync();
        if (options.Has("--list-hosts"))
        {
            foreach (var host in hosts)
                Console.WriteLine($"{host?["host_id"]}\t{host?["name"]}");
            return 0;
        }
        if (!hosts.Any(host => (string?)host?["host_id"] == options["--connect"]))
            throw new ArgumentException("Unknown machine. Add it from Machines or use Tcode --pair.");
        return -1;
    }

    private static async Task InvitationAsync(DesktopOptions options)
    {
        using var timeout = new CancellationTokenSource(TimeSpan.FromSeconds(30));
        await using var endpoint = await LocalEndpoint.ConnectAsync(ProfilePaths.DataDirectory, 500, timeout.Token)
            ?? throw new IOException("Start Tcode serve or enable remote access on this computer first.");
        var space = options["--space"];
        var query = options.Has("--browser")
            ? Wire.Tag("browser_invitation", new JsonObject { ["access"] = space == null ? "view" : "space", ["space_id"] = space })
            : Wire.Tag("hosting", new JsonObject { ["action"] = Wire.Tag(options.Has("--new") ? "new_invitation" : "state") });
        var request = new JsonObject { ["id"] = 1, ["payload"] = Wire.Tag("query", query) };
        await endpoint.WriteAsync(Encoding.UTF8.GetBytes(request.ToJsonString() + "\n"), timeout.Token);
        using var reader = new StreamReader(endpoint);
        var response = JsonNode.Parse(await reader.ReadLineAsync(timeout.Token) ?? throw new EndOfStreamException());
        var result = response?["content"]?["result"];
        if (result?["Err"] is { } error) throw new IOException((string?)error["message"] ?? "Remote hosting is unavailable.");
        if (options.Has("--browser"))
        {
            Console.WriteLine((string?)result?["Ok"]?["content"]?["code"] ?? throw new IOException("No browser code was issued."));
            return;
        }
        var link = (string?)result?["Ok"]?["content"]?["invite"]
            ?? throw new IOException("No current invitation. Enable pairing under Settings → Remote and run Tcode pair --new.");
        var code = QrCode.EncodeText(link, QrCode.Ecc.Medium);
        for (int y = -4; y < code.Size + 4; y += 2)
        {
            for (int x = -4; x < code.Size + 4; x++)
                Console.Write((code.GetModule(x, y), code.GetModule(x, y + 1)) switch
                {
                    (true, true) => ' ', (true, false) => '▄', (false, true) => '▀', _ => '█'
                });
            Console.WriteLine();
        }
        Console.WriteLine(link);
    }
}
#endif
