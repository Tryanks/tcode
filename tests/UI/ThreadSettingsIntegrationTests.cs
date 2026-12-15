using Fuju;
using Fuju.Testing;

namespace Tcode.Tests;

[TestClass]
[DoNotParallelize]
public sealed class ThreadSettingsIntegrationTests
{
    [TestMethod]
    public void InactiveThreadSettlementShowsItsInlineThresholdAndStartsAtThreeDaysWhenEnabledAgain()
    {
        var directory = Directory.CreateTempSubdirectory("tcode-thread-settings-");
        string? previous = Environment.GetEnvironmentVariable("TCODE_DATA_DIR");
        try
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", directory.FullName);
            File.WriteAllText(Path.Combine(directory.FullName, "mobile.json"), """{"language":"en"}""");
            File.WriteAllText(Path.Combine(directory.FullName, "settings.json"), """{"auto_settle_after_days":4.5}""");
            using var app = UITest.Mount(() => new Machines(), new Size(1200, 1000));
            var workspace = app.Find<Workspace>();
            try
            {
                void Click(string label)
                {
                    var bounds = app.FindByLabel(label).BoundsInWindow;
                    app.Window.Click(new Point(bounds.X + bounds.Width / 2, bounds.Y + bounds.Height / 2));
                }
                app.RunUntil(() => workspace.Online, TimeSpan.FromSeconds(20));
                Click("Settings");
                app.RunUntil(() => app.FindAllContainingText("Threads").Any(n => n.Content == "Threads"));
                Click("Threads");
                app.RunUntil(() => app.FindAllContainingText("Auto-settle inactive threads").Count != 0);
                var field = (TextEditorNode)app.FindByLabel("Days before auto-settle");
                Assert.AreEqual("4.5", field.Text);
                app.Click("reset-settle-days");
                app.RunUntil(() => field.Text == "3");
                Assert.AreSame(field, app.FindByLabel("Days before auto-settle"));
                app.Fill(field, "2.75");
                app.Press(Key.Enter);
                app.RunUntil(() => field.Text == "2.75" && app.TryFind(n => n.TestIdentifier == "reset-settle-days") != null);
                Click("Auto-settle inactive threads");
                app.RunUntil(() => app.FindAllContainingText("Days before auto-settle").Count == 0);
                Click("Auto-settle inactive threads");
                app.RunUntil(() => app.FindAllContainingText("Days before auto-settle").Count != 0);
                Assert.AreEqual("3", ((TextEditorNode)app.FindByLabel("Days before auto-settle")).Text);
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
