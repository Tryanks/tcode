using System.Text.Json.Nodes;
using Microsoft.VisualStudio.TestTools.UnitTesting;
using Tcode.Host.Providers;

namespace Tcode.Host.Tests.Providers;

[TestClass]
public sealed class GrokTests
{
    [TestMethod]
    public async Task McpCallsExposeTheActualToolArgumentsFromTheFirstUpdate()
    {
        var events = new List<AgentEvent>();
        await using var session = new GrokSession(ProviderRecording.Bind("grok", events));
        void Feed(string json) => session.ReceiveNotification("session/update", new JsonObject
        {
            ["sessionId"] = "here", ["update"] = JsonNode.Parse(json)
        });
        Feed("""
            {"sessionUpdate":"tool_call","toolCallId":"chart","title":"use_tool","_meta":{"x.ai/tool":{"name":"use_tool"}},
             "rawInput":{"tool_name":"tcode_visualize__visualize","tool_input":{"title":"Transit","html":"<p>Gate 5</p>"}}}
            """);
        Feed("""
            {"sessionUpdate":"tool_call_update","toolCallId":"chart","status":"completed",
             "rawInput":{"variant":"UseTool","tool_name":"tcode_visualize__visualize","tool_input":{"title":"Transit","html":"<p>Gate 5</p>"}}}
            """);
        foreach (var kind in new[] { AgentKind.ItemStarted, AgentKind.ItemCompleted })
        {
            var content = events.Single(e => e.Kind == kind).Fields["content"];
            Assert.AreEqual("tcode_visualize/visualize", content.Text("name"));
            Assert.AreEqual("<p>Gate 5</p>", content!["input"].Text("html"));
            Assert.AreEqual("Transit", content["input"].Text("title"));
        }
    }

    [TestMethod]
    public void WrappedMcpHistoryFoldsIntoOneCardAndLeavesUnrelatedArgumentsIntact()
    {
        JsonObject Record(string json) => new() { ["event"] = JsonNode.Parse(json) };
        var started = Record("""
            {"type":"item_started","id":"chart","content":{"kind":"tool_call","name":"tcode_visualize/visualize","status":"in_progress",
             "input":{"tool_name":"tcode_visualize__visualize","tool_input":{"title":"Trip","html":"<p>West</p>"}}}}
            """);
        var done = (JsonObject)started.DeepClone();
        done["event"]!["type"] = "item_completed";
        done["event"]!["content"]!["status"] = "completed";
        var duplicate = Record("""
            {"type":"item_completed","id":"extra","from_visualize":true,"content":{"kind":"tool_call","name":"tcode_visualize/visualize",
             "status":"completed","input":{"title":"Trip","html":"<p>West</p>"}}}
            """);
        var timeline = SessionTimeline.Fold([started, duplicate, done]);
        Assert.AreEqual("Trip", timeline.Entries.Single().Content["input"].Text("title"));
        Assert.IsNotNull(started["event"]!["content"]!["input"]!["tool_input"]);
        done["event"]!["content"]!["name"] = "other/execute";
        Assert.IsNotNull(SessionTimeline.Fold([done]).Entries.Single().Content["input"]!["tool_input"]);
    }

    [TestMethod]
    [DataRow("")]
    [DataRow("   ")]
    [DataRow("Visit Zürich in the morning.")]
    public async Task PlanFeedbackReachesTheAgentOnceWithOrWithoutAPlanFile(string plan)
    {
        using var deadline = new CancellationTokenSource(TimeSpan.FromSeconds(20));
        var cancel = deadline.Token;
        await using var f = new SessionFixture();
        File.WriteAllText(Path.Join(f.Project, "plan.md"), plan);
        f.Host.Settings["providers"] = new JsonObject
        {
            ["grok"] = new JsonObject
            {
                ["binary_path"] = Path.Combine(AppContext.BaseDirectory, "Tcode.HarnessFixture" + (OperatingSystem.IsWindows() ? ".exe" : "")),
                ["home_path"] = f.Scratch
            }
        };
        f.Host.Register(new ProviderModule(startChecks: false));
        await f.Host.StartAsync();
        var approval = new TaskCompletionSource<JsonObject>(TaskCreationOptions.RunContinuationsAsynchronously);
        var finished = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        await using var run = await f.Host.Providers!.StartAsync(new ProviderLaunch("rail", "grok", f.Project), e =>
        {
            if (e.Kind == AgentKind.ApprovalRequested) approval.TrySetResult(e.Fields);
            if (e.Kind == AgentKind.TurnCompleted) finished.TrySetResult();
        }, cancel);
        await run.SendAsync(new(SessionVerb.SendTurn, new() { ["delivery_id"] = "trip", ["text"] = "Review trip" }), cancel);
        var request = await approval.Task.WaitAsync(cancel);
        Assert.AreEqual(plan, request["kind"].Text("markdown"));
        const string note = "Include a stop in Bern.";
        await run.SendAsync(new(SessionVerb.RespondApproval, new()
        {
            ["request_id"] = request.Required("id"), ["decision"] = new JsonObject { ["feedback"] = note }
        }), cancel);
        await finished.Task.WaitAsync(cancel);
        var reply = JsonNode.Parse(File.ReadAllText(Path.Join(f.Project, "review.json")))!;
        var interjections = Path.Join(f.Project, "interjections.log");
        Assert.AreEqual("cancelled", reply.Text("outcome"));
        if (string.IsNullOrWhiteSpace(plan))
        {
            Assert.IsNull(reply["feedback"]);
            Assert.AreEqual(note, File.ReadAllLines(interjections).Single());
        }
        else
        {
            Assert.AreEqual(note, reply.Text("feedback"));
            Assert.IsFalse(File.Exists(interjections));
        }
    }

    [TestMethod]
    public void ForkUsesThePreviousPromptAndNeverWrapsTheFirstPrompt()
    {
        Assert.AreEqual(2L, GrokSession.ForkParameters("source", "/project", "3").Number("targetPromptIndex"));
        Assert.IsFalse(GrokSession.ForkParameters("source", "/project", null).ContainsKey("targetPromptIndex"));
        Assert.ThrowsExactly<ProtocolException>(() => GrokSession.ForkParameters("source", "/project", "0"));
        Assert.ThrowsExactly<ProtocolException>(() => GrokSession.ForkParameters("source", "/project", "-1"));
    }

    [TestMethod]
    public void DryRunKeepsCleanAndConflictingPathsWhenTheAgentRequestsConfirmation()
    {
        var preview = GrokSession.Preview(JsonNode.Parse("""
            {"success":false,"target_prompt_index":1,"mode":"files_only","reverted_files":[],"clean_files":["in.txt"],
            "conflicts":[{"path":"notes.md","conflict_type":"modified_externally"}],
            "error":"External modifications detected. Confirm to revert anyway."}
            """)!.AsObject());
        Assert.IsTrue(JsonNode.DeepEquals(preview, JsonNode.Parse("""
            {"files":{"files":[{"path":"in.txt"},{"path":"notes.md"}]},"conflicts":[{"path":"notes.md","kind":"modified_externally"}]}
            """)));
    }

    [TestMethod]
    public void FeedbackKeepsThePlanOpenAndCancellationAbandonsIt()
    {
        Assert.AreEqual("cancelled", GrokSession.PlanDecision(new JsonObject { ["option"] = "keep_planning" }).Text("outcome"));
        Assert.AreEqual("approved", GrokSession.PlanDecision(new JsonObject { ["option"] = "approve" }).Text("outcome"));
        Assert.AreEqual("abandoned", GrokSession.PlanDecision("cancel").Text("outcome"));
        var request = GrokSession.PlanDecision(new JsonObject { ["feedback"] = "Update tests" });
        Assert.AreEqual("cancelled", request.Text("outcome"));
        Assert.AreEqual("Update tests", request.Text("feedback"));
        Assert.AreEqual("tcode_probe/echo_upper", SessionEntry.McpToolName("tcode_probe__echo_upper"));
        Assert.AreEqual("mcp__tcode__test", SessionEntry.McpToolName("mcp__tcode__test"));
    }
}
