#if TCODE_VISUAL_PHONE
using System.Text.Json.Nodes;
using Fuju;
using Fuju.Testing;

namespace Tcode.Tests;

[TestClass, DoNotParallelize]
public sealed class CompactComposerLayoutTests
{
    [TestMethod]
    public void CompactComposerSeparatesLivePermissionAndUsageControlsFromSending()
    {
        var directory = Directory.CreateTempSubdirectory("tcode-touch-composer-");
        string? previous = Environment.GetEnvironmentVariable("TCODE_DATA_DIR");
        try
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", directory.FullName);
            string project = directory.CreateSubdirectory("notes").FullName;
            File.WriteAllText(Path.Combine(directory.FullName, "sessions.json"), new JsonObject
            {
                ["projects"] = new JsonArray(new JsonObject { ["id"] = "notes", ["name"] = "Notes", ["root"] = project, ["created_at"] = 100 }),
                ["sessions"] = new JsonArray(new JsonObject { ["id"] = "original", ["title"] = "Compact composer",
                    ["provider"] = "codex", ["cwd"] = project, ["project_id"] = "notes", ["created_at"] = 100, ["updated_at"] = 101 })
            }.ToJsonString());
            var ws = new Workspace("", () => {});
            using var app = UITest.Mount(() => ws, new Size(390, 844));
            try
            {
                ws.RequestThread("original", null);
                app.RunUntil(() => app.TryFind(n => n.TestIdentifier == "composer-permissions") != null, TimeSpan.FromSeconds(25));
                var permission = app.FindByTestId("composer-permissions").BoundsInWindow;
                var model = app.FindByTestId("composer-model").BoundsInWindow;
                var ring = app.FindByTestId("composer-context-meter").BoundsInWindow;
                var send = app.FindByTestId("send-message").BoundsInWindow;
                Assert.IsTrue(ring.Y >= send.Bottom && permission.Y >= model.Bottom);
                Assert.AreEqual(44, send.Width, 1);
                Assert.AreEqual(44, ring.Width, 1);
                app.Click("composer-context-meter");
                app.ExpectText("Waiting for context observation").IsVisible();
                app.Press(Key.Escape);
                app.Click("composer-permissions");
                app.Expect("permission-options").IsVisible();
                app.Press(Key.Escape);
            }
            finally { app.Await(ws.ShutDownForQuit()); }
        }
        finally
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", previous);
            directory.Delete(recursive: true);
        }
    }
}
#endif
