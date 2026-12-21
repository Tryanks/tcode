using Fuju;
using Fuju.Testing;
using Fuju.Accessibility;
using System.Text.Json.Nodes;

namespace Tcode.Tests;

[TestClass]
[DoNotParallelize]
public sealed class HarnessPagesTests
{
    [TestMethod]
    public void HarnessOverviewOpensAndReturnsFromAccountSettingsAndTheSignInForm()
    {
        var data = Directory.CreateTempSubdirectory("tcode-harness-pages-");
        string? previous = Environment.GetEnvironmentVariable("TCODE_DATA_DIR");
        try
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", data.FullName);
            File.WriteAllText(Path.Combine(data.FullName, "mobile.json"), """{"language":"en"}""");
            File.WriteAllText(Path.Combine(data.FullName, "settings.json"), new JsonObject
            {
                ["providers"] = new JsonObject { ["codex"] = new JsonObject { ["binary_path"] = OperatingSystem.IsWindows() ? Path.Combine(Environment.SystemDirectory, "where.exe") : "/bin/echo" } },
                ["acp_agents"] = new JsonObject { ["fixture-local"] = new JsonObject
                {
                    ["id"] = "fixture-local", ["name"] = "Notebook helper", ["version"] = "1.0",
                    ["launch"] = new JsonObject { ["kind"] = "custom", ["command"] = "fixture-command" }, ["enabled"] = false
                } },
                ["profiles"] = new JsonObject { ["fixture-notes"] = new JsonObject
                {
                    ["kind"] = "codex", ["display_name"] = "Field Notes account",
                    ["custom_models"] = new JsonArray("one", "two", "three", "four", "five", "six", "seven", "eight")
                } }
            }.ToJsonString());
            using var app = UITest.Mount(() => new Machines(), new Size(1200, 1000));
            var workspace = app.Find<Workspace>();
            try
            {
                app.RunUntil(() => workspace.Online, TimeSpan.FromSeconds(20));
                app.Click(app.FindByLabel("Settings"));
                void ProviderNotification() => workspace.OnSettingsEvent(new JsonObject
                {
                    ["event"] = new JsonObject { ["type"] = "providers_replaced" }
                });
                void Wait(string text) => app.RunUntil(() => app.FindAll<TextNode>().Any(n => n.Content == text), TimeSpan.FromSeconds(12));
                Wait("Harnesses");
                app.Click(app.FindByLabel("Harnesses"));
                Wait("Codex");
                var configureCodex = app.FindByLabel("Configure Codex");
                ProviderNotification();
                Assert.AreSame(configureCodex, app.FindByLabel("Configure Codex"));
                app.Click(configureCodex);
                Wait("Field Notes account");
                Wait("Default permissions");
                Wait("Binary");
                Wait("MCP servers");
                var scope = app.Within(app.Host.OverlayRoots[^1]);
                Assert.IsNotNull(scope.FindByLabel("Configure Codex"));
                app.Click(scope.FindByLabel("Default permissions"));
                Wait("Read Only");
                ProviderNotification();
                Assert.IsTrue(app.FindAll<TextNode>().Any(n => n.Content?.Contains("read-only sandbox") == true));
                var bounds = app.FindByRole(SemanticRole.Menu, "Default permissions").BoundsInWindow;
                Assert.AreEqual(2, app.Host.OverlayRoots.Length);
                Assert.IsTrue(bounds.Width > 500 && bounds.X >= 8 && bounds.Right <= 1192,
                    "The localized menu must fit the application's viewport when there is room.");
                app.Window.Resize(new Size(390, 844), 1);
                app.RunUntilIdle();
                var small = app.FindByRole(SemanticRole.Menu, "Default permissions").BoundsInWindow;
                Assert.IsTrue(small.X >= 8 && small.Right <= 382);
                var dialog = app.FindByRole(SemanticRole.Dialog, "Codex").BoundsInWindow;
                Assert.IsTrue(dialog.X >= 8 && dialog.Right <= 382 && dialog.Bottom <= 844);
                Assert.IsTrue(app.FindAll<TextNode>().Any(node => node.Content?.Contains("read-only sandbox") == true &&
                    node.BoundsInWindow.Right <= small.Right && node.Bounds.Height > 16));
                app.Window.Resize(new Size(1200, 800), 1);
                app.RunUntilIdle();
                app.Press(Key.Escape);
                app.RunUntil(() => app.Host.OverlayRoots.Length == 1);
                app.Click(scope.FindByLabel("Default permissions"));
                Wait("Read Only");
                app.Click(app.FindByRole(SemanticRole.MenuItem, "Read Only"));
                app.RunUntil(() => (string?)ProfileReadback.Preference(data, "providers", "codex", "default_permission") == "read_only");
                Wait("Read Only");
                scope = app.Within(app.Host.OverlayRoots[^1]);
                Assert.IsNotNull(scope.FindByText("Read Only"));
                app.Click(scope.FindByLabel("Configure Field Notes account"));
                Wait("Accent color");
                Wait("Advanced");
                scope = app.Within(app.Host.OverlayRoots[^1]);
                Assert.IsNotNull(scope.FindByLabel("Name"));
                var input = (TextEditorNode)scope.FindByLabel("Model ID");
                app.Fill(input, "notes/draft");
                app.Click(scope.FindByRole(SemanticRole.Button, "3 more models"));
                Wait("eight");
                Assert.AreSame(input, scope.FindByLabel("Model ID"));
                Assert.AreEqual("notes/draft", input.Text);
                app.Click(scope.FindByRole(SemanticRole.Button, "Codex"));
                Wait("Default permissions");
                app.Click(app.Within(app.Host.OverlayRoots[^1]).FindByLabel("Sign in to another account"));
                Wait("Copy settings, skills, commands and agents from the default account");
                scope = app.Within(app.Host.OverlayRoots[^1]);
                var accountName = (TextEditorNode)scope.FindByLabel("Name");
                app.Fill(accountName, "Notebook account");
                ProviderNotification();
                Assert.AreSame(accountName, scope.FindByLabel("Name"));
                Assert.AreEqual("Notebook account", accountName.Text);
                Assert.AreEqual(0, scope.FindAll<TextNode>().Count(n => n.Content == "MCP servers"));
                app.Click(scope.FindByRole(SemanticRole.Button, "Codex"));
                Wait("Default permissions");
                app.Press(Key.Escape);
                app.RunUntil(() => app.Host.OverlayRoots.IsEmpty);
                app.Click(app.FindByLabel("Configure Notebook helper"));
                Wait("Launch arguments");
                Wait("Remove Notebook helper");
                scope = app.Within(app.Host.OverlayRoots[^1]);
                var arguments = (TextEditorNode)scope.FindByLabel("Launch arguments");
                app.Fill(arguments, "--example");
                ProviderNotification();
                Assert.AreSame(arguments, scope.FindByLabel("Launch arguments"));
                Assert.IsTrue(arguments.IsFocused);
                app.Press(Key.Enter);
                app.RunUntil(() => (string?)ProfileReadback.Preference(data, "acp_agents", "fixture-local", "launch_args") == "--example");
                Assert.IsNotNull(scope.FindByText("Environment variables"));
                Assert.IsFalse(scope.FindAll<TextNode>().Any(n => n.Content == "Field Notes account"));
                app.Click(scope.FindByRole(SemanticRole.Button, "Remove…"));
                Wait("Cancel");
                app.Click(app.Within(app.Host.OverlayRoots[^1]).FindByRole(SemanticRole.Button, "Cancel"));
                Wait("Launch arguments");
                Assert.IsNotNull(ProfileReadback.Preference(data, "acp_agents", "fixture-local"));
                app.Click(app.Within(app.Host.OverlayRoots[^1]).FindByRole(SemanticRole.Button, "Remove…"));
                Wait("Cancel");
                app.Click(app.Within(app.Host.OverlayRoots[^1]).FindByRole(SemanticRole.Button, "Remove"));
                app.RunUntil(() => ProfileReadback.Preference(data, "acp_agents", "fixture-local") == null);
                app.RunUntil(() => app.Host.OverlayRoots.IsEmpty);
            }
            finally { app.Await(workspace.ShutDownForQuit(), TimeSpan.FromSeconds(30)); }
        }
        finally
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", previous);
            data.Delete(recursive: true);
        }
    }
}
