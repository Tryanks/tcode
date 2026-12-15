using System.Text.Json.Nodes;
using Microsoft.VisualStudio.TestTools.UnitTesting;
using Tcode.Host.Providers;

namespace Tcode.Host.Tests.Providers;

[TestClass]
public sealed class GrokTests
{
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
        Assert.AreEqual("tcode_probe/echo_upper", AcpSession.ToolLabel("tcode_probe__echo_upper"));
        Assert.AreEqual("mcp__tcode__test", AcpSession.ToolLabel("mcp__tcode__test"));
    }
}
