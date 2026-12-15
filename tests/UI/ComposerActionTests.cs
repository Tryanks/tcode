using Fuju;
using Fuju.Testing;
using static Fuju.UI;

namespace Tcode.Tests;

[TestClass]
[DoNotParallelize]
public sealed class ComposerActionTests
{
    [TestMethod]
    public void LongGoalUsageStaysReadableBesideTheActionsWhenTheWindowNarrows()
    {
        using var fixture = new TimelineFixture(("trip", [
            """{"type":"item_completed","id":"entry","content":{"kind":"user_message","text":"Plan a trip."}}""",
            """{"type":"goal_updated","goal":{"objective":"Kyoto","status":"paused","tokens_used":127,"token_budget":400000,"checks":18}}"""
        ]));
        var app = fixture.App;
        app.RunUntil(() => app.TryFind(n => n.TestIdentifier == "goal-strip") != null);
        app.Window.Resize(new Size(390, 844), 1);
        app.RunUntilIdle();
        var strip = app.FindByTestId("goal-strip").BoundsInWindow;
        var usage = app.Within("goal-strip").FindAll<TextNode>().Single(n => n.Content.Contains("127 / 400k tokens"));
        var action = app.FindByLabel("Edit goal").BoundsInWindow;
        Assert.IsTrue(usage.BoundsInWindow.Width > 0 && usage.BoundsInWindow.X >= strip.X && usage.BoundsInWindow.Right <= action.X);
        Assert.IsTrue(action.Width > 0 && action.Right <= strip.Right);
    }

    [TestMethod]
    public void EditingAGoalSelectsOnlyTheOldObjective()
    {
        using var fixture = new TimelineFixture(("trip", [
            """{"type":"item_completed","id":"entry","content":{"kind":"user_message","text":"Plan a trip."}}""",
            """{"type":"goal_updated","goal":{"objective":"Check next train","status":"paused"}}"""
        ]));
        var app = fixture.App;
        app.RunUntil(() => app.TryFind(n => n.TestIdentifier == "goal-strip") != null);
        app.Click(app.FindByLabel("Edit goal"));
        var editor = (TextEditorNode)app.FindByTestId("message-input");
        app.RunUntil(() => editor.Text == "/goal Check next train" && editor.IsFocused);
        app.Type("Buy tickets at Kyoto");
        Assert.AreEqual("/goal Buy tickets at Kyoto", editor.Text);
    }

    [TestMethod]
    public void EditingAScheduledPromptSelectsItsTextAndKeepsExistingTyping()
    {
        using var fixture = new TimelineFixture(("trip", [
            """{"type":"item_completed","id":"entry","content":{"kind":"user_message","text":"Plan a trip."}}"""
        ]));
        var app = fixture.App;
        app.Click("message-input");
        app.Type("/later 1h Check next train");
        app.Press(Key.Enter);
        var editor = (TextEditorNode)app.FindByTestId("message-input");
        bool Queued() => app.TryFind(n => n.TestIdentifier?.StartsWith("queued-message-") == true) != null;
        app.RunUntil(() => Queued() && editor.Text.Length == 0);
        app.Type("Kyoto");
        app.Click(app.FindByLabel("Cancel and edit"));
        app.RunUntil(() => !Queued() && editor.Text.EndsWith("Check next train") && editor.IsFocused);
        app.Type("Buy tickets");
        Assert.AreEqual("Kyoto\n\nBuy tickets", editor.Text);
    }

    [TestMethod]
    public void DesktopSteerLabelAndClickUseTheSameRoute()
    {
        var sent = new List<bool>();
        using var ui = UITest.Mount(() => Workspace.ComposerArrow(new Locale("en"), false, true, true,
            "Send message", () => true, sent.Add));
        ui.Click(ui.FindByLabel("Steer the current turn"));
        CollectionAssert.AreEqual(new[] { true }, sent);
    }

    [TestMethod]
    public void CompactTapsQueueDraggingAboveSteersAndDraggingBelowCancels()
    {
        var sent = new List<bool>();
        using var ui = UITest.Mount(() => Stack(Workspace.ComposerArrow(new Locale("en"), true, true, true,
            "Send message", () => true, sent.Add).AlignSelf(Align.Center, Align.Center)), new Size(360, 320));
        var arrow = ui.FindByTestId("steer-turn");
        ui.Click(arrow);
        var area = arrow.BoundsInWindow;
        var x = area.X + area.Width / 2;
        ui.Drag(arrow, new Point(x, area.Y - 24));
        ui.Drag(arrow, new Point(x, area.Bottom + 14));
        ui.Drag(arrow, new Point(x, area.Y + 2));
        CollectionAssert.AreEqual(new[] { false, true, false }, sent);
    }
}
