using System.Text.Json.Nodes;
using Fuju;
using Fuju.Accessibility;

namespace Tcode.Tests;

[TestClass]
[DoNotParallelize]
public sealed class DiffReviewTests
{
    private const string FileName = "module.cs";
    private const string Patch = "@@ -2,3 +2,2 @@\n-  一\t= 1;\n-  二\n+now\n tail\n";

    private static TimelineFixture Fixture()
    {
        var changes = new JsonObject
        {
            ["type"] = "turn_changes_updated", ["turn_id"] = "turn", ["completeness"] = "partial",
            ["changes"] = new JsonArray(new JsonObject { ["path"] = FileName, ["kind"] = "modify", ["diff"] = Patch })
        };
        return new TimelineFixture((root, _) => File.WriteAllText(Path.Join(root, FileName), "header\nnow\ntail\nfooter\n"),
            ("first",
            [
                """{"type":"turn_started","turn_id":"turn"}""", changes.ToJsonString(),
                """{"type":"turn_completed","turn_id":"turn","status":"completed"}"""
            ]),
            ("second", ["""{"type":"item_completed","id":"b","content":{"kind":"assistant_message","text":"Another thread"}}"""]));
    }

    [TestMethod]
    public void AnEditInsideTheActivityLogOpensItsOwnPatchAndTheSummaryOpensTheWholeTurn()
    {
        using var fixture = new TimelineFixture(("rail", [
            """{"type":"turn_started","turn_id":"train"}""",
            """
            {"type":"item_completed","id":"seat","content":{"kind":"file_change","status":"completed",
                "changes":[{"path":"seats.md","kind":"create","diff":"@@ -0,0 +1 @@\n+Window seat\n"}]}}
            """,
            """
            {"type":"turn_changes_updated","turn_id":"train","completeness":"complete",
                "changes":[{"path":"seats.md","kind":"create","diff":"@@ -0,0 +1,2 @@\n+Window seat\n+Quiet car\n"}]}
            """,
            """{"type":"turn_completed","turn_id":"train","status":"completed"}"""
        ]));
        fixture.ClickText("1 edit");
        var app = fixture.App;
        app.Click(app.Within("chat-message/1/seat").FindByText("View diff"));
        app.RunUntil(() => app.TryFind(n => n.TestIdentifier == "diff-line-new-1-seats.md") != null);
        bool SecondLine() => app.TryFind(n => n.TestIdentifier == "diff-line-new-2-seats.md") != null;
        Assert.IsFalse(SecondLine());
        app.Click(app.Within("chat-message/changes/0").FindByText("View diff"));
        app.RunUntil(SecondLine);
        Assert.IsTrue(app.FindAll<TextNode>().Any(t => t.Content == "Quiet car"));
    }

    [TestMethod]
    public void SoftWrapFollowsSettingsUntilOverriddenForOneThread()
    {
        var text = string.Concat(Enumerable.Repeat("new value ", 32));
        var changes = new JsonObject
        {
            ["type"] = "turn_changes_updated", ["turn_id"] = "turn", ["completeness"] = "complete",
            ["changes"] = new JsonArray(new JsonObject
            {
                ["path"] = FileName, ["kind"] = "modify", ["diff"] = $"@@ -1 +1 @@\n-old\n+{text}\n"
            })
        };
        string[] events = [
            """{"type":"turn_started","turn_id":"turn"}""", changes.ToJsonString(),
            """{"type":"turn_completed","turn_id":"turn","status":"completed"}"""
        ];
        using var fixture = new TimelineFixture((_, settings) => settings["word_wrap_diffs"] = true,
            ("first", events), ("second", events));
        var app = fixture.App;
        var shell = fixture.Shell;
        ListNode Patch() => (ListNode)app.FindByTestId("diff-file-list");
        void Open(string thread)
        {
            shell.RequestThread(thread, null);
            app.RunUntil(() => app.FindAll<TextNode>().Any(node => node.TestIdentifier == "header-thread-title" &&
                node.Content == "Thread • " + thread));
            shell.OpenTool("diff");
            app.RunUntil(() => app.TryFind(n => n.TestIdentifier == "diff-line-new-1-" + FileName) != null);
            app.RunUntilIdle();
        }
        Open("first");
        var wrapped = app.FindByTestId("diff-line-new-1-" + FileName).Parent!.Bounds.Height;
        Assert.IsTrue(wrapped > 40, $"Expected wrapped code, got {wrapped}px.");
        Assert.AreEqual(0f, Patch().MaxScrollOffset.X);
        app.Click(app.FindByLabel("Toggle soft wrap"));
        app.RunUntil(() => Patch().MaxScrollOffset.X >= 200);
        Patch().ScrollTo(200, 0);
        shell.DiffVersion++;
        app.RunUntilIdle();
        app.RunUntil(() => Patch().ScrollOffset.X >= 199);
        app.Click(app.FindByLabel("Switch to split view"));
        app.RunUntil(() => Patch().MaxScrollOffset.X > 200);
        Open("second");
        Assert.AreEqual(0f, Patch().MaxScrollOffset.X);
        Assert.IsNotNull(app.FindByLabel("Switch to split view"));
        Open("first");
        app.RunUntil(() => Patch().MaxScrollOffset.X > 200);
        Assert.IsNotNull(app.FindByLabel("Switch to unified view"));
    }

    [TestMethod]
    public void SelectRemovedLinesCopyRawTextAndKeepTheOriginalCommentWhileBrowsing()
    {
        using var fixture = Fixture();
        var app = fixture.App;
        var shell = fixture.Shell;
        bool Has(string id) => app.TryFind(n => n.TestIdentifier == id) != null;
        bool HasText(string text) => app.FindAll<TextNode>().Any(node => node.Content == text);
        shell.OpenTool("diff");
        const string first = "diff-line-old-2-" + FileName;
        const string last = "diff-line-old-3-" + FileName;
        app.RunUntil(() => Has(first) && app.FindAllAccessible(SemanticRole.Button)
            .Any(a => a.Name == "Expand all hidden lines"));
        app.Click(app.FindByLabel("Show invisibles"));
        app.Click(app.FindByLabel("Switch to split view"));
        app.RunUntil(() => Has(first) && Has(last));
        var initial = app.FindByTestId(first);
        shell.Revision++;
        app.RunUntilIdle();
        Assert.AreSame(initial, app.FindByTestId(first));
        app.Drag(initial, app.FindByTestId(last));
        app.Click("diff-copy-selected");
        Assert.AreEqual("  一\t= 1;\n  二", app.Platform.TestClipboard.Text);
        app.Click("diff-add-selected");
        app.Click("diff-comment-body");
        app.Commit("Keep the old branch.");
        app.Click("diff-comment-submit");
        app.RunUntil(() => shell.ReviewCommentDrafts.Any());
        var comment = shell.ReviewCommentDrafts.Single();
        Assert.AreEqual("old", (string?)comment["side"]);
        Assert.AreEqual("turn:1", (string?)comment["section_id"]);
        Assert.AreEqual("Turn 1", (string?)comment["section_title"]);
        Assert.AreEqual(2, (int?)comment["line_start"]);
        Assert.AreEqual(3, (int?)comment["line_end"]);
        Assert.AreEqual(FileName, (string?)comment["file"]);
        Assert.AreEqual("@@ -2,2 +0,0 @@\n-  一\t= 1;\n-  二", (string?)comment["code_excerpt"]);
        var scope = app.FindByTestId("diff-scope");
        app.Click("diff-scope");
        shell.Revision++;
        shell.DiffVersion++;
        app.RunUntilIdle();
        Assert.AreSame(scope, app.FindByTestId("diff-scope"));
        Assert.IsTrue(MenuBehaviour.Of(scope)!.IsOpen);
        app.RunUntil(() => app.FindAllAccessible(SemanticRole.MenuItem)
            .Any(m => m.Name == "Uncommitted changes" && m.Bounds.Width > 0 && m.Bounds.Height > 0));
        app.Click(app.FindByText("Uncommitted changes"));
        app.RunUntil(() => !Has(first) && HasText("Uncommitted changes") && HasText("No file changes in this scope"));
        shell.RequestThread("second", null);
        app.RunUntil(() => !shell.ReviewCommentDrafts.Any() && HasText("Another thread"));
        shell.RequestThread("first", null);
        app.RunUntil(() => shell.ReviewCommentDrafts.Any());
        Assert.IsTrue(JsonNode.DeepEquals(comment, shell.ReviewCommentDrafts.Single()));
    }
}
