using Fuju;
using Fuju.Testing;

namespace Tcode.Tests;

[TestClass]
[DoNotParallelize]
public sealed class CollaborationIntegrationTests
{
    [TestMethod]
    public void NewCollaborationStartsWithTheHostTemplateAndCanRestoreItAfterEditing()
    {
        var directory = Directory.CreateTempSubdirectory("tcode-collaboration-");
        string? previous = Environment.GetEnvironmentVariable("TCODE_DATA_DIR");
        try
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", directory.FullName);
            File.WriteAllText(Path.Combine(directory.FullName, "mobile.json"), """{"language":"en"}""");
            File.WriteAllText(Path.Combine(directory.FullName, "settings.json"),
                """{"providers":{"codex":{"custom_models":["fixture-review-model"]}}}""");
            using var app = UITest.Mount(() => new Machines(), new Size(1200, 800));
            var workspace = app.Find<Workspace>();
            try
            {
                app.RunUntil(() => workspace.Online, TimeSpan.FromSeconds(20));
                app.Click(app.FindByLabel("Settings"));
                app.RunUntil(() => app.FindAllContainingText("Collaboration").Any(n => n.Content == "Collaboration"));
                var row = app.FindByLabel("Collaboration").BoundsInWindow;
                app.Window.Click(new Point(row.X + row.Width / 2, row.Y + row.Height / 2));
                app.RunUntil(() => app.FindAllContainingText("for collaborators").Count != 0, TimeSpan.FromSeconds(12));
                app.Click(app.FindByText("New collaboration"));
                app.RunUntil(() => app.FindAll<TextEditorNode>().Any(e => e.Text.StartsWith("Take in the user's task")));
                var field = app.Find<TextEditorNode>(e => e.Text.StartsWith("Take in the user's task"));
                string template = field.Text;
                Assert.IsNotNull(app.FindByText("Choose the decision model"));
                app.Fill(field, "Review only the release checklist.");
                app.Click(app.FindByText("Restore template"));
                Assert.AreEqual(template, field.Text);
                app.Fill(app.FindByLabel("Name"), "Release review");
                app.Click(app.FindByText("Choose the decision model"));
                app.Click(app.FindByText("Codex"));
                app.Click(app.FindByText("fixture-review-model"));
                app.Click(app.FindByText("Create"));
                app.RunUntil(() => app.FindAllContainingText("Release review").Any(n => n.Content == "Release review"),
                    TimeSpan.FromSeconds(12));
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
