using System.Text.Json.Nodes;
using Fuju;
using Fuju.Testing;

namespace Tcode.Tests;

[TestClass]
[DoNotParallelize]
public sealed class SidebarIntegrationTests
{
    [TestMethod]
    public async Task AnExistingProjectCanBeFoundAndOpenedFromTheGroupedSidebar()
    {
        var directory = Directory.CreateTempSubdirectory("tcode-sidebar-");
        string? previous = Environment.GetEnvironmentVariable("TCODE_DATA_DIR");
        try
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", directory.FullName);
            var path = directory.CreateSubdirectory("sidebar-project").FullName;
            File.WriteAllText(Path.Combine(directory.FullName, "mobile.json"),
                """{"language":"en","sidebar_layout":"grouped","future_option":17}""");
            string projectId;
            await using (var host = new Connection())
            {
                await host.StartAsync(null, _ => { }, _ => { });
                using var timeout = new CancellationTokenSource(TimeSpan.FromSeconds(30));
                var project = await host.RequestAsync("command", "create_project", new JsonObject { ["root"] = path }, timeout.Token);
                projectId = (string)project!["content"]!;
            }
            using var app = UITest.Mount(() => new Machines(), new Size(1200, 800));
            var workspace = app.Find<Workspace>();
            try
            {
                string create = "new-in-project-" + projectId;
                app.RunUntil(() => app.FindAll<Node>().Any(n => n.TestIdentifier == create), TimeSpan.FromSeconds(30));
                app.Click(create);
                bool ThreadRow(Node n) => n.TestIdentifier is { } key && key.StartsWith("thread-", StringComparison.Ordinal) && key != "thread-search";
                app.RunUntil(() => app.FindAll<Node>().Any(ThreadRow), TimeSpan.FromSeconds(30));
                string thread = app.FindAll<Node>().Single(ThreadRow).TestIdentifier!;
                app.Click("sidebar-search");
                app.RunUntil(() => workspace.Page == "palette");
                var search = app.FindByLabel("Search commands, projects, and threads…");
                app.Fill(search, "absent-123");
                app.RunUntil(() => app.FindByText("No matches") != null);
                app.Press(Key.Escape);
                app.Click(thread);
                app.RunUntil(() => workspace.Page == "chat");
                var conversation = app.Find(n => n.TestIdentifier == "conversation").BoundsInWindow;
                Assert.AreEqual(256f, conversation.X, 1f);
                Assert.AreEqual(944f, conversation.Width, 1f);
                app.Click(app.FindByLabel("Collapse sidebar"));
                app.RunUntil(() => (bool?)DevicePreferences.Read("sidebar_collapsed") == true);
                app.Click(app.FindByLabel("Expand sidebar"));
                app.RunUntil(() => (bool?)DevicePreferences.Read("sidebar_collapsed") == false);
                Assert.AreEqual(17, (int?)DevicePreferences.Read("future_option"));
                Assert.IsEmpty(workspace.Error);
            }
            finally { app.Await(workspace.ShutDownForQuit()); }
        }
        finally
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", previous);
            directory.Delete(recursive: true);
        }
    }

    [TestMethod]
    public async Task OpeningASettledThreadOutsideTheIndexRevealsItsProjectShelf()
    {
        var directory = Directory.CreateTempSubdirectory("tcode-settled-sidebar-");
        string? previous = Environment.GetEnvironmentVariable("TCODE_DATA_DIR");
        try
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", directory.FullName);
            var project = directory.CreateSubdirectory("notes");
            var index = new JsonObject
            {
                ["projects"] = new JsonArray(new JsonObject
                {
                    ["id"] = "notes", ["name"] = "Notes", ["root"] = project.FullName, ["created_at"] = 100
                }),
                ["sessions"] = new JsonArray(new JsonObject
                {
                    ["id"] = "done", ["title"] = "Finished notes", ["provider"] = "codex", ["cwd"] = project.FullName,
                    ["project_id"] = "notes", ["created_at"] = 101, ["updated_at"] = 102,
                    ["settled_at"] = 103, ["settled_override"] = "settled"
                })
            };
            File.WriteAllText(Path.Combine(directory.FullName, "sessions.json"), index.ToJsonString());
            File.WriteAllText(Path.Combine(directory.FullName, "mobile.json"), """{"language":"en","sidebar_layout":"grouped"}""");
            await using (var host = new Connection())
            {
                await host.StartAsync(null, _ => { }, _ => { });
                using var timeout = new CancellationTokenSource(TimeSpan.FromSeconds(30));
                var page = await host.RequestAsync("query", "thread_family", new JsonObject { ["session_id"] = "done" }, timeout.Token);
                Assert.AreEqual("done", (string?)page?["content"]?["sessions"]?[0]?["id"]);
            }

            using var app = UITest.Mount(() => new Machines(), new Size(1200, 800));
            var workspace = app.Find<Workspace>();
            try
            {
                bool Shown() => app.FindAll<Node>().Any(n => n.TestIdentifier == "thread-done");
                Assert.IsFalse(Shown());
                app.Host.AppWindow.Post(() => workspace.RequestThread("done", null));
                app.RunUntil(Shown, TimeSpan.FromSeconds(30));
                app.Click(app.FindByLabel("Settled 1"));
                app.RunUntilIdle();
                Assert.IsTrue(Shown());
                Assert.IsEmpty(workspace.Error);
            }
            finally { app.Await(workspace.ShutDownForQuit(), TimeSpan.FromSeconds(30)); }
        }
        finally
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", previous);
            directory.Delete(recursive: true);
        }
    }
}
