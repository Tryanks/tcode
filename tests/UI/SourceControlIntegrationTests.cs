using Fuju;
using Fuju.Testing;

namespace Tcode.Tests;

[TestClass]
[DoNotParallelize]
public sealed class SourceControlIntegrationTests
{
    [TestMethod]
    public void ManagingAPausedHostRequiresATokenAndConfirmsRemoval()
    {
        const string address = "forgejo.example.invalid";
        var profile = Directory.CreateTempSubdirectory("tcode-git-platform-");
        string? previous = Environment.GetEnvironmentVariable("TCODE_DATA_DIR");
        try
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", profile.FullName);
            File.WriteAllText(Path.Combine(profile.FullName, "mobile.json"), """{"language":"en"}""");
            File.WriteAllText(Path.Combine(profile.FullName, "settings.json"),
                """{"source_control":{"hosts":{"forgejo.example.invalid":{"kind":"forgejo","enabled":false}}}}""");
            using var app = UITest.Mount(() => new Machines(), new Size(1200, 800));
            var workspace = app.Find<Workspace>();
            try
            {
                void ClickLabel(string label)
                {
                    var bounds = app.FindByLabel(label).BoundsInWindow;
                    app.Window.Click(new Point(bounds.X + bounds.Width / 2, bounds.Y + bounds.Height / 2));
                }
                void Wait(string state, Func<bool> completed)
                {
                    try { app.RunUntil(completed, TimeSpan.FromSeconds(12)); }
                    catch (UITestException ex)
                    {
                        Assert.Fail(state + ": " + ex.Message + " " + string.Join(" | ", app.FindAll<TextNode>().Select(n => n.Content)));
                    }
                }
                app.RunUntil(() => workspace.Online, TimeSpan.FromSeconds(20));
                ClickLabel("Settings");
                Wait("settings navigation", () => app.FindAllContainingText("Git Platforms").Count != 0);
                ClickLabel("Git Platforms");
                Wait("Git platform settings", () => app.FindAllContainingText("Manage").Any(n => n.Content == "Manage"));
                ClickLabel(address);
                Wait("host editor", () => app.FindAllContainingText("Verify and save").Count != 0);
                Assert.IsFalse(app.FindByLabel("Verify and save").IsEnabled);
                var field = (TextEditorNode)app.FindByLabel("New token");
                app.Fill(field, "example-only");
                Assert.AreEqual(12, field.Text.Length, "typed synthetic value did not reach the focused editor");
                Assert.AreEqual(12, ((TextEditorNode)app.FindByLabel("New token")).Text.Length, "a settings refresh lost input");
                Wait("typed token", () => app.FindByLabel("Verify and save").IsEnabled);
                ClickLabel("Remove Git platform…");
                Wait("confirm removal", () => app.FindAllContainingText("Its saved token is deleted").Count != 0);
                ClickLabel("Remove");
                Wait("host removed", () => app.FindAllContainingText(address).Count == 0);
                Assert.IsNotNull(app.FindByText("github.com"));

                ClickLabel("Add Git platform…");
                Wait("new host editor", () => app.FindAllContainingText("Continue").Count != 0);
                ClickLabel("Continue");
                Wait("duplicate host validation", () => app.FindAllContainingText("github.com is already in the list.").Count != 0);
                var addressField = (TextEditorNode)app.FindByLabel("Address");
                app.Fill(addressField, "https://Example.Invalid:8123/group/");
                ClickLabel("Continue");
                Wait("GitHub path refusal", () => app.FindAllContainingText("without a port or path").Count != 0);
                ClickLabel("Forgejo");
                Assert.AreEqual("https://Example.Invalid:8123/group/", ((TextEditorNode)app.FindByLabel("Address")).Text);
                ClickLabel("Continue");
                Wait("newly added host token editor", () => app.FindAllContainingText("Connect example.invalid:8123/group").Count != 0);
                Assert.IsFalse(app.FindByLabel("Verify and connect").IsEnabled);
                Assert.IsNotNull(app.FindByLabel("Token for example.invalid:8123/group"));
            }
            finally { app.Await(workspace.ShutDownForQuit(), TimeSpan.FromSeconds(30)); }
        }
        finally
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", previous);
            profile.Delete(true);
        }
    }
}
