using System.Text.Json.Nodes;
using Fuju;
using Fuju.Testing;
using Tcode.Host;

namespace Tcode.Tests;

[TestClass, DoNotParallelize]
public sealed class ProjectMoveTests
{
    [TestMethod]
    [DataRow("en")]
    [DataRow("ja")]
    [DataRow("zh-CN")]
    public void TheMoveSummaryDistinguishesCountsPathsAndTargetFailures(string language)
    {
        var locale = new Locale(language);
        var info = JsonNode.Parse("""
            {"git":true,"branches":1,"dirty_checkouts":2,"threads":0,"archived_threads":7,"bytes":8192,
             "ignored_files":["cache/a.txt"],"relayed":true,"blockers":[
              {"type":"quick_chat"},{"type":"inside_repository"},{"type":"threads_running","content":3},
              {"type":"pending_approvals","content":1},{"type":"queued_messages","content":2},
              {"type":"terminals_open","content":1},{"type":"merge_in_progress","content":{"path":"work/a"}},
              {"type":"missing_checkout","content":{"path":"work/b","thread":"Review"}},
              {"type":"target_refuses"},{"type":"target_version"},{"type":"target_unreachable"}]}
            """)!;
        var preview = new ProjectMovePreview(info, "Studio", locale.Get);
        Assert.IsTrue(preview.Relayed && preview.Blocked);
        StringAssert.Contains(preview.Code, "8 KiB");
        StringAssert.Contains(preview.Code, "2");
        StringAssert.Contains(preview.Threads, "7");
        Assert.AreEqual(locale.Get("machines.move.ignored_include_one"), preview.Include);
        var notes = preview.Blockers.ToList();
        Assert.AreEqual(11, notes.Distinct().Count());
        StringAssert.Contains(notes[2], "3");
        StringAssert.Contains(notes[6], "work/a");
        StringAssert.Contains(notes[7], "Review");
        StringAssert.Contains(notes[7], "work/b");
        foreach (var line in notes.Skip(8)) StringAssert.Contains(line, "Studio");
        foreach (var text in notes.Append(preview.Note).Append(preview.Code).Append(preview.Threads)
                     .Append(preview.Rejection("invalid_move_root", "occupied")))
        {
            Assert.IsFalse(text.Contains("%{") || text.Contains("machines.move."), text);
        }
    }

    [TestMethod]
    public async Task MoveADirtyRepositoryFromTheSidebarCorrectThePathAndFollowTheThread()
    {
        var root = Directory.CreateTempSubdirectory("tcode-transfer-");
        var previous = Environment.GetEnvironmentVariable("TCODE_DATA_DIR");
        string Folder(string part) => root.CreateSubdirectory(part).FullName;
        var profile = Folder("source");
        var checkout = Folder("field-notes");
        string destination = Path.Join(Folder("projects"), "edited");
        using var stop = new CancellationTokenSource(TimeSpan.FromSeconds(85));
        try
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", profile);
            File.WriteAllText(Path.Join(profile, "mobile.json"), """{"language":"en","sidebar_layout":"grouped"}""");
            void Git(params string[] args) => GitControlTests.Git(checkout, args);
            void Save(string file, string text) => File.WriteAllText(Path.Join(checkout, file), text);
            Git("init", "--quiet", "--initial-branch=main");
            Git("config", "user.name", "Writer");
            Git("config", "user.email", "test@example.invalid");
            Git("config", "commit.gpgsign", "false");
            Git("config", "core.autocrlf", "false");
            Save(".gitignore", "notes.txt\nskip.txt\n");
            Save(".worktreeinclude", "notes.txt\n");
            Save("outline.md", "Outline");
            Git("add", ".");
            Git("commit", "-qm", "Start a book");
            Git("branch", "proofread");
            Save("outline.md", "In the index");
            Git("add", "outline.md");
            Save("outline.md", "In the checkout");
            Save("notes.txt", "Bring along");
            Save("skip.txt", "Keep local");
            Save("untracked.md", "New chapter");
            await using var source = await ApplicationHost.OpenAsync(profile, cancel: stop.Token,
                options: new(Port: 0, RemoteEnabled: true, Advertise: false, Name: "Notebook", Traverse: []));
            await using var other = await ApplicationHost.OpenAsync(Folder("destination"), cancel: stop.Token,
                options: new(Port: 0, RemoteEnabled: true, Advertise: false, Name: "Studio", Traverse: []));
            await other.OnHostAsync(() => other.Settings["new_project_dir"] = Folder("projects"));
            await source.OnHostAsync(() =>
            {
                source.Projects["pad"] = new() { ["id"] = "pad", ["name"] = "Pad", ["root"] = Folder("pad"), ["created_at"] = 50L };
                source.Settings["last_project_id"] = "pad";
                source.Projects["notes"] = new() { ["id"] = "notes", ["name"] = "Notes", ["root"] = checkout, ["created_at"] = 100L };
                foreach (var id in new[] { "proof", "older" })
                {
                    var row = source.Sessions[id] = new(id);
                    row.Meta = new() { ["id"] = id, ["title"] = id, ["cwd"] = checkout, ["project_id"] = "notes",
                        ["created_at"] = 101L, ["updated_at"] = 102L, ["provider"] = "codex" };
                    if (id == "older") row.Meta["archived_at"] = 104L;
                    source.Append(row, new(AgentKind.ItemCompleted, new() { ["id"] = "entry",
                        ["content"] = new JsonObject { ["kind"] = "user_message", ["text"] = "Review the epilogue" } }));
                }
                return true;
            });
            async Task<JsonNode> Hosting(HostRuntime host, JsonObject action) =>
                (await host.InvokeAsync(HostPeer.Local, "query", "hosting", new() { ["action"] = action }, stop.Token))["content"]!;
            await Hosting(source, Wire.Tag("group", Wire.Tag("create", new JsonObject { ["name"] = "Desk" })));
            var invite = (string)(await Hosting(source, Wire.Tag("new_invitation")))["invite"]!;
            var target = await Hosting(other, Wire.Tag("group", Wire.Tag("join",
                new JsonObject { ["link"] = invite, ["address"] = "127.0.0.1" })));
            var machine = (string)target["host_id"]!;
            await using var endpoint = new LocalEndpoint(source);
            var shell = new Machines();
            using var app = UITest.Mount(() => shell, new Size(1200, 800));
            var local = app.Find<Workspace>();
            local.RequestThread("proof", null);
            var limit = TimeSpan.FromSeconds(24);
            void Wait(Func<bool> ready) => app.RunUntil(ready, limit);
            bool Has(string label) => app.FindAllContainingText(label).Any();
            bool Live(string id) => app.TryFind(n => n.TestIdentifier == id && n.IsMounted && n.IsVisible && n.BoundsInWindow.Width > 0) != null;
            try
            {
                Wait(() => Live("thread-proof") && local.MachineGroup?["machines"]?.AsArray().Count == 2);
                app.RightClick(app.FindByLabel("Project Notes"));
                Wait(() => Has("Move to machine…"));
                app.Click(app.FindByText("Move to machine…"));
                Wait(() => Live("move-refresh"));
                Assert.IsTrue(Has("Studio does not take projects from the group now."), local.Error);
                app.Await(Hosting(other, Wire.Tag("group", Wire.Tag("set_accept_projects", true))), limit);
                app.Click("move-refresh");
                Wait(() => Live("move-destination"));
                Assert.IsTrue(Has("2 branches") && Has("1 checkout with uncommitted changes"));
                Assert.IsTrue(Has("1 thread, 1 archived"));
                Assert.IsTrue(Has("Bring 1 ignored file along") && Has("notes.txt") && !Has("skip.txt"));
                var field = (TextEditorNode)app.FindByTestId("move-destination");
                Assert.AreEqual("Notes", Path.GetFileName(field.Text));
                app.Fill(field, checkout);
                app.Click("move-ignored");
                app.Click("move-apply");
                Wait(() => Has("That folder cannot take the project"));
                Assert.AreEqual(checkout, field.Text);
                app.Fill(field, destination);
                app.Click("move-apply");
                try { Wait(() => Live("open-project-move")); }
                catch (UITestException e)
                {
                    var progress = app.Await(source.InvokeAsync(HostPeer.Local, "subscribe", "project_moves", new()), limit);
                    Assert.Fail(e.Message + "\n" + progress + "\n" + local.Error + "\n" + string.Join("|", app.FindAll<TextNode>().Select(t => t.Content)));
                }
                Assert.IsTrue(Has("Moved to Studio."));
                Assert.AreEqual("In the checkout", File.ReadAllText(Path.Join(destination, "outline.md")));
                Assert.AreEqual("In the index", GitControlTests.Git(destination, "show", ":outline.md"));
                Assert.AreEqual("New chapter", File.ReadAllText(Path.Join(destination, "untracked.md")));
                Assert.AreEqual("Bring along", File.ReadAllText(Path.Join(destination, "notes.txt")));
                Assert.IsFalse(File.Exists(Path.Join(destination, "skip.txt")));
                Assert.AreEqual("Keep local", File.ReadAllText(Path.Join(checkout, "skip.txt")));
                app.Click("open-project-move");
                Wait(() => !Live("open-project-move"));
                Wait(() => shell.Selected == machine || shell.Choosing || local.Page == "hosts");
                Assert.AreEqual(machine, shell.Selected, "The destination must be available on a freshly created group.");
                Wait(() => Has("Moved in from Notebook") && Has("Review the epilogue"));
                Assert.IsEmpty(local.Error);
                (string Machine, string Thread, long? At)? visited = null;
                local.ActivateRemoteThread = (host, id, position) => visited = (host, id, position);
                local.RequestThread("proof", 42);
                Wait(() => visited != null);
                Assert.AreEqual((machine, "proof", (long?)42), visited);
            }
            finally { app.Await(shell.ConfirmQuit(), limit); }
        }
        finally
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", previous);
            if (OperatingSystem.IsWindows())
                foreach (string file in Directory.EnumerateFiles(root.FullName, "*", SearchOption.AllDirectories))
                    File.SetAttributes(file, FileAttributes.Normal);
            root.Delete(true);
        }
    }
}
