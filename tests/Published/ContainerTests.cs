#if CONTAINER_TESTS
using System.Diagnostics;
using System.Text.Json.Nodes;

namespace Tcode.Published.Tests;

[TestClass, DoNotParallelize]
public sealed class ContainerTests
{
    private const string App = "tcode-tests:local";
    private const string Relay = "tcode-traverse-tests:local";
    private readonly string name = "tcode-" + Guid.NewGuid().ToString("N");

    private static async Task<(int Code, string Text)> Run(string? input, params string[] args)
    {
        var start = new ProcessStartInfo("docker")
        {
            RedirectStandardOutput = true, RedirectStandardError = true, RedirectStandardInput = true, UseShellExecute = false
        };
        foreach (var arg in args) start.ArgumentList.Add(arg);
        using var process = Process.Start(start)!;
        var output = process.StandardOutput.ReadToEndAsync();
        var error = process.StandardError.ReadToEndAsync();
        try
        {
            if (input != null) await process.StandardInput.WriteLineAsync(input);
            process.StandardInput.Close();
            using var timeout = new CancellationTokenSource(TimeSpan.FromSeconds(90));
            await process.WaitForExitAsync(timeout.Token);
            return (process.ExitCode, (await (process.ExitCode == 0 ? output : error)).Trim());
        }
        finally { if (!process.HasExited) process.Kill(entireProcessTree: true); }
    }

    private static async Task<string> Docker(params string[] args)
    {
        var (code, output) = await Run(null, args);
        Assert.AreEqual(0, code, output);
        return output;
    }

    [TestCleanup]
    public async Task Cleanup()
    {
        await Run(null, "rm", "-f", name);
        await Run(null, "volume", "rm", name);
    }

    [TestMethod]
    public async Task NativePairingSurvivesRestartAndTheOldVolumeCanStillBeRead()
    {
        string[] image = ["-v", name + ":/data", "-e", "TCODE_AGENTS=", "-e", "PUID=1003", "-e", "PGID=1005",
            "-e", "TCODE_DISABLE_STARTUP_CHECKS=1", App];
        string[] execute = ["exec", "-u", "1003:1005", name, "/opt/tcode/Tcode"];
        await Docker(["create", "--network", "none", "--name", name, .. image, "serve", "--no-web", "--name", "Studio",
            "--no-advertise", "--port", "47420", "--traverse", "off"]);
        var source = Directory.CreateTempSubdirectory("tcode-image-");
        try
        {
            await File.WriteAllTextAsync(Path.Combine(source.FullName, "sessions.json"), """
                {"projects":[{"id":"p","name":"Studio","root":"/projects","created_at":1}],
                 "sessions":[{"id":"s","title":"Before upgrade","provider":"codex","project_id":"p",
                              "cwd":"/projects","created_at":2,"updated_at":3}]}
                """);
            await Docker("cp", source.FullName, name + ":/data/tcode");
        }
        finally { source.Delete(true); }

        async Task Start()
        {
            await Docker("start", name);
            for (int i = 0; i < 60; i++)
            {
                if ((await Run(null, [.. execute, "status"])).Code == 0) return;
                if (await Docker("inspect", "-f", "{{.State.Running}}", name) == "false") break;
                await Task.Delay(500);
            }
            Assert.Fail("Host did not come online. " + await Docker("logs", name));
        }

        async Task Stop()
        {
            await Docker("stop", "-t", "20", name);
            Assert.AreEqual("0", await Docker("inspect", "-f", "{{.State.ExitCode}}", name));
        }

        await Start();
        Assert.AreEqual("1003:1005", await Docker("exec", name, "stat", "-c", "%u:%g", "/data/tcode"));
        var invitation = (await Docker([.. execute, "pair"])).Split('\n')[^1];
        string[] pair = [.. execute, "--pair", invitation, "--address", "127.0.0.1", "--data-dir"];
        string peer = await Docker([.. pair, "/data/client"]);
        Assert.AreEqual(64, peer.Length);
        Assert.AreNotEqual(0, (await Run(null, [.. pair, "/data/other"])).Code);
        await Stop();
        await Start();
        Assert.AreEqual(peer + "\tStudio", await Docker([.. execute, "--list-hosts", "--data-dir", "/data/client"]));
        await Stop();

        await Docker("rm", name);
        const string request = """{"id":1,"payload":{"type":"query","content":{"type":"thread_family","content":{"session_id":"s"}}}}""";
        var (code, reply) = await Run(request, ["run", "-i", "--rm", "--network", "none", .. image, "--stdio"]);
        Assert.AreEqual(0, code, reply);
        var sessions = JsonNode.Parse(reply)!["content"]!["result"]!["Ok"]!["content"]!["sessions"]!.AsArray();
        Assert.AreEqual(1, sessions.Count);
        Assert.AreEqual("Before upgrade", (string?)sessions[0]!["title"]);
    }

    [TestMethod]
    public async Task SelfHostedRelayCanWriteItsOwnVolumeAndServeHealthChecks()
    {
        await Docker("run", "-d", "--name", name, "--network", "none", "-v", name + ":/var/lib/tcode-traverse",
            Relay, "--dev", "--http-bind", "127.0.0.1:8080", "--data-dir", "/var/lib/tcode-traverse");
        Assert.AreEqual("ok", await Docker("exec", name, "curl", "-fsS", "--retry-connrefused", "--retry", "5",
            "http://127.0.0.1:8080/healthz"));
        await Docker("exec", name, "test", "-s", "/var/lib/tcode-traverse/pkarr.db");
        await Docker("stop", "-t", "20", name);
        Assert.AreEqual("0", await Docker("inspect", "-f", "{{.State.ExitCode}}", name));
    }
}
#endif
