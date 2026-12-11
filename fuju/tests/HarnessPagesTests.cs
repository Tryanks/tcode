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
                ["profiles"] = new JsonObject { ["fixture-notes"] = new JsonObject { ["kind"] = "codex", ["display_name"] = "Field Notes account" } }
            }.ToJsonString());
            using var app = UITest.Mount(() => new Machines(), new Size(1200, 1000));
            var workspace = app.Find<Workspace>();
            try
            {
                app.RunUntil(() => workspace.Online, TimeSpan.FromSeconds(20));
                app.Click(app.FindByLabel("Settings"));
                void Wait(string text) => app.RunUntil(() => app.FindAll<TextNode>().Any(n => n.Content == text), TimeSpan.FromSeconds(12));
                Wait("Harnesses");
                app.Click(app.FindByLabel("Harnesses"));
                Wait("Codex");
                app.Click(app.FindByLabel("Configure Codex"));
                Wait("Field Notes account");
                Wait("Default permissions");
                Wait("Binary");
                Wait("MCP servers");
                var scope = app.Within(app.Host.OverlayRoots[^1]);
                Assert.IsNotNull(scope.FindByLabel("Configure Codex"));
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
                Assert.IsNotNull(scope.FindByLabel("Name"));
                Assert.AreEqual(0, scope.FindAll<TextNode>().Count(n => n.Content == "MCP servers"));
                app.Click(scope.FindByRole(SemanticRole.Button, "Codex"));
                Wait("Default permissions");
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
