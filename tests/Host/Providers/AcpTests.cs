using System.Text.Json.Nodes;
using Microsoft.VisualStudio.TestTools.UnitTesting;
using Tcode.Host.Providers;

namespace Tcode.Host.Tests.Providers;

[TestClass]
public sealed class AcpTests
{
    [TestMethod]
    public void ConfigOptionsFlattenGroupsKeepTheCatalogDefaultAndRemoveDisappearedEntries()
    {
        var registry = new AcpOptions("acp");
        registry.Ingest(JsonNode.Parse("""
            {"configOptions":[
              {"id":"llm","category":"model","name":"Model","type":"select","currentValue":"one",
                "options":[{"group":"local","name":"Local","options":[{"value":"one","name":"One"},{"value":"two","name":"Two"}]}]},
              {"id":"work","category":"mode","name":"Mode","type":"select","currentValue":"plan","options":[{"value":"plan","name":"Plan"}]},
              {"id":"reason","category":"thought_level","name":"Depth","type":"select","currentValue":"low","options":[{"value":"low","name":"Low"}]},
              {"id":"beta","name":"Beta features","type":"boolean","currentValue":false}]}
            """)!.AsObject());
        Assert.AreEqual("llm", registry.Get(AcpOptions.ModelId)!.ConfigId);
        Assert.AreEqual("plan", registry.Selections.Selected("acp:mode"));
        Assert.AreEqual("low", registry.Selections.Selected("reasoningEffort"));
        Assert.IsFalse(registry.Get("acp:cfg:beta")!.Value.GetValue<bool>());
        registry.Changed(AcpOptions.ModelId, "two");
        Assert.AreEqual("two", registry.Model);
        Assert.IsTrue(registry.Models[0].Flag("is_default"));
        Assert.IsFalse(registry.Models[1].Flag("is_default"));
        Assert.AreEqual("Local · Two", registry.Models[1].Text("display_name"));
        registry.Ingest(new JsonObject { ["configOptions"] = new JsonArray() });
        Assert.IsEmpty(registry.Descriptors);
        Assert.IsNull(registry.Model);
    }

    [TestMethod]
    public void AllFourPermissionIdsSurviveIncludingAnIdNamedCancel()
    {
        var choices = JsonNode.Parse("""
            [{"id":"once","kind":"allow_once"},{"id":"always","kind":"allow_always"},
             {"id":"cancel","kind":"reject_once"},{"id":"never","kind":"reject_always"}]
            """)!.AsArray();
        foreach (var option in choices)
        {
            var id = option.Text("id");
            var result = AcpSession.PermissionAnswer(choices, new JsonObject { ["option"] = id });
            Assert.AreEqual(id, result["outcome"].Text("optionId"));
        }
        Assert.AreEqual("cancelled", AcpSession.PermissionAnswer(choices, "cancel")["outcome"].Text("outcome"));
        Assert.AreEqual("cancel", AcpSession.PermissionAnswer(choices, new JsonObject { ["feedback"] = "stop" })["outcome"].Text("optionId"));
        Assert.ThrowsExactly<ProtocolException>(() => AcpSession.PermissionAnswer(choices, new JsonObject { ["option"] = "missing" }));
    }

    [TestMethod]
    public void PromptConvertsOnlyNegotiatedTypesAndKeepsSlashCommandsIntact()
    {
        var fields = JsonNode.Parse("""
            {"text":"help","attachments":[
             {"media_type":"image/png","data_base64":"AA==","source_path":"picture.png"},
             {"media_type":"text/plain","data_base64":"5aW9","source_path":"notes.txt"},
             {"media_type":"application/pdf","data_base64":"eA==","source_path":"test.pdf"}]}
            """)!.AsObject();
        var body = AcpSession.Prompt(fields, new JsonObject { ["image"] = true, ["embeddedContext"] = true }, "tools");
        Assert.AreEqual("image", body[1].Text("type"));
        Assert.AreEqual("好", body[2]!.Object("resource").Text("text"));
        Assert.AreEqual("eA==", body[3]!.Object("resource").Text("blob"));
        Assert.AreEqual("tools", body[4].Text("text"));
        fields["text"] = "/start";
        var plain = AcpSession.Prompt(fields, new(), "tools");
        Assert.HasCount(1, plain);
        Assert.AreEqual("/start\n\npicture.png\nnotes.txt\ntest.pdf", plain[0].Text("text"));
    }

    [TestMethod]
    public void CursorRepliesUseOfferedOptionIdsAndSurfaceUnrepresentableAnswers()
    {
        var dialog = JsonNode.Parse("""
            {"questions":[{"id":"first","prompt":"Pick","options":[{"id":"one","label":"First"},{"id":"two","label":"Second"}]}]}
            """)!.AsObject();
        var (reply, unsent) = CursorSession.Answers(dialog, new JsonObject { ["first"] = new JsonArray("Second", "other") });
        Assert.AreEqual("answered", reply["outcome"].Text("outcome"));
        Assert.AreEqual("two", reply["outcome"]!["answers"]![0]!.Strings("selectedOptionIds").Single());
        Assert.AreEqual("Pick", unsent.Single());
        Assert.AreEqual("cancelled", CursorSession.Answers(dialog, null).Reply["outcome"].Text("outcome"));
    }

    [TestMethod]
    public void AttachmentsPreserveEmptyFilesAndFallbackPathsWithoutDroppingOtherInputs()
    {
        var fields = JsonNode.Parse("""
            {"text":"review","attachments":[
             {"media_type":"text/plain","source_path":"empty.txt","data_base64":""},
             {"media_type":"application/javascript","source_path":"example.js","data_base64":"5aW9"},
             {"media_type":"text/plain","source_path":" bad-decoding.txt ","data_base64":"/w=="},
             {"media_type":"audio/mpeg","data_base64":"eA=="},
             {"media_type":"image/svg+xml","source_path":"icon.svg","data_base64":"eA=="}]}
            """)!.AsObject();
        var warnings = new List<string>();
        var prompt = AcpSession.Prompt(fields, new JsonObject { ["embeddedContext"] = true }, null, warnings.Add);
        Assert.HasCount(4, prompt);
        Assert.AreEqual("review\n\n bad-decoding.txt ", prompt[0].Text("text"));
        Assert.AreEqual("", prompt[1].Object("resource").Text("text"));
        Assert.AreEqual("好", prompt[2].Object("resource").Text("text"));
        Assert.AreEqual("x", prompt[3].Object("resource").Text("text"));
        Assert.Contains("audio/mpeg", warnings.Single());
        var files = OpenCodeSession.Prompt(fields, [], false).Body.Rows("files");
        CollectionAssert.AreEqual(new[] { "empty.txt", "example.js", " bad-decoding.txt ", "icon.svg" },
            files.Select(f => f.Text("name")).ToArray());
    }

    [TestMethod]
    public async Task ClientReadsOneBasedLinesAndCapturesFullFileWrites()
    {
        var cwd = Directory.CreateDirectory(Path.Combine(AppContext.BaseDirectory, "provider-tests", Guid.NewGuid().ToString("N")));
        try
        {
            var edits = new List<(string Path, string? Before, string After)>();
            await using var client = new AcpClient(cwd.FullName, default, (path, before, after) => edits.Add((path, before, after)));
            var file = new JsonObject { ["path"] = "doc/sample", ["content"] = "first\r\n好\r\nlast\r\n" };
            await client.HandleAsync("fs/write_text_file", file, default);
            file["line"] = 2;
            file["limit"] = 1;
            var read = await client.HandleAsync("fs/read_text_file", file, default);
            Assert.AreEqual("好", read.Text("content"));
            file["content"] = "";
            await client.HandleAsync("fs/write_text_file", file, default);
            Assert.IsNull(edits[0].Before);
            Assert.AreEqual(edits[0].After, edits[1].Before);
            Assert.AreEqual("", await File.ReadAllTextAsync(edits[1].Path));
            const string original = "\uFEFFone\r\ntwo\rthree\n";
            file["content"] = original;
            await client.HandleAsync("fs/write_text_file", file, default);
            file["line"] = 1;
            file["limit"] = 2;
            var ranged = await client.HandleAsync("fs/read_text_file", file, default);
            Assert.AreEqual("\uFEFFone\ntwo\rthree", ranged.Text("content"));
            file.Remove("line");
            file.Remove("limit");
            var full = await client.HandleAsync("fs/read_text_file", file, default);
            Assert.AreEqual(original, full.Text("content"));
        }
        finally { cwd.Delete(true); }
    }

    [TestMethod]
    public async Task ClientWaitsForRealTerminalDrainsBoundedOutputAndReleasesHandle()
    {
        using var lifetime = new CancellationTokenSource(TimeSpan.FromSeconds(25));
        var cancel = lifetime.Token;
        await using var client = new AcpClient(AppContext.BaseDirectory, cancel, (_, _, _) => { });
        var ticket = await client.HandleAsync("terminal/create", new JsonObject
        {
            ["command"] = "dotnet", ["args"] = new JsonArray("--version"), ["outputByteLimit"] = 4
        }, cancel);
        var result = await client.HandleAsync("terminal/wait_for_exit", ticket, cancel);
        Assert.AreEqual(0L, result.Number("exitCode"));
        var output = await client.HandleAsync("terminal/output", ticket, cancel);
        Assert.IsTrue(output.Flag("truncated"));
        Assert.AreEqual(4, output.Text("output")!.Length);
        Assert.IsTrue(JsonNode.DeepEquals(result, output["exitStatus"]));
        await client.HandleAsync("terminal/release", ticket, cancel);
        Assert.IsNull(client.Output(ticket.Text("terminalId")!));
    }

    [TestMethod]
    public void DiffsIncludeHunkOffsetsAndTheRealCreateOrDeleteHeader()
    {
        var edits = AcpSession.FileChanges(JsonNode.Parse("""
            {"kind":"edit","content":[
              {"type":"diff","path":"in.txt","oldText":"hello","newText":"bye","_meta":{"details":[{"old_line":10,"new_line":12}]}},
              {"type":"diff","path":"new.txt","newText":"hello"}]}
            """)!.AsObject());
        Assert.AreEqual("--- a/in.txt\n+++ b/in.txt\n@@ -10,1 +12,1 @@\n-hello\n+bye\n", edits[0].Text("diff"));
        Assert.StartsWith("--- /dev/null\n+++ b/new.txt\n", edits[1].Text("diff")!);
    }
}
