using System.Text.Json.Nodes;
using Fuju;
using Fuju.Accessibility;
using Fuju.Platform;
using Fuju.Testing;

namespace Tcode.Tests;

[TestClass]
[DoNotParallelize]
public sealed class ProjectPickerTests
{
    private sealed class Fixture : IDisposable
    {
        private readonly string? previous = Environment.GetEnvironmentVariable("TCODE_DATA_DIR");
        private readonly DirectoryInfo profile = Directory.CreateTempSubdirectory("tcode-project-picker-");
        internal string Parent { get; }
        internal string First { get; }
        internal string History { get; }
        internal UITest App { get; }
        internal Workspace Workspace { get; }
        internal Fixture()
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", profile.FullName);
            Parent = profile.CreateSubdirectory("workspace").FullName;
            var account = profile.CreateSubdirectory("agent");
            History = account.CreateSubdirectory(Path.Join("projects", "rail")).FullName;
            First = Directory.CreateDirectory(Path.Combine(Parent, "Notes")).FullName;
            Directory.CreateDirectory(Path.Combine(Parent, "Larch"));
            Directory.CreateDirectory(Path.Combine(Parent, ".hidden"));
            File.WriteAllText(Path.Combine(First, "note.txt"), "An original note.");
            File.WriteAllText(Path.Combine(profile.FullName, "mobile.json"), """{"language":"en","sidebar_layout":"grouped"}""");
            File.WriteAllText(Path.Combine(profile.FullName, "settings.json"), new JsonObject
            {
                ["language"]="en", ["sidebar_layout"]="grouped", ["new_project_dir"]=Parent, ["project_start"]="custom", ["project_start_custom"]=Parent,
                ["providers"] = new JsonObject
                {
                    ["claude"] = new JsonObject { ["home_path"] = account.FullName },
                    ["codex"] = new JsonObject { ["home_path"] = account.FullName }
                }
            }.ToJsonString());
            File.WriteAllText(Path.Combine(profile.FullName, "sessions.json"), new JsonObject
            {
                ["projects"] = new JsonArray(new JsonObject { ["id"]="notes", ["root"]=First, ["name"]="Notes", ["created_at"]=100 }),
                ["sessions"] = new JsonArray(new JsonObject { ["id"]="sample", ["title"]="Read a note", ["provider"]="codex", ["cwd"]=First, ["project_id"]="notes", ["created_at"]=100, ["updated_at"]=101 })
            }.ToJsonString());
            App = UITest.Mount(() => new Workspace("", () => { }), new Size(1200, 800));
            Workspace = App.Find<Workspace>();
            Workspace.RequestThread("sample", null);
            App.RunUntil(() => App.TryFind(n => n.TestIdentifier == "thread-sample") != null, TimeSpan.FromSeconds(30));
        }
        internal void ClickInWindow(Node control, PointerButton button = PointerButton.Primary)
        {
            var b = control.BoundsInWindow;
            var point = new Point(b.X + b.Width / 2, b.Y + b.Height / 2);
            App.Window.Down(point, button);
            App.Window.Up(point, button);
            App.RunUntilIdle();
        }
        internal void Add()
        {
            ClickInWindow(App.FindByLabel("Add project"));
            App.RunUntil(() => App.TryFind(n => n.TestIdentifier == "add-project-folder-Larch") != null, TimeSpan.FromSeconds(15));
        }
        internal void Change()
        {
            ClickInWindow(App.FindByLabel("Project Notes"), PointerButton.Secondary);
            App.Click(App.FindByText("Change path…"));
            App.RunUntil(() => App.TryFind(n => n.TestIdentifier == "change-project-path") != null);
        }
        internal void Replace(string id, string value)
        {
            App.Click(id);
            App.Press('a', KeyModifiers.Control);
            if (value.Length == 0) App.Press(Key.Backspace);
            else App.Type(value);
        }
        public void Dispose()
        {
            try { App.Await(Workspace.ShutDownForQuit()); App.Dispose(); }
            finally { Environment.SetEnvironmentVariable("TCODE_DATA_DIR", previous); profile.Delete(recursive: true); }
        }
    }

    [TestMethod]
    public void AnOpenChooserFollowsTheHostsStartingFolderUntilTheUserNavigates()
    {
        using var f = new Fixture();
        var app = f.App;
        Directory.CreateDirectory(Path.Combine(f.First, "Ink"));
        f.Add();
        app.Await(f.Workspace.SendCommand("patch_settings", new()
        {
            ["patch"] = new JsonObject { ["type"] = "project_start_custom", ["content"] = f.First }
        }));
        app.RunUntil(() => app.TryFind(n => n.TestIdentifier == "add-project-folder-Ink") != null);
        app.Expect("add-project-folder-Larch").IsAbsent();
        f.Replace("add-project-input", f.Parent + Path.DirectorySeparatorChar);
        app.RunUntil(() => app.TryFind(n => n.TestIdentifier == "add-project-folder-Larch") != null);
        app.Expect("add-project-folder-Ink").IsAbsent();
    }

    [TestMethod]
    public void CloseAMixedImportAndReadTheImportedThread()
    {
        using var f = new Fixture();
        var app = f.App;
        string Record(string id)
        {
            var row = new JsonObject { ["cwd"] = Path.Combine(f.Parent, "Larch"), ["sessionId"] = id };
            if (id == "train")
            {
                row["type"] = "user";
                row["uuid"] = "stop";
                row["message"] = new JsonObject { ["role"] = "user", ["content"] = "Last train to Lyon" };
            }
            string file = Path.Combine(f.History, id + ".jsonl");
            File.WriteAllText(file, row.ToJsonString());
            return file;
        }
        Record("train");
        Record("empty");
        string lost = Record("missing");
        f.Add();
        app.RunUntil(() => app.TryFind(n => n.TestIdentifier == "add-project-recent") != null);
        f.ClickInWindow(app.FindByTestId("add-project-recent"));
        File.Delete(lost);
        f.ClickInWindow(app.FindByTestId("add-project-apply"));
        app.RunUntil(() => app.FindAllContainingText("Imported 1, skipped 1").Count > 0);
        Assert.IsNotEmpty(app.FindAllContainingText("missing.jsonl"));
        f.ClickInWindow(app.FindByRole(SemanticRole.Button, "OK"));
        app.RunUntil(() => f.Workspace.GroupThreads("").Count() == 2);
        var thread = f.Workspace.GroupThreads("").Single(s => (string?)s["id"] != "sample");
        f.Workspace.RequestThread((string)thread["id"]!, null);
        app.RunUntil(() => app.FindAllContainingText("Last train to Lyon").Count > 0 &&
            app.FindAll<ListNode>().Any(l => l.TestIdentifier == "conversation-timeline" && l.Count > 0));
        app.RunUntilIdle();
        Assert.IsEmpty(f.Workspace.Error);
    }

    [TestMethod]
    public void AddFiltersHiddenFoldersCompletesAPathAndCreatesARealDraft()
    {
        using var f = new Fixture();
        var app = f.App;
        f.Add();
        Assert.IsFalse(app.FindByTestId("add-project-apply").IsEnabled);
        app.Expect("add-project-folder-.hidden").IsAbsent();
        f.Replace("add-project-input", Path.Combine(f.Parent, "not-a-directory", "file"));
        app.RunUntil(() => app.FindAll<TextNode>().Any(n => n.Content.StartsWith("Couldn't list folders: ", StringComparison.Ordinal) &&
            n.Content.Contains("not-a-directory", StringComparison.Ordinal)));
        Assert.IsEmpty(f.Workspace.Error, f.Workspace.Error);
        f.Replace("add-project-input", ".");
        app.RunUntil(() => app.TryFind(n => n.TestIdentifier == "add-project-folder-.hidden") != null);
        f.Replace("add-project-input", "Lar");
        app.Expect("add-project-folder-Notes").IsAbsent();
        app.Press(Key.Tab);
        Assert.AreEqual(Path.Combine(f.Parent, "Larch") + Path.DirectorySeparatorChar, ((TextEditorNode)app.FindByTestId("add-project-input")).Text);
        app.Press(Key.Enter, KeyModifiers.Control);
        app.RunUntil(() => app.TryFind(n => n.TestIdentifier == "add-project-input") == null);
        app.RunUntil(() => app.FindAllAccessible(SemanticRole.Button).Any(n => n.Name == "Project Larch"));
        f.Add();
        f.Replace("add-project-input", "Cancelled folder");
        app.Press(Key.Escape);
        Assert.IsFalse(Directory.Exists(Path.Combine(f.Parent, "Cancelled folder")));
        f.Add();
        f.Replace("add-project-input", "Created folder");
        app.RunUntil(() => app.TryFind(n => n.TestIdentifier == "add-project-create") != null);
        app.ExpectText("Create").IsVisible();
        app.Click("add-project-apply");
        app.RunUntil(() => Directory.Exists(Path.Combine(f.Parent, "Created folder")) &&
            app.TryFind(n => n.TestIdentifier == "add-project-input") == null);
        app.RunUntil(() => app.FindAll<TextNode>().Any(n => n.Content == "Created folder" && n.BoundsInWindow.X > 255));
    }

    [TestMethod]
    public void ChangingTheRootShowsHostErrorsBrowsesAndMovesTheActualFolder()
    {
        using var f = new Fixture();
        var app = f.App;
        f.Change();
        f.Replace("change-project-path", "");
        app.Press(Key.Enter);
        app.ExpectText("Enter a directory path.").IsVisible();
        app.Click("change-project-browse");
        app.CancelFilePicker();
        Assert.AreEqual("", ((TextEditorNode)app.FindByTestId("change-project-path")).Text);
        app.Click("change-project-browse");
        app.AnswerFilePicker(Path.Combine(f.Parent, "Larch"));
        Assert.AreEqual(Path.Combine(f.Parent, "Larch"), ((TextEditorNode)app.FindByTestId("change-project-path")).Text);
        app.Press(Key.Escape);
        Assert.IsTrue(File.Exists(Path.Combine(f.First, "note.txt")));
        f.Change();
        string destination = Path.Combine(f.Parent, "Relocated");
        f.Replace("change-project-path", destination);
        app.Click("change-project-apply");
        app.RunUntil(() => app.FindAll<TextNode>().Any(n => n.Content.StartsWith("The machine rejected this path")));
        Assert.IsEmpty(f.Workspace.Error, f.Workspace.Error);
        var check = app.FindByTestId("change-project-move-files");
        app.Click(check);
        Assert.AreEqual(true, app.AccessibleElementOf(check)?.Toggled);
        app.Click("change-project-apply");
        try
        {
            app.RunUntil(() => File.Exists(Path.Combine(destination, "note.txt")) && app.TryFind(n => n.TestIdentifier == "change-project-path") == null);
        }
        catch (UITestException failure)
        {
            Assert.Fail(failure.Message + " " + f.Workspace.Error + " " +
                string.Join(" ", app.FindAll<TextNode>().Where(n => n.Content.Contains("rejected")).Select(n => n.Content)));
        }
        Assert.IsFalse(Directory.Exists(f.First));
    }
}
