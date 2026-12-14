using System.Text.Json.Nodes;
using Fuju;
using Fuju.Testing;

namespace Tcode.Tests;

[TestClass, DoNotParallelize]
public sealed class ArchiveWorkflowTests
{
    private static TimelineFixture Archived(int count, bool activeChild = false) => new((root, settings) =>
    {
        string folder = Path.GetDirectoryName(root)!;
        string path = Path.Combine(folder, "sessions.json");
        var page = JsonNode.Parse(File.ReadAllText(path))!;
        long now = DateTimeOffset.UtcNow.ToUnixTimeSeconds();
        var otherRoot = Directory.CreateDirectory(Path.Combine(folder, "notes")).FullName;
        page["projects"]!.AsArray().Add(new JsonObject
            { ["id"] = "notes", ["name"] = "Bookmarks", ["root"] = otherRoot, ["created_at"] = 99 });
        settings["project_sort"] = "name_asc";
        var rows = page["sessions"]!.AsArray();
        for (int i = 0; i < count; ++i)
        {
            string id = "arch-" + i;
            bool other = i <= 1;
            rows.Add(new JsonObject
            {
                ["id"] = id, ["title"] = "Past thread " + i, ["project_id"] = other ? "notes" : "journal",
                ["provider"] = "codex", ["cwd"] = other ? otherRoot : root, ["created_at"] = now - 4 * 86400,
                ["updated_at"] = now - 2 * 86400 - i, ["archived_at"] = now - 2 * 86400 - i
            });
            File.WriteAllText(Path.Combine(folder, id + ".jsonl"), "");
        }
        if (activeChild)
        {
            rows.Add(new JsonObject
            {
                ["id"] = "active-child", ["title"] = "Live child", ["project_id"] = "notes", ["parent_session_id"] = "arch-0",
                ["provider"] = "codex", ["cwd"] = otherRoot, ["created_at"] = now - 4 * 86400, ["updated_at"] = now
            });
            File.WriteAllText(Path.Combine(folder, "active-child.jsonl"), "");
        }
        File.WriteAllText(path, page.ToJsonString());
    }, ("lead", ["""{"type":"item_completed","id":"entry","content":{"kind":"assistant_message","text":"Today"}}"""]));

    private static void Click(UITest app, string id)
    {
        app.RunUntil(() => app.TryFind(n => n.TestIdentifier == id) is { IsMounted: true, Bounds.Width: > 0 });
        var bounds = app.FindByTestId(id).BoundsInWindow;
        app.Window.Click(new Point(bounds.X + bounds.Width / 2, bounds.Y + bounds.Height / 2));
        app.RunUntilIdle();
    }

    private static bool Shows(UITest app, string label) => app.FindAll<TextNode>().Any(node => node.Content == label);

    private static void Open(TimelineFixture fixture)
    {
        fixture.Shell.Page = "settings";
        var app = fixture.App;
        Click(app, "settings-nav-archived");
        app.RunUntil(() => app.TryFind(n => n.TestIdentifier == "archived-range") != null);
    }

    [TestMethod]
    public void ArchiveGroupsPagesAtFiftyAndRestoresTheSelectedThread()
    {
        using var fixture = Archived(51);
        var app = fixture.App;
        Open(fixture);
        app.ExpectText("1–50 of 51").IsVisible();
        var bookmarks = app.FindByTestId("archived-rows-notes");
        var journal = app.FindByTestId("archived-rows-journal");
        Assert.IsTrue(bookmarks.BoundsInWindow.Y < journal.BoundsInWindow.Y);
        Assert.IsTrue(Shows(app, "Archived 2d ago · Created 4d ago"));
        app.Expect("archived-arch-50").IsAbsent();
        Click(app, "archived-next");
        app.ExpectText("51–51 of 51").IsVisible();
        app.Expect("archived-arch-0").IsAbsent();
        Click(app, "archived-prev");
        app.ExpectText("1–50 of 51").IsVisible();
        Click(app, "unarchive-arch-0");
        app.RunUntil(() => Shows(app, "1–50 of 50"));
        app.Expect("archived-arch-0").IsAbsent();
        app.Expect("archived-arch-1").IsVisible();
        fixture.Shell.Page = "threads";
        app.RunUntil(() => app.TryFind(n => n.TestIdentifier == "thread-arch-0") != null);
    }

    [TestMethod]
    public void BulkConfirmationCountsLiveDescendantsAndCancellingPreservesTheArchive()
    {
        using var fixture = Archived(3, activeChild: true);
        var app = fixture.App;
        Open(fixture);
        Click(app, "archived-delete-all");
        app.RunUntil(() => Shows(app, "Delete all 3 archived threads and 1 unarchived threads under them?"));
        fixture.ClickText("Cancel");
        app.Expect("archived-arch-0").IsVisible();
        Click(app, "delete-perm-arch-0");
        app.RunUntil(() => app.FindAll<TextNode>().Any(t => t.Content.Contains("Past thread 0") && t.Content != "Past thread 0"));
        fixture.ClickText("Cancel");
        app.ExpectText("1–3 of 3").IsVisible();
        Click(app, "archived-delete-all");
        app.RunUntil(() => Shows(app, "Delete all 3 archived threads and 1 unarchived threads under them?"));
        app.Click(app.FindByLabel("Delete permanently"));
        app.RunUntil(() => Shows(app, "No archived threads"));
    }
}
