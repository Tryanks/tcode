using System.Text.Json.Nodes;
using Fuju;

namespace Tcode.Tests;

[TestClass]
[DoNotParallelize]
public sealed class TimelineNoticeTests
{
    private static JsonNode Event(string json) => new JsonObject { ["event"] = JsonNode.Parse(json) };

    [TestMethod]
    public void ThreadArrivalNamesTheSourceMachineWithoutInventingAPathChange()
    {
        using var fixture = new TimelineFixture(("incoming", [
            """{"type":"thread_moved","from_machine_name":"Studio"}"""
        ]));
        fixture.App.RunUntil(() => fixture.App.FindAllContainingText("Moved in from Studio").Count > 0);
    }

    [TestMethod]
    public void RecoveryFollowsOnlyTheLastEligibleTurnAndAQueuedIdWinsOverOfferingAgain()
    {
        var log = new ConversationLog();
        var records = new List<JsonNode>
        {
            Event("""{"type":"turn_started","turn_id":"one"}"""),
            Event("""{"type":"error","message":"Earlier"}"""),
            Event("""{"type":"error","message":"Capacity"}"""),
            Event("""{"type":"usage_limit_reached","resets_at":1927308165}"""),
            Event("""{"type":"turn_completed","turn_id":"one","status":"failed"}""")
        };
        var status = JsonNode.Parse("""{"turn_retry":{"turn_id":"one","retry_at":1927308111},"queued_messages":[]}""")!;
        var errors = log.Read("home", "a", records).Where(row => row.Kind == "error").ToArray();
        Assert.IsNull(log.RecoveryFor(errors[0], status));
        Assert.AreEqual(new Recovery("one", 1927308111, null), log.RecoveryFor(errors[1], status));
        status["turn_retry"] = null;
        var option = log.RecoveryFor(errors[1], status);
        Assert.AreEqual(new Recovery(null, 1927308165, null), option);
        Assert.AreEqual(1927308165L, (long?)option!.Schedule("a")["due"]?["at_unix_secs"]);
        status["queued_messages"] = JsonNode.Parse("""[{"id":5,"editable":true,"text":"A different prompt"}]""");
        Assert.IsNull(log.RecoveryFor(errors[1], status));
        status["queued_messages"]![0]!["fire_at_unix_secs"] = 1927308165L;
        Assert.AreEqual(new Recovery(null, 1927308165, 5), log.RecoveryFor(errors[1], status));
        status["queued_messages"]![0]!["editable"] = false;
        Assert.IsNull(log.RecoveryFor(errors[1], status));
        records.Add(Event("""{"type":"turn_started","turn_id":"two"}"""));
        log.Read("home", "a", records);
        status["queued_messages"] = new JsonArray();
        Assert.IsNull(log.RecoveryFor(errors[1], status));
        log.Read("home", "b", records);
        Assert.IsNull(log.RecoveryFor(errors[1], status));
    }

    [TestMethod]
    public void RerouteAttributionUsesTheProviderAtTheTimeAndExpiresAtHandoff()
    {
        var log = new ConversationLog();
        var records = new List<JsonNode>
        {
            Event("""{"type":"served_model","model":"gpt-a","from":"gpt-b","reason":"Capacity"}"""),
            Event("""{"type":"provider_relay","from_provider":"codex","to_provider":"claude_code","prompt":"Summary"}"""),
            Event("""{"type":"served_model","model":"claude-a","from":"claude-b","reason":"Policy"}""")
        };
        var changes = log.Read("home", "a", records).Where(e => e.Kind == "served_model").ToArray();
        Assert.AreEqual(("codex", false), log.ModelChange(changes[0].Key));
        Assert.AreEqual(("claude_code", true), log.ModelChange(changes[1].Key));
        records.Add(Event("""{"type":"served_model","model":"claude-c"}"""));
        log.Read("home", "a", records);
        Assert.AreEqual(("claude_code", false), log.ModelChange(changes[1].Key));
    }

    [TestMethod]
    public void TheErrorCardSchedulesAndDropsARealContinuationWithoutLaunchingAnAgent()
    {
        long reset = DateTimeOffset.UtcNow.AddDays(2).ToUnixTimeSeconds();
        using var fixture = new TimelineFixture(("limited", [
            """{"type":"turn_started","turn_id":"one"}""",
            """{"type":"error","message":"Test account limit."}""",
            $$"""{"type":"usage_limit_reached","resets_at":{{reset}}}""",
            """{"type":"turn_completed","turn_id":"one","status":"failed"}"""
        ]));
        var app = fixture.App;
        bool Has(string text) => app.FindAll<TextNode>().Any(node => node.Content == text);
        bool Queued() => app.TryFind(n => n.TestIdentifier?.StartsWith("queued-message-") == true) != null;
        const string offer = "Resume when limit resets";
        app.RunUntil(() => Has(offer));
        app.Click(app.Within("chat-message/1/error").FindByLabel("Copy error"));
        Assert.AreEqual("Test account limit.", app.Platform.TestClipboard.Text);
        fixture.ClickText(offer);
        app.RunUntil(() => Queued() && Has("Cancel"));
        app.ExpectText("Continue from where you left off.").IsVisible();
        app.RunUntil(() => app.FindByText("Cancel").IsEffectivelyEnabled);
        fixture.ClickText("Cancel");
        app.RunUntil(() => !Queued() && Has(offer));
    }

    [TestMethod]
    public void AdjacentControlActionsAreAttributedToTheActorAndLinkBackToItsThread()
    {
        using var fixture = new TimelineFixture(("lead", [
            """{"type":"control_action","actor_thread_id":"editor","actor_title":"Copy editor","action":"rename","detail":"Title one"}""",
            """{"type":"control_action","actor_thread_id":"editor","actor_title":"Copy editor","action":"rename","detail":"Title two"}""",
            """{"type":"control_action","actor_thread_id":"planner","actor_title":"Planner","action":"pin"}"""
        ]), ("editor", [
            """{"type":"item_completed","id":"a","content":{"kind":"assistant_message","text":"Original instruction"}}"""
        ]));
        var app = fixture.App;
        app.RunUntil(() => app.TryFind(n => n.TestIdentifier == "control-origin-editor") != null);
        app.ExpectText("Copy editor").IsVisible();
        app.ExpectText("Planner").IsVisible();
        fixture.ClickText("rename ×2");
        app.ExpectText("rename · Title one\nrename · Title two").IsVisible();
        app.Click("control-origin-editor");
        app.RunUntil(() => app.FindAll<TextNode>().Any(node => node.Content == "Original instruction"));
    }
}
