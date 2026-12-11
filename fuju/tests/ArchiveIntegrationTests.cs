using Fuju;
using Fuju.Testing;

namespace Tcode.Tests;

[TestClass]
[DoNotParallelize]
public sealed class ArchiveIntegrationTests
{
    [TestMethod]
    public async Task OpeningArchivedThreadsLoadsTheHostReplica()
    {
        var directory = Directory.CreateTempSubdirectory("tcode-archive-");
        string? previous = Environment.GetEnvironmentVariable("TCODE_DATA_DIR");
        try
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", directory.FullName);
            File.WriteAllText(Path.Combine(directory.FullName, "mobile.json"), """{"language":"en"}""");
            var project = directory.CreateSubdirectory("fixture");
            await using (var host = new Connection())
            {
                await host.StartAsync(null, _ => { }, _ => { });
                await host.RequestAsync("command", "create_project", new System.Text.Json.Nodes.JsonObject { ["root"] = project.FullName });
            }
            using var app = UITest.Mount(() => new Machines(), new Size(1200, 800));
            var workspace = app.Find<Workspace>();
            try
            {
                app.RunUntil(() => workspace.Online, TimeSpan.FromSeconds(20));
                workspace.Page = "settings";
                app.RunUntil(() => app.FindAll<Node>().Any(n => n.TestIdentifier == "settings-nav-archived"));
                app.Click("settings-nav-archived");
                try
                {
                    app.RunUntil(() => app.FindAll<TextNode>().Any(n => n.Content == "No archived threads"), TimeSpan.FromSeconds(12));
                }
                catch (UITestException error)
                {
                    Assert.Fail(error.Message + " " + workspace.Error + " " + string.Join(" | ", app.FindAll<TextNode>().Select(n => n.Content)));
                }
            }
            finally { app.Await(workspace.ShutDownForQuit()); }
        }
        finally
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", previous);
            directory.Delete(true);
        }
    }
}
