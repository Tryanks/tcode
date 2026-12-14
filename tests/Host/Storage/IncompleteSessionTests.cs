using System.Text.Json.Nodes;

namespace Tcode.Host.Tests;

[TestClass]
public sealed class IncompleteSessionTests
{
    [TestMethod]
    [DataRow("""{"event":{"type":4}}""")]
    [DataRow("""{"type":false}""")]
    [DataRow("""{"event":{"type":" "}}""")]
    [DataRow("""{"type":"first","type":"last"}""")]
    public void InvalidLegacyTagsKeepTheirSourceWithoutEnteringTheEventStream(string line)
    {
        var preserved = LegacyCodec.ParseRecord(System.Text.Encoding.UTF8.GetBytes(line));
        Assert.AreEqual("unreadable_record", (string?)preserved["event"]!["type"]);
        Assert.AreEqual(line, (string?)preserved["event"]!["line"]);
    }

    [TestMethod]
    public async Task APartialIndexDoesNotHideHealthyThreadsOrGiveAgentsTheProfileAsAWorkingDirectory()
    {
        using var profile = new TemporaryProfile();
        var project = Directory.CreateDirectory(Path.Combine(profile.Root, "checkout")).FullName;
        var path = Path.Combine(profile.Root, "sessions.json");
        var index = new JsonObject
        {
            ["projects"] = new JsonArray(new JsonObject { ["id"] = "repo", ["name"] = "Notes", ["root"] = project }),
            ["sessions"] = JsonNode.Parse("""
                [
                  {"id":"notes","provider":"codex","title":"Notes","updated_at":1,"created_at":1},
                  {"id":"inside","provider":"codex","title":"Inside","project_id":"repo","updated_at":1,"created_at":1,
                   "pull_requests":[{"source":"created"},{"source":"tracked","key":{"number":7}}]}
                ]
                """)
        }.ToJsonString();
        await File.WriteAllTextAsync(path, index);
        await File.WriteAllTextAsync(Path.Combine(profile.Root, "notes.jsonl"),
            """{"ts":1,"event":{"type":"item_completed","id":"msg","content":{"kind":"user_message","text":"Archived note"}}}""");
        string? missing = null;
        for (int i = 0; i < 2; ++i)
        {
            await using var host = await ApplicationHost.OpenAsync(profile.Root);
            var thread = host.Session("notes");
            missing ??= thread.Cwd;
            Assert.AreEqual(missing, thread.Cwd);
            Assert.IsFalse(Directory.Exists(thread.Cwd));
            Assert.AreEqual(project, host.Session("inside").Cwd);
            Assert.AreEqual("tracked", (string?)host.Session("inside").Meta["pull_requests"]?[0]?["source"]);
            var result = await host.InvokeAsync(HostPeer.Local, "subscribe", "session_events", new() { ["session_id"] = "notes" });
            Assert.AreEqual("Archived note", (string?)result["content"]?["records"]?[0]?["event"]?["content"]?["text"]);
            Assert.AreEqual(index, await File.ReadAllTextAsync(path));
        }
    }

    [TestMethod]
    public async Task ASecondImageCanBeRequestedIndependentlyOfTheFirstWithABoundedInlineResponse()
    {
        using var profile = new TemporaryProfile();
        var log = """
            {"ts":44,"event":{"type":"item_completed","id":"tool","content":{"kind":"tool_call","name":"read","image_reads":[{"media_type":"image/png","data_base64":"AA=="},{"media_type":"image/png","data_base64":"AQID"}]}}}
            """;
        await File.WriteAllTextAsync(Path.Combine(profile.Root, "notes.jsonl"), log);
        await using var host = await ApplicationHost.OpenAsync(profile.Root);
        var target = new JsonObject { ["type"] = "item", ["item_id"] = "tool", ["session_id"] = "notes", ["image_index"] = 1 };
        var peer = new HostPeer("web:test", "browser");
        var inline = await host.InvokeAsync(peer, "query", "read_item_image", target);
        Assert.AreEqual("AQID", (string?)inline["content"]);
        target["max_bytes"] = 2;
        var error = await Assert.ThrowsAsync<ProtocolException>(() => host.InvokeAsync(peer, "query", "read_item_image", target));
        Assert.AreEqual("image_too_large", error.Code);
        target.Remove("max_bytes");
        await using var stream = await host.OpenOriginalAsync(peer, target);
        var copy = new byte[3];
        await stream.Input.ReadExactlyAsync(copy);
        CollectionAssert.AreEqual(new byte[] { 1, 2, 3 }, copy);
        target["image_index"] = 2;
        error = await Assert.ThrowsAsync<ProtocolException>(() => host.OpenOriginalAsync(peer, target));
        Assert.AreEqual("image_not_found", error.Code);
    }
}
