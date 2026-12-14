using Microsoft.VisualStudio.TestTools.UnitTesting;
using System.Text.Json.Nodes;
using static Tcode.Host.Tests.SessionFixture;

namespace Tcode.Host.Tests;

[TestClass]
public sealed class AgentLifecycleTests
{
    private static JsonArray Queue(SessionState session) => session.Extras["queue"]!.AsArray();

    [TestMethod]
    public async Task ReportsAreDeduplicatedUntilTheLeadAcceptsOrDropsThem()
    {
        await using var f = new SessionFixture();
        var lead = f.Add("lead");
        lead.Extras["queue_held"] = true;
        lead.Meta["remote_children"] = JsonNode.Parse("""
            [{"machine":"lab","thread_id":"a","state":"reported","subagent":true,"request_id":"first"},
             {"machine":"lab","thread_id":"b","state":"reported","subagent":true,"request_id":"second"}]
            """);
        await f.Host.StartAsync();
        Task Report(string child) => f.Host.OnHostAsync(() => f.Sessions.ReceiveRemoteReportAsync(
            lead, "lab", child, "result-" + child, "From " + child, default));
        var error = await Assert.ThrowsAsync<ProtocolException>(() => Report("stranger"));
        Assert.AreEqual("out_of_scope", error.Code);
        await Report("a");
        await Report("a");
        await Report("b");
        var queued = Queue(lead).Single()!;
        Assert.AreEqual("From a\n\nFrom b", (string?)queued["text"]);
        Assert.AreEqual(2, queued["reports"]!.AsArray().Count);
        Assert.IsNull(lead.Meta["remote_children"]?[0]?["report_taken"]);
        await f.Command("drop_queued", lead.Id, """{"id":1}""");
        Assert.AreEqual("result-a", (string?)lead.Meta["remote_children"]?[0]?["report_taken"]);
        Assert.AreEqual("result-b", (string?)lead.Meta["remote_children"]?[1]?["report_taken"]);
        Assert.AreEqual(true, (bool?)lead.Meta["remote_children"]?[0]?["report_taken_unsent"]);
        await f.Host.OnHostAsync(() => { lead.Meta["remote_children"]![0]!["report_taken_unsent"] = false; });
        await Report("a");
        Assert.IsEmpty(Queue(lead));
        Assert.AreEqual(true, (bool?)lead.Meta["remote_children"]?[0]?["report_taken_unsent"]);
        Assert.IsEmpty(lead.Records);
    }

    [TestMethod]
    public async Task LeadWakeMessagesGroupByOriginAndSpaceOnly()
    {
        await using var f = new SessionFixture();
        var lead = f.Add("lead");
        lead.Extras["queue_held"] = true;
        await f.Host.StartAsync();
        Task Send(string message, string? space = null) => f.Host.OnHostAsync(() =>
            f.Sessions.SendAgentAsync(lead, message, space, default));
        await Send("[control] thread a finished");
        await Send("[orchestrate] thread b reported");
        await Send("[control] thread c needs approval");
        await Send("[control] thread d finished", "lab");
        Assert.AreEqual(3, Queue(lead).Count);
        Assert.AreEqual("[control] thread a finished\n\n[control] thread c needs approval", (string?)Queue(lead)[0]?["text"]);
        Assert.AreEqual("lab", (string?)Queue(lead)[2]?["space"]);
        var projected = (await f.Topic("session_status", lead.Id))["queued_messages"]!;
        Assert.AreEqual(true, (bool?)projected[2]?["space_held"]);
        Assert.IsFalse((bool)projected[0]!["space_held"]!);
    }

    [TestMethod]
    public async Task ChildCanUseAnExplicitReportOrFallBackToItsLastAnswer()
    {
        await using var f = new SessionFixture();
        var lead = f.Add("lead");
        lead.Extras["queue_held"] = true;
        var child = f.Add("child");
        child.Meta["parent_session_id"] = lead.Id;
        child.Meta["expectation"] = Data("""{"state":"expected","opened_at":0}""");
        var other = f.Add("other");
        other.Meta["parent_session_id"] = lead.Id;
        other.Meta["expectation"] = Data("""{"state":"expected","opened_at":0}""");
        await f.Host.StartAsync();
        await f.Host.OnHostAsync(() =>
        {
            foreach (var s in new[] { child, other })
            {
                f.Sessions.Receive(s, new(AgentKind.TurnStarted, Data("""{"turn_id":"call"}""")));
                f.Sessions.Receive(s, new(AgentKind.McpServersNotAttached, new()));
                f.Sessions.Receive(s, new(AgentKind.ItemCompleted, Data("""
                    {"id":"answer","content":{"kind":"assistant_message","text":"Fallback response"}}
                    """)));
                if (s == child) child.Extras["report_result"] = "Explicit result";
                f.Sessions.Receive(s, new(AgentKind.TurnCompleted, Data("""{"turn_id":"call","status":"completed"}""")));
            }
        });
        Assert.AreEqual("reported", (string?)child.Meta["expectation"]?["state"]);
        Assert.AreEqual("unreported", (string?)other.Meta["expectation"]?["state"]);
        var row = Queue(lead).Single()!;
        StringAssert.Contains((string)row["text"]!, "Explicit result");
        StringAssert.Contains((string)row["text"]!, "Fallback response");
        Assert.AreEqual(2, row["reports"]!.AsArray().Count);
        var status = await f.Topic("session_status", lead.Id);
        Assert.AreEqual(2, (int?)status["activity"]?["unsettled"]);
        await f.Command("drop_queued", lead.Id, """{"id":1}""");
        Assert.IsNull(child.Meta["expectation"]?["undelivered"]);
        Assert.IsNull(other.Meta["expectation"]?["undelivered"]);
        await f.Command("settle_children", lead.Id);
        Assert.AreEqual("settled", (string?)child.Meta["settled_override"]);
        Assert.AreEqual("settled", (string?)other.Meta["settled_override"]);
        Assert.IsNull((await f.Topic("session_status", lead.Id))["activity"]?["unsettled"]);
    }

    [TestMethod]
    public async Task ARemoteChildRetainsItsResultAcrossStaleAcknowledgements()
    {
        await using var f = new SessionFixture();
        var child = f.Add("child");
        child.Meta["remote_parent"] = Data("""{"machine":"lead-machine","thread_id":"owner"}""");
        child.Meta["expectation"] = Data("""{"state":"expected","opened_at":0}""");
        await f.Host.StartAsync();
        await f.Host.OnHostAsync(() =>
        {
            f.Sessions.Receive(child, new(AgentKind.TurnStarted, Data("""{"turn_id":"job"}""")));
            child.Extras["report_result"] = "Finished";
            f.Sessions.Receive(child, new(AgentKind.TurnCompleted, Data("""{"turn_id":"job","status":"completed"}""")));
            f.Sessions.RemoteReportTaken(child, "stale");
        });
        var expectation = child.Meta["expectation"]!.AsObject();
        Assert.IsNotNull(expectation["undelivered"]);
        string id = expectation.Required("undelivered_id");
        await f.Host.OnHostAsync(() => f.Sessions.RemoteReportTaken(child, id));
        Assert.IsNull(expectation["undelivered"]);
        Assert.IsNull(expectation["undelivered_id"]);
    }

    [TestMethod]
    public async Task ChildApprovalForwardsTheNativeChoiceAndSettlesOnce()
    {
        await using var f = new SessionFixture();
        f.Host.Settings["orchestrate"] = Data("""{"child_approval":"manual"}""");
        var parent = f.Add("parent");
        parent.Extras["queue_held"] = true;
        var child = f.Add("child");
        child.Meta["parent_session_id"] = parent.Id;
        await f.Host.StartAsync();
        await f.Host.OnHostAsync(() =>
        {
            void Request() => f.Sessions.Receive(child, new(AgentKind.ApprovalRequested, Data("""
                {"id":"access","kind":{"kind":"file_read","detail":"notes.txt"},
                 "options":[{"id":"permit","label":"Allow this read","kind":"allow_once"}]}
                """)));
            void Resolve() => f.Sessions.Receive(child, new(AgentKind.ApprovalResolved, Data("""
                {"request_id":"access","decision":{"option":"permit"}}
                """)));
            Request();
            Request();
            Resolve();
            Resolve();
        });
        var question = Queue(parent).Single()!.AsObject().Required("text");
        StringAssert.Contains(question, "approval_id: access");
        StringAssert.Contains(question, "notes.txt");
        StringAssert.Contains(question, "The user answers it.");
        var result = parent.Records.Single()["event"]!;
        Assert.AreEqual("child_request_settled", (string?)result["type"]);
        Assert.AreEqual("permit", (string?)result["answer"]?["decision"]?["option"]);
        Assert.AreEqual("Allow this read", (string?)result["answer"]?["label"]);
        Assert.IsEmpty(f.Sessions.Timeline(child).PendingApprovals);
    }

    [TestMethod]
    public async Task AChildQuestionAndItsResolutionAreRoutedBackToTheLead()
    {
        await using var f = new SessionFixture();
        var parent = f.Add("parent");
        parent.Extras["queue_held"] = true;
        var child = f.Add("child");
        child.Meta["parent_session_id"] = parent.Id;
        await f.Host.StartAsync();
        await f.Host.OnHostAsync(() =>
        {
            f.Sessions.Receive(child, new(AgentKind.UserInputRequested, Data("""
                {"request_id":"choose","delivery":"async","questions":[{"id":"name","header":"Details","question":"Name?","options":[],"multi_select":false}]}
                """)));
            f.Sessions.Receive(child, new(AgentKind.UserInputResolved, Data("""{"request_id":"choose","answers":{"name":["Mina"]}}""")));
        });
        StringAssert.Contains((string)Queue(parent).Single()!["text"]!, "question_id: choose");
        var result = parent.Records.Single()["event"]!;
        Assert.AreEqual("child_request_settled", (string?)result["type"]);
        Assert.AreEqual("child", (string?)result["child_id"]);
        Assert.AreEqual("Mina", (string?)result["answer"]?["answers"]?["name"]?[0]);
        Assert.IsNull(child.Extras["callback_questions"]?["choose"]);
    }

    [TestMethod]
    public async Task NestedNativeStreamsRemainReadOnlyAndOutOfTheLeadConversation()
    {
        await using var f = new SessionFixture();
        var parent = f.Add("lead");
        await f.Host.StartAsync();
        await f.Host.OnHostAsync(() =>
        {
            void Event(AgentKind kind, string data) => f.Sessions.Receive(parent, new(kind, Data(data)));
            Event(AgentKind.ItemStarted, """{"id":"spawn","content":{"kind":"subagent","description":"Read tests","status":"in_progress","agent_type":"reviewer"}}""");
            Event(AgentKind.ItemStarted, """{"id":"nested","parent_item_id":"spawn","content":{"kind":"subagent","description":"Review a case","status":"in_progress","agent_type":"reviewer"}}""");
            Event(AgentKind.ItemStarted, """{"id":"detail","parent_item_id":"nested","content":{"kind":"assistant_message","text":""}}""");
            Event(AgentKind.Delta, """{"item_id":"detail","kind":"assistant_text","text":"Streaming"}""");
        });
        var mirror = f.Host.Sessions.Values.Single(s => (string?)s.Meta["native_subagent"] == "spawn");
        var nested = f.Host.Sessions.Values.Single(s => (string?)s.Meta["native_subagent"] == "nested");
        Assert.AreEqual(mirror.Id, (string?)nested.Meta["parent_session_id"]);
        Assert.AreEqual("Streaming", (string?)f.Sessions.Timeline(nested).Last("detail")?.Content["text"]);
        Assert.IsNull(f.Sessions.Timeline(parent).Last("detail"));
        var error = await Assert.ThrowsAsync<ProtocolException>(() =>
            f.Command("send_turn", nested.Id, """{"text":"Do not deliver","attachment_paths":[]}"""));
        Assert.AreEqual("read_only_session", error.Code);
        await f.Host.OnHostAsync(() =>
        {
            f.Sessions.Receive(parent, new(AgentKind.ItemCompleted,
                Data("""{"id":"detail","parent_item_id":"nested","content":{"kind":"assistant_message","text":"Finished"}}""")));
            f.Sessions.Receive(parent, new(AgentKind.ItemCompleted,
                Data("""{"id":"nested","parent_item_id":"spawn","content":{"kind":"subagent","status":"completed","description":"Review a case","agent_type":"reviewer"}}""")));
            f.Sessions.Receive(parent, new(AgentKind.ItemCompleted,
                Data("""{"id":"spawn","content":{"kind":"subagent","status":"completed","description":"Read tests","agent_type":"reviewer"}}""")));
        });
        Assert.IsFalse(f.Sessions.Timeline(mirror).Running);
        Assert.IsFalse(f.Sessions.Timeline(nested).Running);
        Assert.AreEqual("Finished", (string?)f.Sessions.Timeline(nested).Last("detail")?.Content["text"]);
        Assert.AreEqual(3, (await f.Query("thread_family", """{"session_id":"lead"}"""))["sessions"]!.AsArray().Count);
    }
}
