using System.Diagnostics;
using System.Net;
using System.Net.Http.Json;
using System.Net.Sockets;
using System.Security.Cryptography;
using System.Text.Json.Nodes;
using Fuju;
using Fuju.Testing;
using Tcode.Host;
using Tcode.Host.Web;

namespace Tcode.Tests;

[TestClass, DoNotParallelize]
public sealed class PreviousReleaseTests
{
    private const string Initial = "欢迎 • ようこそ • hello";
    private const string Edited = "Updated • 欢迎 • ようこそ";
    private static readonly TimeSpan Limit = TimeSpan.FromSeconds(30);

    [TestMethod]
    public async Task UpgradeRetainsThePairedDeviceTheDraftAndTheBrowserPassword()
    {
        using var timeout = new CancellationTokenSource(TimeSpan.FromSeconds(90));
        var cancel = timeout.Token;
        var root = Directory.CreateTempSubdirectory("tcode-release-");
        var previous = Environment.GetEnvironmentVariable("TCODE_DATA_DIR");
        try
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", root.CreateSubdirectory("device").FullName);
            var profile = root.CreateSubdirectory("host").FullName;
            var project = root.CreateSubdirectory("worktree").FullName;
            var password = Guid.NewGuid().ToString("N");
            var port = Port();
            var (id, session) = await StartOnRelease(root, profile, project, port, password, cancel);
            var database = Path.Join(profile, "tcode.db");
            byte[] original = SHA256.HashData(File.ReadAllBytes(database));
            var bundle = root.CreateSubdirectory("web").FullName;
            File.WriteAllText(Path.Join(bundle, "index.html"), "<title>Tcode</title>");
            var browser = new BrowserOptions(new IPEndPoint(IPAddress.Loopback, 0), bundle);
            var options = new HostOptions(Port: port, RemoteEnabled: true, Advertise: false,
                Name: "Notebook", Traverse: [], Browser: browser, WebEnabled: true);
            await using (var host = await ApplicationHost.OpenAsync(profile, options: options, cancel: cancel))
            {
                await SignIn(host, password, cancel);
                EditInWorkspace(id, session, "Version 38", Edited, "After upgrade");
            }
            await using var reopened = await ApplicationHost.OpenAsync(profile,
                options: new(RemoteEnabled: false, WebEnabled: false), cancel: cancel);
            var saved = reopened.Session(session);
            Assert.AreEqual(project, saved.Cwd);
            Assert.AreEqual("After upgrade", saved.Meta.Required("title"));
            Assert.AreEqual(Edited, saved.Meta.Required("draft_text"));
            CollectionAssert.AreEqual(original, SHA256.HashData(File.ReadAllBytes(database)));
        }
        finally
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", previous);
            root.Delete(true);
        }
    }

    private static ushort Port()
    {
        using var udp = new UdpClient(new IPEndPoint(IPAddress.Loopback, 0));
        return (ushort)((IPEndPoint)udp.Client.LocalEndPoint!).Port;
    }

    private static async Task<(string Id, string Session)> StartOnRelease(DirectoryInfo root, string profile,
        string project, ushort port, string password, CancellationToken cancel)
    {
        var command = new ProcessStartInfo(Environment.GetEnvironmentVariable("TCODE_RELEASE_058")!)
        {
            RedirectStandardOutput = true, RedirectStandardError = true, UseShellExecute = false,
            WorkingDirectory = root.FullName,
            ArgumentList = { "serve", "--name", "Notebook", "--data-dir", profile, "--port", port.ToString(),
                "--browser-listen", "127.0.0.1:0", "--traverse", "off" }
        };
        command.Environment.Clear();
        command.Environment["TCODE_AGENTS"] = "codex";
        command.Environment["TCODE_PASSWORD"] = password;
        command.Environment["HOME"] = root.FullName;
        command.Environment["PATH"] = "/usr/bin:/bin";
        using var old = Process.Start(command)!;
        var output = old.StandardOutput.BaseStream.CopyToAsync(Stream.Null, cancel);
        var error = old.StandardError.ReadToEndAsync(cancel);
        try
        {
            var file = Path.Join(profile, "invitation.json");
            while (!File.Exists(file))
            {
                if (old.HasExited) Assert.Fail(await error);
                await Task.Delay(50, cancel);
            }
            var invitation = (string)JsonNode.Parse(await File.ReadAllTextAsync(file, cancel))!["invite"]!;
            var id = await Connection.PairAsync(invitation, "127.0.0.1");
            var session = await StartDraft(id, project, cancel);
            EditInWorkspace(id, session, "Notebook review", Initial, "Version 38", Edited);
            using var interrupt = Process.Start("kill", $"-INT {old.Id}")!;
            await interrupt.WaitForExitAsync(cancel);
            await old.WaitForExitAsync(cancel);
            await output;
            Assert.AreEqual(0, old.ExitCode, await error);
            return (id, session);
        }
        finally
        {
            if (!old.HasExited)
            {
                old.Kill(entireProcessTree: true);
                await old.WaitForExitAsync();
            }
        }
    }

    private static async Task<string> StartDraft(string id, string project, CancellationToken cancel)
    {
        await using var link = new Connection();
        await link.StartAsync(id, _ => { }, _ => { });
        async Task<string> Command(string name, JsonObject payload)
        {
            var response = await link.RequestAsync("command", name, payload, cancel);
            return (string)response!["content"]!;
        }
        var projectId = await Command("create_project", new() { ["root"] = project });
        var session = await Command("start_draft", new() { ["project_id"] = projectId, ["cwd"] = project });
        var draft = await link.RequestAsync("command", "set_draft_text", new JsonObject
            { ["session_id"] = session, ["text"] = Initial }, cancel);
        Assert.AreEqual("unit", (string?)draft?["type"]);
        var reply = await link.RequestAsync("command", "rename_session",
            new JsonObject { ["session_id"] = session, ["title"] = "Notebook review" }, cancel);
        Assert.AreEqual("unit", (string?)reply?["type"]);
        var path = Path.Join(project, "notes.bin");
        var data = RandomNumberGenerator.GetBytes(9000);
        File.WriteAllBytes(path, data);
        using var output = new MemoryStream();
        await link.CopyOriginalAsync(new JsonObject { ["type"] = "file", ["path"] = path }, output, cancel);
        CollectionAssert.AreEqual(data, output.ToArray());
        return session;
    }

    private static void EditInWorkspace(string id, string session, string before, string draft, string after, string? edit = null)
    {
        var view = new Workspace(id, () => { });
        using var app = UITest.Mount(() => view, new Size(1200, 800));
        try
        {
            view.RequestThread(session, null);
            app.RunUntil(() => view.Online && view.GroupThreads(before).Any(), Limit);
            Assert.AreEqual(draft, (string?)view.GroupThreads(before).Single()["draft_text"]);
            Assert.AreEqual("unit", (string?)app.Await(view.SendCommand("rename_session",
                new() { ["session_id"] = session, ["title"] = after }), Limit)?["type"], view.Error);
            app.RunUntil(() => view.GroupThreads(after).Any(), Limit);
            if (edit != null)
            {
                var result = app.Await(view.SendCommand("set_draft_text",
                    new() { ["session_id"] = session, ["text"] = edit }), Limit);
                Assert.AreEqual("unit", (string?)result?["type"], view.Error);
                app.RunUntil(() => view.GroupThreads(after).Any(thread => (string?)thread["draft_text"] == edit), Limit);
            }
        }
        finally { app.Await(view.ShutDownForQuit(), Limit); }
    }

    private static async Task SignIn(HostRuntime host, string password, CancellationToken cancel)
    {
        var result = await host.InvokeAsync(HostPeer.Local, "query", "browser_access", new(), cancel);
        var status = result["content"]!.AsObject();
        var uri = new Uri(status.Required("address"));
        var fingerprint = status.Required("fingerprint");
        using var handler = new HttpClientHandler
        {
            ServerCertificateCustomValidationCallback = (_, cert, _, _) =>
                cert?.GetCertHashString(HashAlgorithmName.SHA256) == fingerprint,
            UseProxy = false
        };
        using var http = new HttpClient(handler) { BaseAddress = uri };
        http.DefaultRequestHeaders.Add("Origin", uri.GetLeftPart(UriPartial.Authority));
        using var response = await http.PostAsJsonAsync("/auth/login",
            new { device_name = "Office", password, cookie = true }, cancel);
        Assert.AreEqual(HttpStatusCode.OK, response.StatusCode);
        Assert.IsTrue(handler.CookieContainer.GetCookies(uri).Cast<Cookie>().Single() is { Secure: true, HttpOnly: true });
    }
}
