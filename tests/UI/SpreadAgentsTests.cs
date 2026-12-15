using System.Text.Json.Nodes;
using Fuju;
using Fuju.Accessibility;
using Fuju.Input;
using Fuju.Testing;

namespace Tcode.Tests;

[TestClass, DoNotParallelize]
public sealed class SpreadAgentsTests
{
    [TestMethod]
    public void KeepTheLeadOnTheLeftAndSpreadOnlyActiveChildrenNewestFirst()
    {
        const string note = """{"type":"item_completed","id":"n","content":{"kind":"assistant_message","text":"Arrival by train."}}""";
        string[] names = ["lead", "older", "west", "east", "pier", "airport", "central", "finished", "archived", "other"];
        using var family = new TimelineFixture((root, settings) =>
        {
            var path = Path.Combine(Path.GetDirectoryName(root)!, "sessions.json");
            var page = JsonNode.Parse(File.ReadAllText(path))!;
            var rows = page["sessions"]!.AsArray();
            for (int i = 1; i <= 8; i++)
            {
                rows[i]!["parent_session_id"] = "lead";
                rows[i]!["created_at"] = 100 + i;
            }
            rows[7]!["settled_at"] = 200;
            rows[8]!["archived_at"] = 200;
            settings["settlement_automation"] = "off";
            File.WriteAllText(path, page.ToJsonString());
        }, names.Select(id => (id, new[] { note })).ToArray());
        var app = family.App;
        app.Window.Resize(new Size(1470, 1140), 1);
        app.Window.Frame();
        TextNode[] Titles() => app.FindAll<TextNode>().Where(n => n.TestIdentifier == "header-thread-title" &&
            n.BoundsInWindow.Width > 0).OrderBy(n => n.BoundsInWindow.X).ThenBy(n => n.BoundsInWindow.Y).ToArray();
        void Choose(string menu, string action)
        {
            app.RunUntilIdle();
            var button = app.FindByTestId(menu);
            var center = UITest.CenterOf(button);
            var hit = app.Host.HitTest(center);
            while (hit != null && hit != button) hit = hit.Parent;
            Assert.AreSame(button, hit, $"A floating surface covered {action}.");
            app.Window.Click(center);
            app.RunUntilIdle();
            app.Click(app.FindByRole(SemanticRole.MenuItem, action));
        }
        Choose("pane-menu-0", "Show this thread's subagents beside it");
        app.RunUntil(() => Titles().Length == 6, TimeSpan.FromSeconds(15));
        app.RunUntilIdle();
        var titles = Titles();
        CollectionAssert.AreEqual(new[] { "lead", "central", "airport", "pier", "east", "west" }
            .Select(id => "Thread • " + id).ToArray(), titles.Select(n => n.Content).ToArray());
        Assert.IsTrue(app.FindAllContainingText("1 more subagent did not fit").Count > 0);
        var lead = app.FindByTestId("pane-content-0").BoundsInWindow;
        foreach (var title in titles.Skip(1)) Assert.IsTrue(title.BoundsInWindow.X >= lead.Right);
        Choose("pane-menu-0", "Zoom pane");
        app.RunUntil(() => Titles().Length == 1);
        for (int i = 0; i < 12; i++)
        {
            app.Press(Key.Tab);
            Assert.IsFalse(app.FindAll<Node>().Any(n => n.TestIdentifier == "pane-content-1"));
        }
        Choose("pane-menu-0", "Restore panes");
        app.RunUntil(() => Titles().Length == 6);
        Choose("pane-menu-0", "Close other panes");
        app.RunUntil(() => Titles().Length == 1);
        Assert.AreEqual("Thread • lead", Titles().Single().Content);
    }
}
