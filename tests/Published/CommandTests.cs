using System.Text.Json.Nodes;

namespace Tcode.Published.Tests;

[TestClass]
public sealed class CommandTests
{
    [TestMethod]
    public async Task PublishedBinaryServesTheUiAndPairsANativeClientOnlyOnce()
    {
        await using var app = new Package();
        await app.Start(native: true);
        Assert.AreEqual("Tcode host ready (protocol 38)", await app.Command("server", "status"));
        var invite = (await app.Command("server", "pair")).Split('\n')[^1];
        Assert.IsTrue(invite.StartsWith("tcode://", StringComparison.Ordinal));
        var host = await app.Command("device", "--pair", invite, "--address", "127.0.0.1");
        Assert.AreEqual(64, host.Length);
        var hosts = await app.Command("device", "--list-hosts");
        StringAssert.StartsWith(hosts, host + "\t");
        Assert.AreNotEqual(0, (await app.Run("server", null, "pair")).Code);
        Assert.AreNotEqual(0, (await app.Run("second", null, "--pair", invite, "--address", "127.0.0.1")).Code);
        await app.Command("device", "--forget", host);
        Assert.AreEqual("", await app.Command("device", "--list-hosts"));
        await app.Stop();
        await AssertCanReopen(app);
    }

    private static async Task AssertCanReopen(Package app)
    {
        const string ping = """{"id":5,"payload":{"type":"query","content":{"type":"ping"}}}""";
        var result = await app.Run("server", ping, "--stdio");
        Assert.AreEqual(0, result.Code, result.Error);
        var response = JsonNode.Parse(result.Output)!["content"]!;
        Assert.AreEqual(5, (int)response["id"]!);
        Assert.AreEqual("pong", (string?)response["result"]!["Ok"]!["type"]);
    }

    [TestMethod]
    public async Task StdioRepliesBeforeEofAndPasswordIsReadOffTheCommandLine()
    {
        await using var app = new Package();
        StringAssert.Contains(await app.Command("server", "--version"), "protocol 38");
        var password = Guid.NewGuid().ToString("N");
        var (code, output, error) = await app.Run("server", password, "set-password", "--password-stdin");
        Assert.AreEqual(0, code, error);
        Assert.IsFalse((output + error).Contains(password, StringComparison.Ordinal));
        await AssertCanReopen(app);
    }
}
