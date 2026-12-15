using System.Text.Json.Nodes;
using Fuju;

namespace Tcode.Tests;

[TestClass]
[DoNotParallelize]
public sealed class ActivityRailTests
{
    private static string Command(string id, string status = "completed") => new JsonObject
    {
        ["type"] = status == "in_progress" ? "item_started" : "item_completed",
        ["id"] = id, ["content"] = new JsonObject
        {
            ["kind"] = "command_execution", ["command"] = $"inspect {id}", ["status"] = status,
            ["output"] = $"report {id}", ["exit_code"] = status == "failed" ? 2 : null
        }
    }.ToJsonString();

    [TestMethod]
    [DataRow("inProgress")]
    [DataRow("in_progress")]
    public void ThePlanCardNamesTheCurrentStepInLiveAndSavedPlans(string status)
    {
        using var fixture = new TimelineFixture(("lead", [
            """{"type":"turn_started","turn_id":"one"}""",
            $$"""{"type":"plan_updated","steps":[{"step":"Check tide","status":"completed"},{"step":"Book ferry","status":"{{status}}"}]}""",
            """{"type":"item_completed","id":"message","content":{"kind":"assistant_message","text":"The harbour is open."}}""",
            """{"type":"turn_completed","turn_id":"one","status":"completed"}"""
        ]));
        var app = fixture.App;
        app.Window.Resize(new Size(1600, 880), 1);
        app.RunUntil(() => app.FindAll<TextNode>().Any(node => node.Content == "1 of 2 · Book ferry"));
        fixture.ClickText("Plan");
        app.RunUntil(() => app.FindAll<Node>().Any(node => node.TestIdentifier == "side-tool-panel"));
        Assert.IsTrue(app.FindAll<TextNode>().Any(node => node.Content == "Book ferry"));
        Assert.IsTrue(app.FindAll<TextNode>().Any(node => node.Content == "Check tide"));
    }

    [TestMethod]
    public void ShortWindowShowsNewestCommandsCountsOverflowAndReflowsTheRail()
    {
        const int total = 30;
        using var fixture = new TimelineFixture(("lead", [
            """{"type":"turn_started","turn_id":"one"}""",
            Command("old"),
            """{"type":"turn_completed","turn_id":"one","status":"completed"}""",
            """{"type":"turn_started","turn_id":"two"}""",
            .. Enumerable.Range(0, total).Select(i => Command($"cmd-{i}")),
            """{"type":"turn_completed","turn_id":"two","status":"completed"}"""
        ]));
        var app = fixture.App;
        int Listed() => app.FindAll<Node>().Count(node => node.TestIdentifier?.StartsWith("rail-command-cmd-") == true);
        app.Window.Resize(new Size(1600, 388), 1);
        app.RunUntil(() => Listed() is > 0 and < total);
        app.RunUntilIdle();
        int shortCount = Listed();
        Assert.AreEqual($"{total - shortCount} more", ((TextNode)app.FindByTestId("rail-commands-more")).Content);
        app.Expect("rail-command-old").IsAbsent();
        for (int i = 0; i < total; i++) Assert.AreEqual(i >= total - shortCount,
            app.TryFind(node => node.TestIdentifier == $"rail-command-cmd-{i}") != null);
        app.Window.Resize(new Size(1600, 840), 1);
        app.RunUntil(() => Listed() > shortCount);
        app.Click("rail-command-cmd-29");
        app.RunUntil(() => app.TryFind(node => node.TestIdentifier == "activity-detail-cmd-29") != null);
        app.Window.Resize(new Size(780, 600), 1);
        app.RunUntil(() => app.TryFind(node => node.TestIdentifier == "activity-rail") == null);
    }
}
