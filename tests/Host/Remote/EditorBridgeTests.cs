using System.IO.Pipes;
using System.Text.Json;
using System.Text.Json.Nodes;
using Tcode.Remote;

namespace Tcode.Host.Tests;

[TestClass]
public sealed class EditorBridgeTests
{
    private static readonly string Machine = new('a', 64);
    private const string Alias = "tcode-aaaaaaaaaaaa";

    [TestMethod]
    public async Task SettingsPreserveCommentsNicknameAndIndependentConnections()
    {
        var folder = Directory.CreateTempSubdirectory();
        try
        {
            var data = Path.Combine(folder.FullName, "machine data 100%");
            var cli = Path.Combine(folder.FullName, "Application Folder", "Tcode");
            var settings = Path.Combine(folder.FullName, "settings.json");
            const string current = """
                {
                  // keep 随便
                  "ssh_connections": [
                    {"host":"my-machine", "args":["-v"]},
                    {"host":"tcode-aaaaaaaaaaaa","nickname":"自定义","args":["-F","old"], "projects":["/src"],},
                  ],
                  /* keep me */ "ui_font_size": 16,
                }
                """;
            await File.WriteAllTextAsync(settings, current);
            Assert.IsTrue(await EditorSettings.PrepareAsync(data, cli, settings, Machine, default));
            var updated = await File.ReadAllTextAsync(settings);
            StringAssert.Contains(updated, "// keep 随便");
            StringAssert.Contains(updated, "/* keep me */");
            var parsed = JsonNode.Parse(updated, documentOptions: new JsonDocumentOptions
                { AllowTrailingCommas = true, CommentHandling = JsonCommentHandling.Skip })!;
            Assert.AreEqual(16, (int?)parsed["ui_font_size"]);
            var entries = parsed["ssh_connections"]!.AsArray();
            Assert.HasCount(2, entries);
            Assert.AreEqual("-v", (string?)entries[0]?["args"]?[0]);
            Assert.AreEqual("自定义", (string?)entries[1]?["nickname"]);
            Assert.AreEqual("/src", (string?)entries[1]?["projects"]?[0]);
            var config = Path.Combine(data, "ssh", "config");
            Assert.AreEqual("-F", (string?)entries[1]?["args"]?[0]);
            Assert.AreEqual(config, (string?)entries[1]?["args"]?[1]);
            var ssh = await File.ReadAllTextAsync(config);
            StringAssert.Contains(ssh, "Host " + Alias);
            StringAssert.Contains(ssh, "100%%");
            StringAssert.Contains(ssh, "ssh-proxy " + Machine + " --data-dir ");
            StringAssert.Contains(ssh, "UserKnownHostsFile ");
            StringAssert.Contains(ssh, "StrictHostKeyChecking accept-new");
            Assert.IsFalse(await EditorSettings.PrepareAsync(data, cli, settings, Machine, default));
            Assert.AreEqual(updated, await File.ReadAllTextAsync(settings));
            await File.WriteAllTextAsync(settings, """{"ssh_connections":"invalid"}""");
            await Assert.ThrowsAsync<InvalidDataException>(() => EditorSettings.PrepareAsync(data, cli, settings, Machine, default));
            Assert.AreEqual("""{"ssh_connections":"invalid"}""", await File.ReadAllTextAsync(settings));
        }
        finally { folder.Delete(true); }
    }

    [TestMethod]
    public void NewSettingsAndHostNamesAreStableAndUnambiguous()
    {
        foreach (var value in new[] { "", "{}", """{"font":"test"}""", """{"ssh_connections":[]}""",
                     """{"ssh_connections":[{"host":"tcode-aaaaaaaaaaaa"}]}""" })
        {
            string added = EditorSettings.Update(value, Alias, "Mac", "/ssh/config");
            Assert.AreEqual(added, EditorSettings.Update(added, Alias, "Mac", "/ssh/config"));
            Assert.HasCount(1, JsonNode.Parse(added)!["ssh_connections"]!.AsArray());
        }
        Assert.Throws<InvalidDataException>(() => EditorSettings.Ssh("/tmp", "/app", [Machine, Machine[..12] + new string('b', 52)]));
        Assert.Throws<InvalidDataException>(() => EditorSettings.Ssh("/tmp", "app\nwrite", [Machine]));
        Assert.AreEqual("ssh://" + Alias + "/a%20b/%23%3F", EditorSettings.MachineUrl(Machine, "/a b/#?"));
        Assert.AreEqual("~/work/code", EditorBridge.RemotePath(@"C:\Users\Dev\work\code", "c:/users/dev/"));
        Assert.AreEqual("~", EditorBridge.RemotePath(@"C:\Users\Dev", @"C:\Users\Dev\"));
        Assert.AreEqual("/opt/a", EditorBridge.RemotePath("/opt/a", null));
        Assert.Throws<ArgumentException>(() => EditorBridge.RemotePath(@"C:\Users\Dev2", @"C:\Users\Dev"));
        Assert.Throws<ArgumentException>(() => EditorBridge.RemotePath(@"C:\Users\Dev\..\Other", @"C:\Users\Dev"));
    }

    [TestMethod]
    public async Task PipePeerIdentityAndControlMasterFlags()
    {
        var id = "tcode-test-" + Guid.NewGuid().ToString("N");
        using var limit = new CancellationTokenSource(TimeSpan.FromSeconds(10));
        const PipeOptions options = PipeOptions.Asynchronous | PipeOptions.CurrentUserOnly;
        await using var server = new NamedPipeServerStream(id, PipeDirection.InOut, 1, PipeTransmissionMode.Byte, options);
        await using var client = new NamedPipeClientStream(".", id, PipeDirection.InOut, options);
        await Task.WhenAll(server.WaitForConnectionAsync(limit.Token), client.ConnectAsync(limit.Token));
        EditorPeer.RequireOurExecutable(server);
        EditorPeer.RequireOurExecutable(client);
        Assert.IsTrue(EditorPeer.Master(["ssh", "-T", "-F", "/config", "-oControlMaster=yes", Alias]));
        Assert.IsTrue(EditorPeer.Master(["ssh", "-o", "controlmaster yes", Alias]));
        Assert.IsFalse(EditorPeer.Master(["ssh", "-F", "-oControlMaster=yes", Alias]));
        Assert.IsFalse(EditorPeer.Master(["ssh", Alias, "-oControlMaster=yes"]));
        Assert.IsFalse(EditorPeer.Master(["ssh", "-oControlMaster=no", Alias]));
    }
}
