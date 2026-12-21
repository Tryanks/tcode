using System.Text.Json.Nodes;
using Microsoft.VisualStudio.TestTools.UnitTesting;
using Tcode.Host.Providers;

namespace Tcode.Host.Tests.Providers;

[TestClass]
public sealed class CodexItemTests
{
    [TestMethod]
    public async Task CompactionReportsProgressWithoutSendingAnotherDeveloperMessage()
    {
        var events = new List<AgentEvent>();
        var binding = ProviderRecording.Bind("codex", events);
        // A recording has no outgoing pipe. Compaction must only publish local events.
        await using var session = new CodexSession(binding with
        {
            Launch = binding.Launch with { Instructions = "Use the project conventions." }
        });
        foreach (var phase in new[] { "started", "updated", "completed" })
            await session.ReceiveAsync(new JsonObject
            {
                ["method"] = "item/" + phase,
                ["params"] = new JsonObject { ["item"] = new JsonObject { ["type"] = "contextCompaction" } }
            });
        Assert.AreEqual(2, events.Count);
        Assert.IsTrue(events.All(e => e.Kind == AgentKind.ContextCompacted));
        Assert.IsTrue(events[0].Fields["in_progress"]!.GetValue<bool>());
        Assert.IsFalse(events[1].Fields["in_progress"]!.GetValue<bool>());
    }

    [TestMethod]
    public async Task BackgroundShellRetainsItsOutputUntilTheNativeCompletionArrives()
    {
        var events = new List<AgentEvent>();
        await using var session = new CodexSession(ProviderRecording.Bind("codex", events));
        ValueTask Receive(string json) => session.ReceiveAsync(JsonNode.Parse(json)!.AsObject());
        await Receive("""{"method":"turn/started","params":{"turn":{"id":"a"}}}""");
        await Receive("""
            {"method":"item/started","params":{"item":{"id":"run","type":"commandExecution","command":"collect","status":"inProgress"}}}
            """);
        await Receive("""{"method":"item/commandExecution/outputDelta","params":{"itemId":"run","delta":"one"}}""");
        await Receive("""{"method":"turn/completed","params":{"turn":{"id":"a","status":"completed"}}}""");
        Assert.IsFalse(events.Any(e => e.Kind == AgentKind.ItemCompleted));
        Assert.AreEqual("run", events.Single(e => e.Kind == AgentKind.ItemBackgrounded).Fields.Text("item_id"));
        await Receive("""{"method":"turn/started","params":{"turn":{"id":"b"}}}""");
        await Receive("""{"method":"turn/completed","params":{"turn":{"id":"b","status":"interrupted"}}}""");
        await Receive("""{"method":"item/commandExecution/outputDelta","params":{"itemId":"run","delta":" two"}}""");
        await Receive("""
            {"method":"item/completed","params":{"item":{"id":"run","type":"commandExecution","status":"completed","exitCode":0}}}
            """);
        Assert.AreEqual(1, events.Count(e => e.Kind == AgentKind.ItemStarted));
        Assert.AreEqual(1, events.Count(e => e.Kind == AgentKind.ItemBackgrounded));
        var command = events.Single(e => e.Kind == AgentKind.ItemCompleted).Fields.Object("content");
        Assert.AreEqual("collect", command.Text("command"));
        Assert.AreEqual("one two", command.Text("output"));
        Assert.AreEqual(0L, command.Number("exit_code"));
    }

    [TestMethod]
    public async Task InterruptedForegroundCommandDoesNotBecomeABackgroundTask()
    {
        var events = new List<AgentEvent>();
        await using var session = new CodexSession(ProviderRecording.Bind("codex", events));
        foreach (string json in new[]
        {
            """{"method":"turn/started","params":{"turn":{"id":"a"}}}""",
            """{"method":"item/started","params":{"item":{"id":"run","type":"commandExecution","command":"collect"}}}""",
            """{"method":"turn/completed","params":{"turn":{"id":"a","status":"interrupted"}}}"""
        }) await session.ReceiveAsync(JsonNode.Parse(json)!.AsObject());
        Assert.IsFalse(events.Any(e => e.Kind == AgentKind.ItemBackgrounded));
        Assert.AreEqual("interrupted", events.Single(e => e.Kind == AgentKind.ItemCompleted).Fields["content"].Text("status"));
    }

    [TestMethod]
    public void ToolOutputPreservesDistinctStructuredResultsAndIdentifiesActualImageFormats()
    {
        var source = JsonNode.Parse("""
            {"type":"mcpToolCall","server":"preview","tool":"snapshot","status":"completed","result":{
                "content":[{"type":"text","text":"{ \"ok\": true }"},
                           {"type":"image","mimeType":"image/png","data":"/9j/4AAQSkZJRgAB"}],
                "structuredContent":{"ok":true}}}
            """)!.AsObject();
        var item = CodexSession.ItemContent(source, true);
        Assert.AreEqual("preview/snapshot", item.Text("name"));
        Assert.AreEqual("{ \"ok\": true }", item.Text("output"));
        Assert.AreEqual("image/jpeg", item.Rows("image_reads").Single().Text("media_type"));
        source["result"]!["structuredContent"]!["ok"] = false;
        Assert.AreEqual("{ \"ok\": true }\n{\"ok\":false}", CodexSession.ItemContent(source, true).Text("output"));
        var blocks = JsonNode.Parse("""
            [{"type":"inputImage","imageUrl":"data:image/png;base64,iVBORw0KGgoAAAAN"},
             {"type":"input_image","image_url":"data:image/png;base64,iVBORw0KGgoAAAAN"},
             {"type":"file","uri":"data:image/png;base64,iVBORw0KGgoAAAAN"},
             {"type":"output_text","text":"three pictures"}]
            """)!.AsArray();
        var result = ProviderContent.Tool("inspect", null, blocks, "completed");
        Assert.AreEqual("three pictures", result.Text("output"));
        Assert.HasCount(3, result.Rows("image_reads").ToList());
    }

    [TestMethod]
    public void GeneratedPicturesAreAttachmentsAndNeverBecomeTranscriptText()
    {
        var item = CodexSession.ItemContent(JsonNode.Parse("""
            {"type":"imageGeneration","revisedPrompt":"cover","savedPath":"out.png","result":"iVBORw0KGgoAAAAN",
             "inputImages":[{"path":"in.png"}]}
            """)!.AsObject(), true);
        Assert.AreEqual("image_generation", item.Object("family").Text("type"));
        Assert.AreEqual("out.png", item.Rows("image_reads").Single().Text("source_path"));
        Assert.AreEqual("in.png", item.Object("input").Strings("input_images").Single());
        Assert.IsNull(item["output"]);
        var search = CodexSession.ItemContent(JsonNode.Parse("""
            {"type":"webSearch","query":"docs","action":{"type":"search"},"results":[{"url":"https://example.org/"}]}
            """)!.AsObject(), true);
        Assert.AreEqual("web_search", search.Object("family").Text("type"));
        Assert.Contains("example.org", search.Text("output")!);
    }

    [TestMethod]
    public void PatchSectionsKeepNamesAndDoNotSplitOnFileContents()
    {
        var add = CodexSession.FileChange(JsonNode.Parse("""
            {"path":"file.txt","kind":{"type":"add"},"diff":"first\nlast"}
            """)!.AsObject());
        Assert.AreEqual("@@ -0,0 +1,2 @@\n+first\n+last\n\\ No newline at end of file\n", add.Text("diff"));
        var remove = CodexSession.FileChange(JsonNode.Parse("""
            {"path":"file.txt","kind":{"type":"delete"},"diff":"last\n"}
            """)!.AsObject());
        Assert.AreEqual("@@ -1,1 +0,0 @@\n-last\n", remove.Text("diff"));
        const string section = "diff --git a/file b/part b/new b/part\nrename from file b/part\nrename to new b/part\n@@ -1 +1 @@\n-old\n+diff --git a/sample b/sample\n";
        var (changes, unread) = ProviderContent.Diff("preamble\n" + section);
        Assert.AreEqual("preamble\n", unread.Single());
        Assert.HasCount(1, changes);
        Assert.AreEqual("new b/part", changes[0].Text("path"));
        Assert.AreEqual("rename", changes[0].Text("kind"));
        Assert.AreEqual(section, changes[0].Text("diff"));
    }

    [TestMethod]
    public void StoppedCommandsAndTypedLinesPreserveTheirMeaning()
    {
        var result = CodexSession.ItemContent(JsonNode.Parse("""
            {"type":"commandExecution","command":"/bin/bash -lc 'echo hi'","status":"failed","exitCode":-1}
            """)!.AsObject(), true, stopped: true);
        Assert.AreEqual("echo hi", result.Text("command"));
        Assert.AreEqual("interrupted", result.Text("status"));
        Assert.IsNull(result["exit_code"]);
        var (pending, lines) = CodexSession.TypedLines("hel", "lx\bo\r\nignored\u0003ok\nlater");
        CollectionAssert.AreEqual(new[] { "hello", "ok" }, lines);
        Assert.AreEqual("later", pending);
    }

    [TestMethod]
    public void AsynchronousRepliesKeepWireIdsAndShowOnlyTheAnsweredQuestions()
    {
        string key = new JsonArray("request_user_input_async", "msg", 1).ToJsonString();
        var questions = new JsonArray(ProviderContent.Question("first", "Skip me"),
            ProviderContent.Question(key, "Pick\none"));
        var response = CodexSession.AsyncReply(questions, new JsonObject { [key] = new JsonArray("A", "B") });
        Assert.IsNotNull(response);
        Assert.AreEqual("> Pick one\n\nA, B", response.Value.Display);
        var wire = response.Value.Wire.Split('\n');
        Assert.AreEqual("<send_user_message_question_reply>", wire[0]);
        Assert.AreEqual(key, JsonNode.Parse(wire[1])![0].Text("questionItemId"));
        Assert.IsNull(CodexSession.AsyncReply(questions, new()));
    }
}
