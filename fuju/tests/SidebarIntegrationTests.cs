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
                app.Fill("thread-search", "absent-123");
                app.RunUntil(() => !app.FindAll<Node>().Any(n => n.TestIdentifier == thread));
                app.Fill("thread-search", "");
                app.RunUntil(() => app.FindAll<Node>().Any(n => n.TestIdentifier == thread));
                app.Click(thread);
                app.RunUntil(() => workspace.Page == "chat");
                app.Click("project-filter");
                app.Click(app.FindByText("Collapse sidebar"));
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
}
