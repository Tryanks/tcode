using System.Text.Json.Nodes;
using Fuju;
using Fuju.Input;
using Fuju.Testing;

namespace Tcode.Tests;

[TestClass]
[DoNotParallelize]
public sealed class CommandCardTests
{
    [TestMethod]
    public void ShorteningReservesTheLastCellAndNeverSplitsClustersOrLineEndings()
    {
        const string command = "a\r\nb\nc\n👩🏾‍💻\ne\nf";
        Assert.AreEqual("a\r\nb\nc\n…", Workspace.ShortCommand(command, 2));
        Assert.AreEqual("a\r\nb\nc\n👩🏾‍💻…", Workspace.ShortCommand(command, 4));
        Assert.AreEqual("1234567…", Workspace.ShortCommand("12345678901", 2));
        Assert.AreEqual("一二三四五", Workspace.ShortCommand("一二三四五", 2));
        Assert.AreEqual("一二三…", Workspace.ShortCommand("一二三四五六", 2));
    }

    private static TimelineFixture Fixture(string output, KeyModifiers primary = KeyModifiers.Control)
    {
        var command = new JsonObject
        {
            ["kind"] = "command_execution", ["command"] = "build example", ["input"] = new JsonArray("yes", "no"),
            ["status"] = "failed", ["output"] = output, ["exit_code"] = 2
        };
        var entry = new JsonObject { ["type"] = "item_completed", ["id"] = "run", ["content"] = command };
        var fixture = new TimelineFixture(null, new TestOptions { PrimaryModifier = primary }, ("thread",
        [
            """{"type":"turn_started","turn_id":"one"}""",
            entry.ToJsonString(),
            """{"type":"turn_completed","turn_id":"one","status":"failed"}"""
        ]));
        try
        {
            var app = fixture.App;
            app.Click("activity-group-work/1/run");
            app.Click("activity-toggle-1/run");
            return fixture;
        }
        catch { fixture.Dispose(); throw; }
    }

    [TestMethod]
    public void ExpandedCommandShowsExitInputAndEmptyOutput()
    {
        using var fixture = Fixture("");
        var app = fixture.App;
        app.RunUntil(() => app.FindAll<Workspace.CommandScreen>().Any(card => card.Grid.Columns > 0));
        app.RunUntilIdle();
        var details = app.Within("activity-detail-run");
        foreach (string value in new[] { "exit 2", "> yes", "> no", "No output" })
            Assert.IsTrue(details.FindAll<TextNode>().Any(node => node.Content == value), value);
        var bounds = details.FindByLabel("Copy command").BoundsInWindow;
        app.Window.Click(new Point(bounds.X + bounds.Width / 2, bounds.Y + bounds.Height / 2));
        app.RunUntilIdle();
        Assert.AreEqual("build example", app.Platform.TestClipboard.Text);
    }

    [TestMethod]
    [DataRow(KeyModifiers.Meta)]
    [DataRow(KeyModifiers.Control)]
    public void CommandFeedReflowsWithTheWindowAndCopiesVisualOrOriginalOutput(KeyModifiers primary)
    {
        var raw = string.Join("\n", Enumerable.Range(0, 230).Select(n => $"\u001b[31mLine-{n:D3}\u001b[0m — result"));
        using var fixture = Fixture(raw, primary);
        var app = fixture.App;
        Workspace.TerminalScreen? Grid() => app.FindAll<Workspace.CommandScreen>().SingleOrDefault()?.Grid;
        app.RunUntil(() => Grid() is { Rows: 32, Evicted: > 0 });
        int columns = Grid()!.Columns;
        app.Window.Resize(new Size(740, 820), 1);
        app.RunUntil(() => Grid() is { Columns: > 0 } grid && grid.Columns < columns);
        app.Click("command-grid-run");
        app.PressShortcut('a');
        app.PressShortcut('c');
        string? selected = app.Platform.TestClipboard.Text;
        Assert.IsNotNull(selected);
        Assert.Contains("Line-198", selected);
        Assert.DoesNotContain("Line-000", selected);
        Assert.Contains("Line-229", selected);
        Assert.DoesNotContain("\u001b", selected);
        app.Click(app.Within("activity-detail-run").FindByLabel("Copy output"));
        app.RunUntil(() => app.Platform.TestClipboard.Text == raw);
        Assert.IsNotNull(Grid());
        app.RunUntilIdle();
        app.Click(app.FindByText("Load full output"));
        app.RunUntil(() => Grid() == null && app.FindAll<TextNode>().Any(text => text.Content == raw));
    }
}
