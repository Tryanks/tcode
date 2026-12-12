using System.Text.Json.Nodes;
using Microsoft.VisualStudio.TestTools.UnitTesting;

namespace Tcode.Tests;

[TestClass]
public sealed class ImagePromptTests
{
    private static AgentRequest WithImages(Harness harness) => new(harness, ".", "Compare the pictures",
        Images: [new("first.png", "image/png", [0, 1, 2]), new("second.webp", "image/webp", [251, 255])]);

    private static async Task<JsonNode[]> Send(AgentRequest request, string frames)
    {
        using var input = new StringWriter();
        using var output = new StringReader(frames);
        static Task<bool> Deny(string description, CancellationToken token) => throw new AssertFailedException(description);
        var events = request.Provider == Harness.Acp
            ? new AcpSession(output, input, Deny).Run(request, CancellationToken.None)
            : new NativeTurn(request, input, output, Deny).Stream(CancellationToken.None);
        await events.ToArrayAsync();
        Assert.DoesNotContain("first.png", input.ToString());
        return input.ToString().Split('\n', StringSplitOptions.RemoveEmptyEntries)
            .Select(line => JsonNode.Parse(line)!).ToArray();
    }

    [TestMethod]
    public async Task CodexReceivesOrderedDataUrlsAfterTheUnmodifiedPrompt()
    {
        var request = WithImages(Harness.Codex);
        var frames = await Send(request, """
            {"id":1,"result":{}}
            {"id":2,"result":{"thread":{"id":"t"}}}
            {"id":3,"result":{"turn":{"id":"active"}}}
            {"method":"turn/completed","params":{"threadId":"t","turn":{"status":"completed"}}}
            """);
        var blocks = frames[^1]["params"]!["input"]!.AsArray();
        Assert.AreEqual(request.Prompt, (string?)blocks[0]?["text"]);
        Assert.AreEqual("image", (string?)blocks[1]?["type"]);
        Assert.AreEqual("data:image/png;base64,AAEC", (string?)blocks[1]?["url"]);
        Assert.AreEqual("data:image/webp;base64,+/8=", (string?)blocks[2]?["url"]);
    }

    [TestMethod]
    public async Task ClaudeReceivesBase64SourcesWithoutEmptyTextBlocks()
    {
        var frames = await Send(WithImages(Harness.Claude) with { Prompt = "" }, """
            {"type":"result","subtype":"success","result":"done"}
            """);
        var content = frames.Single()["message"]!["content"]!.AsArray();
        Assert.HasCount(2, content);
        Assert.AreEqual("image", (string?)content[0]?["type"]);
        Assert.AreEqual("base64", (string?)content[0]?["source"]?["type"]);
        Assert.AreEqual("image/png", (string?)content[0]?["source"]?["media_type"]);
        Assert.AreEqual("+/8=", (string?)content[1]?["source"]?["data"]);
    }

    [TestMethod]
    public async Task PiReceivesImagesSeparateFromTheMessage()
    {
        var request = WithImages(Harness.Pi);
        var frames = await Send(request, """
            {"type":"response","id":"state","success":true,"data":{"sessionId":"s"}}
            {"type":"agent_end"}
            """);
        var prompt = frames[^1];
        Assert.AreEqual(request.Prompt, (string?)prompt["message"]);
        Assert.AreEqual("image", (string?)prompt["images"]?[0]?["type"]);
        Assert.AreEqual("AAEC", (string?)prompt["images"]?[0]?["data"]);
        Assert.AreEqual("image/webp", (string?)prompt["images"]?[1]?["mimeType"]);
    }

    [TestMethod]
    public async Task AcpPassesImageContentOnlyToAgentsAdvertisingImageSupport()
    {
        var request = WithImages(Harness.Acp);
        var frames = await Send(request, """
            {"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1,"agentCapabilities":{"promptCapabilities":{"image":true}}}}
            {"jsonrpc":"2.0","id":2,"result":{"sessionId":"opened"}}
            {"jsonrpc":"2.0","id":3,"result":{"stopReason":"end_turn"}}
            """);
        var blocks = frames[^1]["params"]!["prompt"]!.AsArray();
        Assert.AreEqual(request.Prompt, (string?)blocks[0]?["text"]);
        Assert.AreEqual("image", (string?)blocks[1]?["type"]);
        Assert.AreEqual("image/png", (string?)blocks[1]?["mimeType"]);
        Assert.AreEqual("+/8=", (string?)blocks[2]?["data"]);

        using var input = new StringWriter();
        using var output = new StringReader("""{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1}}""");
        var session = new AcpSession(output, input, (_, _) => throw new AssertFailedException());
        await Assert.ThrowsAsync<NotSupportedException>(async () =>
            await session.Run(request, CancellationToken.None).ToArrayAsync());
        Assert.DoesNotContain("session/", input.ToString());
        Assert.DoesNotContain(request.Prompt, input.ToString());
    }
}
