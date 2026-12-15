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
    public void LeavingAnEndpointFieldKeepsThePickerAndStoredCredentialInSync()
    {
        var data = Directory.CreateTempSubdirectory("tcode-endpoint-");
        string? previous = Environment.GetEnvironmentVariable("TCODE_DATA_DIR");
        try
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", data.FullName);
            File.WriteAllText(Path.Combine(data.FullName, "mobile.json"), """{"language":"en"}""");
            File.WriteAllText(Path.Combine(data.FullName, "settings.json"), """
                {"profiles":{"rail":{"kind":"claude_code","display_name":"Lake District","custom_models":["local-old","unrelated"],
                "env":[{"name":"ANTHROPIC_BASE_URL","value":"https://models.example/"},
                       {"name":"ANTHROPIC_API_KEY","value":"","sensitive":true},{"name":"ANTHROPIC_MODEL","value":"local-old"}]}}}
                """);
            string secrets = Path.Combine(data.FullName, "secrets.json");
            File.WriteAllText(secrets, """{"rail":{"ANTHROPIC_API_KEY":"temporary"}}""");
            using var app = UITest.Mount(() => new Machines(), new Size(1200, 1100));
            var workspace = app.Find<Workspace>();
            var limit = TimeSpan.FromSeconds(12);
            JsonNode Account() => ProfileReadback.Preference(data, "profiles", "rail")!;
            string? SavedKey() => (string?)JsonNode.Parse(File.ReadAllText(secrets))?["rail"]?["ANTHROPIC_API_KEY"];
            TextEditorNode Field(string label) => (TextEditorNode)app.Within(app.Host.OverlayRoots[^1]).FindByLabel(label);
            void Wait(string text) => app.RunUntil(() => app.FindAll<TextNode>().Any(n => n.Content == text), limit);
            void Change(string label, string value)
            {
                app.Fill(Field(label), value);
                app.Press(Key.Tab);
            }
            try
            {
                app.RunUntil(() => workspace.Online, TimeSpan.FromSeconds(20));
                app.Click(app.FindByLabel("Settings"));
                Wait("Harnesses");
                app.Click(app.FindByLabel("Harnesses"));
                Wait("Claude Code");
                app.Click(app.FindByLabel("Configure Claude Code"));
                Wait("Lake District");
                app.Click(app.Within(app.Host.OverlayRoots[^1]).FindByLabel("Configure Lake District"));
                Wait("Accent color");
                Change("Name", "Coast line");
                app.RunUntil(() => (string?)Account()["display_name"] == "Coast line", limit);
                Wait("Coast line");
                app.Click(app.FindByLabel("Select #16a34a color"));
                app.RunUntil(() => (string?)Account()["accent_color"] == "#16a34a", limit);
                app.RunUntilIdle();
                var model = Field("Model");
                Assert.AreEqual("local-old", model.Text);
                Change("Model", "local-new");
                app.RunUntil(() => Account()["env"]!.AsArray().Any(row => (string?)row?["value"] == "local-new"), limit);
                app.RunUntil(() => Account()["custom_models"]!.ToJsonString() == """["unrelated","local-new"]""", limit);
                app.RunUntilIdle();
                Change("Model", "unrelated");
                app.RunUntil(() => Account()["custom_models"]!.ToJsonString() == """["unrelated"]""", limit);
                app.RunUntilIdle();
                Assert.AreSame(model, Field("Model"));
                Change("Model", "");
                app.RunUntil(() => Account()["custom_models"]!.AsArray().Count == 0, limit);
                Assert.IsFalse(Account()["env"]!.AsArray().Any(row => (string?)row?["name"] == "ANTHROPIC_MODEL"));
                Assert.IsEmpty(Field("API key").Text);
                Change("API key", "replacement");
                app.RunUntil(() => SavedKey() == "replacement", limit);
                Assert.IsEmpty(Field("API key").Text);
                Assert.DoesNotContain("replacement", Account().ToJsonString());
                var keyInput = Field("API key");
                app.Click(app.FindByLabel("Remove saved API key"));
                Wait("Cancel");
                app.Click(app.Within(app.Host.OverlayRoots[^1]).FindByRole(SemanticRole.Button, "Cancel"));
                app.RunUntil(() => app.Host.OverlayRoots.Length == 1, limit);
                Assert.AreEqual("replacement", SavedKey());
                app.Click(app.FindByLabel("Remove saved API key"));
                Wait("Cancel");
                app.Click(app.Within(app.Host.OverlayRoots[^1]).FindByRole(SemanticRole.Button, "Delete"));
                app.RunUntil(() => SavedKey() == null, limit);
                app.RunUntil(() => app.Host.OverlayRoots.Length == 1, limit);
                Assert.AreSame(keyInput, Field("API key"));
                Assert.IsTrue(Account()["env"]!.AsArray().Any(row => (string?)row?["value"] == "https://models.example/"));
                Change("API key", "new-key");
                app.RunUntil(() => SavedKey() == "new-key", limit);
                app.RunUntilIdle();
                app.Click(app.Within(app.Host.OverlayRoots[^1]).FindByRole(SemanticRole.Button, "+ Add"));
                Wait("Sensitive");
                var edit = app.Within(app.Host.OverlayRoots[^1]);
                app.Fill(edit.FindAll<TextEditorNode>().First(), "TRAIN_TOKEN");
                app.Click(edit.FindByRole(SemanticRole.Switch, "Sensitive"));
                app.RunUntilIdle();
                app.Fill(edit.FindAll<TextEditorNode>().Last(), "single-trip");
                app.Click(edit.FindByRole(SemanticRole.Button, "Save"));
                Wait("TRAIN_TOKEN");
                string? SavedVariable() => (string?)JsonNode.Parse(File.ReadAllText(secrets))?["rail"]?["TRAIN_TOKEN"];
                app.RunUntil(() => SavedVariable() == "single-trip", limit);
                Assert.DoesNotContain("single-trip", Account().ToJsonString());
                app.Click(app.Within(app.Host.OverlayRoots[^1]).FindByRole(SemanticRole.Button, "Remove variable"));
                app.RunUntil(() => SavedVariable() == null, limit);
                Assert.AreEqual("new-key", SavedKey());
            }
            finally { app.Await(workspace.ShutDownForQuit(), TimeSpan.FromSeconds(20)); }
        }
        finally
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", previous);
            data.Delete(true);
        }
    }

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
                ["profiles"] = new JsonObject { ["fixture-notes"] = new JsonObject { ["kind"] = "codex", ["display_name"] = "Field Notes account" } }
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
