using System.Net;
using System.Net.Sockets;
using System.Text;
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

    [TestMethod]
    public async Task IndependentManifestErrorsAndEditsFollowTheSelectedSource()
    {
        using var listener = new TcpListener(IPAddress.Loopback, 0);
        using var cancel = new CancellationTokenSource();
        listener.Start();
        var service = Serve(listener, cancel.Token);
        string server = $"http://{listener.LocalEndpoint}";
        string north = server + "/north", south = server + "/south", west = server + "/west";
        var folder = Directory.CreateTempSubdirectory("tcode-sources-");
        string? previous = Environment.GetEnvironmentVariable("TCODE_DATA_DIR");
        try
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", folder.FullName);
            File.WriteAllText(Path.Join(folder.FullName, "mobile.json"), """{"language":"en"}""");
            File.WriteAllText(Path.Join(folder.FullName, "settings.json"),
                """{"remote_hosting_enabled":true,"traverse":{"mode":"off"}}""");
            await using var host = await ApplicationHost.OpenAsync(folder.FullName, options: new(Port: 0, Advertise: false));
            await using var endpoint = new LocalEndpoint(host);
            using var app = UITest.Mount(() => new Machines(), new Size(1240, 960));
            var workspace = app.Find<Workspace>();
            void Wait(Func<bool> ready) => app.RunUntil(ready, TimeSpan.FromSeconds(20));
            bool Shows(string text) => app.FindAllContainingText(text).Any(n => n.Content.Contains(text, StringComparison.Ordinal));
            void Click(string label) => app.Click(app.FindByLabel(label));
            void Add(string url)
            {
                app.Fill((TextEditorNode)app.FindByLabel("Add self-hosted Traverse"), url);
                app.Press(Key.Enter);
            }
            try
            {
                Wait(() => workspace.Online);
                Click("Settings");
                Wait(() => Shows("Traverse"));
                Click("Traverse");
                Wait(() => Shows("Official Traverse"));
                Add(north);
                Wait(() => Shows(north) && Shows("Live"));
                app.Click(app.FindByText(north));
                Wait(() => Shows("live · fetched") && Shows("Lookup · unchecked"));
                Add(north);
                Wait(() => Shows("This instance is already in the list."));
                Add(south);
                Wait(() => Shows(south) && Shows("Failed") && Shows("cached · fetched"));
                app.Click(app.FindByText(south));
                Wait(() => Shows("Unsupported Traverse manifest."));
                Assert.IsTrue(Shows("cached · fetched"));
                Click("Edit Traverse URL · " + south);
                Wait(() => app.FindByRole(SemanticRole.TextInput, "Edit Traverse URL").IsFocused);
                var editor = (TextEditorNode)app.FindByRole(SemanticRole.TextInput, "Edit Traverse URL");
                app.Fill(editor, north);
                app.Press(Key.Enter);
                Wait(() => Shows("This instance is already in the list."));
                app.Fill(editor, west);
                app.Press(Key.Enter);
                Wait(() => Shows(west) && Shows("Live") && !Shows(south) && !Shows("Unsupported Traverse manifest."));
                app.Click(app.FindByText(west));
                Wait(() => Shows("live · fetched") && Shows("cached · fetched"));
                app.Click(app.FindByRole(SemanticRole.Switch, west));
                Wait(() => !Shows("live · fetched") && Shows("cached · fetched"));
                Click("Remove this Traverse instance · " + west);
                Wait(() => !Shows(west));
                Assert.IsTrue(Shows(north));
                app.Click(app.FindByRole(SemanticRole.Switch, north));
                Wait(() => !Shows("cached · fetched"));
                Click("Remote");
                Wait(() => Shows("New invitation"));
                Click("New invitation");
                Wait(() => Shows("Expires in "));
                StringAssert.Contains(((TextEditorNode)app.FindByLabel("INVITATION")).Text, "traverse=off");
            }
            finally { app.Await(workspace.ShutDownForQuit(), TimeSpan.FromSeconds(30)); }
        }
        finally
        {
            cancel.Cancel();
            service.GetAwaiter().GetResult();
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", previous);
            folder.Delete(true);
        }
    }

    private static async Task Serve(TcpListener listener, CancellationToken cancel)
    {
        try
        {
            while (!cancel.IsCancellationRequested)
            {
                using var client = await listener.AcceptTcpClientAsync(cancel);
                using var stream = client.GetStream();
                using var request = new StreamReader(stream, leaveOpen: true);
                string? start = await request.ReadLineAsync(cancel);
                while (await request.ReadLineAsync(cancel) is { Length: > 0 }) { }
                var body = start?.Contains("/south/relays.json", StringComparison.Ordinal) == true
                    ? """{"version":2,"relays":[]}"""
                    : """{"version":1,"relays":[],"pkarr":["https://127.0.0.1:9/lookup"]}""";
                var response = Encoding.ASCII.GetBytes($"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {body.Length}\r\nConnection: close\r\n\r\n{body}");
                await stream.WriteAsync(response, cancel);
            }
        }
        catch (OperationCanceledException) when (cancel.IsCancellationRequested) { }
    }
}
