using System.Text.Json.Nodes;
using Fuju;
using Fuju.Accessibility;
using Fuju.Testing;
using Tcode.Host;

namespace Tcode.Tests;

[TestClass]
[DoNotParallelize]
public sealed class TraverseSettingsTests
{
    [TestMethod]
    public async Task ASlowHostNeverOffersAnInventedDefaultSource()
    {
        var directory = Directory.CreateTempSubdirectory("tcode-delayed-settings-");
        string? previous = Environment.GetEnvironmentVariable("TCODE_DATA_DIR");
        var snapshot = new TaskCompletionSource<JsonObject?>(TaskCreationOptions.RunContinuationsAsynchronously);
        var requested = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        try
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", directory.FullName);
            File.WriteAllText(Path.Join(directory.FullName, "mobile.json"), """{"language":"en"}""");
            await using var host = new HostRuntime(directory.FullName);
            host.Query("ping", _ => Wire.Tag("pong"));
            host.Topic("scope", _ => Wire.Tag("scope_snapshot", new JsonObject { ["scope"] = Wire.Tag("full") }));
            host.Topic("settings", call =>
            {
                requested.TrySetResult();
                return snapshot.Task.WaitAsync(call.Cancel);
            });
            await host.StartAsync();
            await using var endpoint = new LocalEndpoint(host);
            using var app = UITest.Mount(() => new Machines(), new Size(1200, 880));
            var workspace = app.Find<Workspace>();
            var limit = TimeSpan.FromSeconds(20);
            try
            {
                app.Await(requested.Task, limit);
                app.Click(app.FindByLabel("Settings"));
                app.RunUntil(() => app.FindAllContainingText("Traverse").Count > 0, limit);
                app.Click(app.FindByLabel("Traverse"));
                app.RunUntilIdle();
                Assert.IsEmpty(app.FindAllContainingText("Official Traverse"));
                Assert.IsEmpty(app.FindAllContainingText("Add self-hosted Traverse"));
                snapshot.SetResult(Wire.Tag("settings_snapshot", JsonNode.Parse(
                    """{"traverse":{"sources":[{"kind":"official","enabled":false},{"kind":"custom","enabled":true,"url":"http://127.0.0.1:9/selected"}]}}""")));
                app.RunUntil(() => app.FindAllContainingText("127.0.0.1:9/selected").Count > 0, limit);
                var target = app.FindByLabel("Edit Traverse URL · http://127.0.0.1:9/selected").BoundsInWindow;
                var position = new Point(target.X + target.Width / 2, target.Y + target.Height / 2);
                app.Window.Move(position);
                app.Window.Down(position);
                app.RunUntilIdle();
                app.Await(host.OnHostAsync(() => host.Publish("settings", Wire.Tag("settings_replaced", JsonNode.Parse(
                    """{"traverse":{"sources":[{"kind":"official","enabled":false},{"kind":"custom","enabled":true,"url":"http://127.0.0.1:9/selected"},{"kind":"custom","enabled":false,"url":"http://127.0.0.1:9/other"}]}}""")))), limit);
                app.RunUntil(() => app.FindAllContainingText("127.0.0.1:9/other").Count > 0, limit);
                app.Window.Up(position);
                app.RunUntilIdle();
                var input = (TextEditorNode)app.FindByRole(SemanticRole.TextInput, "Edit Traverse URL");
                Assert.AreEqual("http://127.0.0.1:9/selected", input.Text);
            }
            finally
            {
                snapshot.TrySetResult(null);
                app.Await(workspace.ShutDownForQuit(), limit);
            }
        }
        finally
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", previous);
            directory.Delete(true);
        }
    }
}
