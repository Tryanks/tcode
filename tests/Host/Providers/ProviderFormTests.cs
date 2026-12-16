using System.Text.Json.Nodes;
using Microsoft.VisualStudio.TestTools.UnitTesting;
using Tcode.Host.Providers;

namespace Tcode.Host.Tests.Providers;

[TestClass]
public sealed class ProviderFormTests
{
    [TestMethod]
    public void ClaudePreservesFieldOrderAndConvertsChoicePrefillsToLabels()
    {
        var request = JsonNode.Parse("""
            {"mode":"form","mcp_server_name":"deployer","message":"Where should this go?",
             "property_order":["region","replicas","public","tier","zones"],
             "requested_schema":{"properties":{
              "public":{"type":"boolean","default":true},
              "region":{"type":"string","title":"Region","description":"A region code","default":"eu-west"},
              "replicas":{"type":"integer","default":2},
              "tier":{"type":"string","oneOf":[{"const":"std","title":"Standard"},{"const":"pro","title":"Professional"}],"default":"pro"},
              "zones":{"type":"array","items":{"type":"string","enum":["a","b","c"]}}},"required":["region"]}}
            """)!.AsObject();
        var form = new ProviderForm(request, false);
        Assert.AreEqual("region", form.Questions[0].Text("id"));
        Assert.AreEqual("deployer: Where should this go?\n\nA region code", form.Questions[0].Text("question"));
        Assert.IsFalse(form.Questions[0].Flag("optional", true));
        Assert.AreEqual("2", form.Questions[1].Text("prefill"));
        Assert.AreEqual("true", form.Questions[2].Text("prefill"));
        Assert.AreEqual("Professional", form.Questions[3].Text("prefill"));
        Assert.IsTrue(form.Questions[4].Flag("multi_select"));
        var result = form.Answer(new JsonObject
        {
            ["region"] = "eu-west", ["replicas"] = "3", ["public"] = "false",
            ["tier"] = "Standard", ["zones"] = new JsonArray("c", "a")
        });
        Assert.IsTrue(JsonNode.DeepEquals(JsonNode.Parse("""
            {"region":"eu-west","replicas":3,"public":false,"tier":"std","zones":["c","a"]}
            """), result["content"]));
        Assert.AreEqual("ask me", form.Answer(new() { ["replicas"] = "ask me" }).Object("content").Text("replicas"));
        request["mode"] = "url";
        Assert.ThrowsExactly<NotSupportedException>(() => new ProviderForm(request, false));
    }

    [TestMethod]
    public void CodexRejectsBadTypesWithoutSendingThemAndKeepsOtherFields()
    {
        var form = new ProviderForm(JsonNode.Parse("""
            {"mode":"form","serverName":"deploy","requestedSchema":{"required":["replicas"],"properties":{
              "advanced":{"type":"object"},"region":{"type":"string","enum":["us","uk"],"enumNames":["US","UK"]},
              "replicas":{"type":"integer"},"visible":{"type":"boolean"},"budget":{"type":"number"}}}}
            """)!.AsObject(), true);
        Assert.HasCount(4, form.Questions);
        var values = new JsonObject { ["region"] = "US", ["budget"] = "NaN", ["visible"] = "TRUE" };
        var failure = Assert.ThrowsExactly<ProtocolException>(() => form.Answer(values));
        Assert.AreEqual("invalid_answer", failure.Code);
        Assert.Contains("deploy: replicas", failure.Message);
        Assert.Contains("deploy: budget", failure.Message);
        Assert.AreEqual("US", form.Questions[0].Text("prefill"));
        values["replicas"] = "2";
        values["budget"] = "0.125";
        Assert.IsTrue(JsonNode.DeepEquals(JsonNode.Parse("""
            {"replicas":2,"region":"us","visible":true,"budget":0.125}
            """), form.Answer(values)["content"]));
        values["region"] = "missing";
        Assert.ThrowsExactly<ProtocolException>(() => form.Answer(values));
        var link = new ProviderForm(new JsonObject { ["mode"] = "url", ["url"] = "https://example.org/" }, true);
        Assert.AreEqual("MCP: open link", link.Questions[0].Text("header"));
        Assert.AreEqual("cancel", link.Answer(new()).Text("action"));
        Assert.AreEqual("accept", link.Answer(new() { ["url"] = "I've opened the link" }).Text("action"));
    }

    [TestMethod]
    public async Task ClaudeForwardsWorktreeHooksAndWithdrawsPermissionAndQuestionRequests()
    {
        var events = new List<AgentEvent>();
        await using var session = new ClaudeSession(ProviderRecording.Bind("claude_code", events), ClaudeModels.Bundled);
        async Task Request(string id, string body) => await session.ReceiveAsync(new JsonObject
        {
            ["type"] = "control_request", ["request_id"] = id, ["request"] = JsonNode.Parse(body)
        });
        await Request("add", """{"subtype":"hook_callback","input":{"hook_event_name":"WorktreeCreate","name":"agent-child","cwd":"/project"}}""");
        await Request("remove", """{"subtype":"hook_callback","input":{"hook_event_name":"WorktreeRemove","worktree_path":"/worktree"}}""");
        Assert.AreEqual("agent-child", events[0].Fields.Object("request").Text("name"));
        Assert.AreEqual("/worktree", events[1].Fields.Object("request").Text("path"));
        await Request("approval", """
            {"subtype":"can_use_tool","tool_name":"Read","blocked_path":"file","input":{"file_path":"file"},
             "permission_suggestions":[{"destination":"session"},{"destination":"session"},{"destination":"projectSettings"}]}
            """);
        var request = events.Single(e => e.Kind == AgentKind.ApprovalRequested).Fields;
        Assert.HasCount(4, request.Rows("options").ToList());
        Assert.AreEqual("file", request.Text("blocked_path"));
        await Request("question", """
            {"subtype":"can_use_tool","tool_name":"AskUserQuestion","input":{"questions":[{"question":"","multiSelect":true}]}}
            """);
        var question = events.Single(e => e.Kind == AgentKind.UserInputRequested).Fields.Rows("questions").Single();
        Assert.AreEqual("q-0", question.Text("id"));
        Assert.AreEqual("Question 1", question.Text("header"));
        foreach (var id in new[] { "approval", "question" })
            await session.ReceiveAsync(new JsonObject { ["type"] = "control_cancel_request", ["request_id"] = id });
        Assert.AreEqual("approval", events.Single(e => e.Kind == AgentKind.ApprovalResolved).Fields.Text("request_id"));
        Assert.AreEqual("question", events.Single(e => e.Kind == AgentKind.UserInputResolved).Fields.Text("request_id"));
    }
}
