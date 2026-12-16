using System.Text.Json.Nodes;
using Tcode.Host;

namespace Tcode.Tests;

internal static class PairedHosts
{
    internal static Task Run(Action<HostRuntime[], string[]> exercise)
        => RunAsync((hosts, ids) => { exercise(hosts, ids); return Task.CompletedTask; });

    internal static async Task RunAsync(Func<HostRuntime[], string[], Task> exercise, Func<string[], Task>? afterClose = null)
    {
        var root = Directory.CreateTempSubdirectory("tcode-phone-");
        var previous = Environment.GetEnvironmentVariable("TCODE_DATA_DIR");
        try
        {
            string profile = root.CreateSubdirectory("client").FullName;
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", profile);
            File.WriteAllText(Path.Join(profile, "mobile.json"), """{"language":"en"}""");
            string[] paths;
            await using (var studio = await Open(root, "Studio"))
            await using (var laptop = await Open(root, "Laptop"))
            {
                var ids = new[] { await Pair(studio), await Pair(laptop) };
                Assert.AreNotEqual(ids[0], ids[1]);
                paths = [studio.DataDirectory, laptop.DataDirectory];
                await exercise([studio, laptop], ids);
            }
            if (afterClose != null) await afterClose(paths);
        }
        finally
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", previous);
            root.Delete(true);
        }
    }

    private static async Task<HostRuntime> Open(DirectoryInfo root, string name)
    {
        string path = root.CreateSubdirectory(name).FullName;
        File.WriteAllText(Path.Combine(path, "sessions.json"), new JsonObject
        {
            ["projects"] = new JsonArray(),
            ["sessions"] = new JsonArray(new JsonObject
            {
                ["id"] = "review", ["provider"] = "codex", ["title"] = name,
                ["cwd"] = path, ["created_at"] = 100, ["updated_at"] = 101
            })
        }.ToJsonString());
        return await ApplicationHost.OpenAsync(path, options: new(Port: 0, RemoteEnabled: true,
            Advertise: false, Name: name, Traverse: []));
    }

    internal static async Task<string> Pair(HostRuntime host)
    {
        var answer = await host.InvokeAsync(HostPeer.Local, "query", "hosting",
            new JsonObject { ["action"] = Wire.Tag("new_invitation") });
        return await Connection.PairAsync(answer["content"]!["invite"]!.GetValue<string>(), "127.0.0.1");
    }
}
