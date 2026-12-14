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
        internal UITest App { get; }
        internal Workspace Workspace { get; }
        internal Fixture()
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", profile.FullName);
            Parent = profile.CreateSubdirectory("workspace").FullName;
            First = Directory.CreateDirectory(Path.Combine(Parent, "Notes")).FullName;
            Directory.CreateDirectory(Path.Combine(Parent, "Larch"));
            Directory.CreateDirectory(Path.Combine(Parent, ".hidden"));
            File.WriteAllText(Path.Combine(First, "note.txt"), "An original note.");
            File.WriteAllText(Path.Combine(profile.FullName, "mobile.json"), """{"language":"en","sidebar_layout":"grouped"}""");
            File.WriteAllText(Path.Combine(profile.FullName, "settings.json"), new JsonObject
            {
                ["language"]="en", ["sidebar_layout"]="grouped", ["new_project_dir"]=Parent, ["project_start"]="custom", ["project_start_custom"]=Parent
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
        private void ClickInWindow(Node control, PointerButton button = PointerButton.Primary)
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
