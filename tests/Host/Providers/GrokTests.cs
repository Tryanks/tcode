using System.Text.Json.Nodes;
using Microsoft.VisualStudio.TestTools.UnitTesting;
using Tcode.Host.Providers;

namespace Tcode.Host.Tests.Providers;

[TestClass]
public sealed class GrokTests
{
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
