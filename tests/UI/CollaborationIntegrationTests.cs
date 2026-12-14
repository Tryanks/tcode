using System.Text.Json.Nodes;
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
                app.Click(app.FindByLabel("fixture-review-model"));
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

    [TestMethod]
    public void ModelGuideShowsItsSavedStateAndOpensTheExistingResearchThread()
    {
        var directory = Directory.CreateTempSubdirectory("tcode-guide-");
        string? previous = Environment.GetEnvironmentVariable("TCODE_DATA_DIR");
        try
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", directory.FullName);
            File.WriteAllText(Path.Combine(directory.FullName, "mobile.json"), """{"language":"en"}""");
            File.WriteAllText(Path.Combine(directory.FullName, "settings.json"), """
                {"providers":{"codex":{"custom_models":["Notebook reviewer","Notebook editor"]}},
                "collaborations":[{"id":"release","name":"Release review","lead":{"provider":"codex","model":"Notebook editor"},
                    "members":[{"id":"reviewer","provider":"codex","model":"Notebook reviewer"}]}],
                "model_guides":[{"provider":"codex","model":"Notebook reviewer","text":"Review the notebook.",
                    "thread_id":"research"}]}
                """);
            File.WriteAllText(Path.Combine(directory.FullName, "sessions.json"), new JsonObject
            {
                ["projects"] = new JsonArray(),
                ["sessions"] = new JsonArray(new JsonObject { ["id"] = "research", ["title"] = "Notebook research",
                    ["provider"] = "codex", ["cwd"] = directory.FullName, ["created_at"] = 100, ["updated_at"] = 101 })
            }.ToJsonString());
            using var app = UITest.Mount(() => new Machines(), new Size(1200, 800));
            var workspace = app.Find<Workspace>();
            try
            {
                app.RunUntil(() => workspace.Online, TimeSpan.FromSeconds(20));
                app.Click(app.FindByLabel("Settings"));
                app.RunUntil(() => app.FindAll<TextNode>().Any(n => n.Content == "Collaboration"));
                var navigation = app.FindByLabel("Collaboration");
                app.Click(app.FindByLabel("System notifications"));
                app.RunUntil(() => (bool?)DevicePreferences.Read("system_notifications") == true);
                app.AdvanceTime(TimeSpan.FromMilliseconds(20));
                Assert.AreSame(navigation, app.FindByLabel("Collaboration"),
                    "An unrelated preference change must preserve the current navigation target.");
                var renamed = app.Await(workspace.SendCommand("patch_settings", new()
                {
                    ["patch"] = new JsonObject { ["type"] = "remote_host_name", ["content"] = "Notebook test host" }
                }));
                Assert.AreEqual("unit", renamed?["type"]?.ToString());
                app.RunUntil(() => app.FindAll<TextNode>().Any(n => n.Content == "Notebook test host settings"),
                    TimeSpan.FromSeconds(12));
                Assert.AreSame(navigation, app.FindByLabel("Collaboration"),
                    "Receiving the machine name updates the heading without unmounting its links.");
                app.Click(navigation);
                app.RunUntil(() => app.FindAll<TextNode>().Any(n => n.Content == "Notebook reviewer"));
                var guideRow = app.FindByLabel("Notebook reviewer · model guide");
                app.Click(guideRow);
                app.RunUntil(() => app.FindAll<TextEditorNode>().Any(e => e.Text == "Review the notebook."));
                var field = app.Find<TextEditorNode>(e => e.Text == "Review the notebook.");
                var dialog = app.Within(app.Host.OverlayRoots[^1]);
                Assert.IsNotNull(dialog.FindByText("Research again"));
                app.Fill(field, "");
                app.RunUntil(() => dialog.FindAll<TextNode>().Any(n => n.Content == "None yet"));
                Assert.IsNotNull(dialog.FindByText("Research"));
                app.Fill(field, "Review the release.");
                // The badge reflects the host acknowledgement, not just the local draft.
                app.RunUntil(() => dialog.FindAll<TextNode>().Any(n => n.Content == "Written"));
                app.Click(app.FindByText("Done"));
                app.RunUntil(() => app.Host.OverlayRoots.IsEmpty);
                Assert.AreSame(guideRow, app.FindByLabel("Notebook reviewer · model guide"));
                app.Click(guideRow);
                app.RunUntil(() => app.FindAll<TextEditorNode>().Any(e => e.Text == "Review the release."));
                app.Click(app.Within(app.Host.OverlayRoots[^1]).FindByText("Open thread"));
                app.RunUntil(() => workspace.Page == "chat" && app.FindAll<TextNode>().Any(n => n.Content == "Notebook research"));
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
