using System.Text.Json.Nodes;
using Microsoft.VisualStudio.TestTools.UnitTesting;
using Tcode.Host.Providers;

namespace Tcode.Host.Tests.Providers;

[TestClass]
public sealed class OpenCodeTests
{
    [TestMethod]
    public void NativeModelCatalogKeepsSlashIdsFiltersUnavailableRowsAndIncludesVariants()
    {
        var entries = JsonNode.Parse("""
            {"data":[{"providerID":"acme","id":"small/one","variants":[{"id":"low"},{"id":"high"}]},
             {"providerID":"acme","id":"old","status":"deprecated"},{"providerID":"acme","id":"off","enabled":false},
             {"providerID":"acme","id":"vector","type":"embedding"}]}
            """)!.AsObject();
        var target = OpenCodeSession.Reference("acme/small/one", "high");
        Assert.AreEqual("small/one", target.Text("id"));
        Assert.AreEqual("high", target.Text("variant"));
        var models = OpenCodeSession.Models(entries, target);
        Assert.HasCount(1, models);
        Assert.IsTrue(models[0].Flag("is_default"));
        Assert.AreEqual("acme/small/one", models[0].Text("id"));
        Assert.AreEqual("high", models[0]!.Rows("options").Single().Rows("options").Last().Text("value"));
        var usage = OpenCodeSession.StepUsage(JsonNode.Parse("""
            {"input":110,"output":25,"reasoning":10,"cache":{"read":5,"write":3}}
            """)!.AsObject(), 1000);
        Assert.AreEqual(153L, usage.Number("used_tokens"));
        Assert.AreEqual(35L, usage.Number("output_tokens"));
    }

    [TestMethod]
    public void CommandsSkillsAndAttachmentsUseTheCorrectDeliveryProtocol()
    {
        var commands = JsonNode.Parse("""[{"kind":"command","name":"test"},{"kind":"skill","name":"例"}]""")!.AsArray();
        var fields = JsonNode.Parse("""
            {"text":"/test   subject","attachments":[{"source_path":"doc/a.txt","media_type":"text/plain","data_base64":"eA=="},
            {"source_path":"local.bin","media_type":"application/octet-stream"}]}
            """)!.AsObject();
        var (route, payload) = OpenCodeSession.Prompt(fields, commands, false);
        Assert.AreEqual("command", route);
        Assert.AreEqual("test", payload.Text("name"));
        Assert.AreEqual("subject\n\nlocal.bin", payload.Text("text"));
        Assert.AreEqual("a.txt", payload.Rows("files").Single().Text("name"));
        Assert.AreEqual("data:text/plain;base64,eA==", payload.Rows("files").Single().Text("uri"));
        fields["text"] = "$例 sample";
        var (url, steer) = OpenCodeSession.Prompt(fields, commands, true);
        Assert.AreEqual("prompt", url);
        Assert.AreEqual("steer", steer.Text("delivery"));
        Assert.AreEqual(4L, steer.Rows("skills").Single().Object("mention").Number("end"));
        Assert.AreEqual("prompt", OpenCodeSession.Prompt(new JsonObject { ["text"] = "/unknown" }, commands, false).Route);
    }

    [TestMethod]
    public void RepliesKeepTypedFieldsAndRejectInvisibleAnswers()
    {
        var fields = JsonNode.Parse("""
            [{"key":"ok","type":"boolean"},{"key":"selected","type":"multiselect"},
             {"key":"amount","type":"number"},{"key":"invisible","hidden":true},{"key":"bad","type":"integer"}]
            """)!.AsArray();
        var answers = JsonNode.Parse("""
            {"ok":"true","selected":["a","b"],"amount":"1.25","invisible":"hidden","bad":"two"}
            """)!.AsObject();
        var response = OpenCodeSession.FormAnswer(fields.OfType<JsonObject>(), answers);
        Assert.IsTrue(JsonNode.DeepEquals(response, JsonNode.Parse("""{"ok":true,"selected":["a","b"],"amount":1.25}""")));
        var request = JsonNode.Parse("""{"action":"edit","metadata":{"files":[{"file":"old","status":"deleted","patch":"-before"}]}}""")!.AsObject();
        var approval = OpenCodeSession.ApprovalDetails(request, null, null);
        Assert.AreEqual("file_change", approval.Text("kind"));
        Assert.AreEqual("delete", approval.Rows("changes").Single().Text("kind"));
        Assert.AreEqual("-before", approval.Rows("changes").Single().Text("diff"));
    }

    [TestMethod]
    public void MergePreservesExistingMcpEntriesAndRejectsUnreadableConfigurations()
    {
        var endpoint = new McpEndpoint("work", new Uri("http://localhost:3456/test"), "temporary");
        var merged = OpenCodeServer.MergeConfig("""{"mcp":{"servers":{"native":{"enabled":false}}},"plugins":["local"]}""", [endpoint]);
        Assert.IsFalse(merged["mcp"]!["servers"]!["native"].Flag("enabled", true));
        Assert.AreEqual("Bearer temporary", merged["mcp"]!["servers"]!["work"]!.Object("headers").Text("Authorization"));
        Assert.AreEqual("local", merged.Strings("plugins").Single());
        Assert.ThrowsExactly<ProtocolException>(() => OpenCodeServer.MergeConfig("[null]", [endpoint]));
        Assert.AreEqual("test.agent/read", OpenCodeSession.ToolName("test_agent_read", ["test", "test.agent"]));
    }

    [TestMethod]
    public void FileProjectionKeepsRenamesAndValidatesNumberedReadResults()
    {
        var patch = new JsonObject { ["patchText"] = "*** Update File: old\n*** Move to: fresh\n*** Add File: two" };
        var changes = OpenCodeSession.Changes("patch", patch, null, null);
        Assert.HasCount(2, changes);
        Assert.AreEqual("rename", changes[0].Text("kind"));
        Assert.AreEqual("fresh", changes[0].Text("path"));
        var file = new JsonObject { ["path"] = "/tmp/example" };
        var read = ProviderContent.Tool("read", file, "Read file /tmp/example, lines 3-4\n3: three\n4: four", "completed");
        OpenCodeSession.NormalizeResult(read, "read", file, null);
        Assert.AreEqual(3L, read.Object("family").Number("first_line"));
        Assert.AreEqual("three\nfour", read.Text("output"));
        var malformed = "Read file /tmp/example, lines 3-5\n3: three\n4: four";
        read = ProviderContent.Tool("read", file, malformed, "completed");
        OpenCodeSession.NormalizeResult(read, "read", file, null);
        Assert.AreEqual(malformed, read.Text("output"));
    }
}
