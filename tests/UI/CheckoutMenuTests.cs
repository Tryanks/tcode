using System.Diagnostics;
using System.Text.Json;
using Fuju;
using Fuju.Accessibility;
using Fuju.Testing;

namespace Tcode.Tests;

[TestClass]
[DoNotParallelize]
public sealed class CheckoutMenuTests
{
    [TestMethod]
    public void BranchesOpenAgainstTheFooterAndChooseTheRealCheckout()
    {
        var profile = Directory.CreateTempSubdirectory("tcode-checkout-menu-");
        string? previous = Environment.GetEnvironmentVariable("TCODE_DATA_DIR");
        try
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", profile.FullName);
            string root = profile.CreateSubdirectory("notes").FullName;
            string Git(params string[] arguments)
            {
                var info = new ProcessStartInfo("git") { WorkingDirectory = root, RedirectStandardOutput = true, RedirectStandardError = true };
                foreach (var argument in arguments) info.ArgumentList.Add(argument);
                using var process = Process.Start(info)!;
                var output = process.StandardOutput.ReadToEnd();
                var errors = process.StandardError.ReadToEnd();
                process.WaitForExit();
                Assert.AreEqual(0, process.ExitCode, errors);
                return output.Trim();
            }
            Git("init", "--quiet", "--initial-branch=main");
            Git("-c", "user.name=Fixture", "-c", "user.email=fixture@example.invalid", "commit", "--allow-empty", "--quiet", "-m", "Notebook");
            Git("branch", "notes");
            File.WriteAllText(Path.Combine(profile.FullName, "sessions.json"), JsonSerializer.Serialize(new {
                projects = new[] { new { id = "p", name = "Notes", root, created_at = 1 } },
                sessions = new[] { new { id = "branchtest", title = "Read notes", provider = "codex", project_id = "p", cwd = root, created_at = 2, updated_at = 3 } }
            }));
            using var app = UITest.Mount(() => new Workspace("", () => { }), new Size(1200, 800));
            var workspace = app.Find<Workspace>();
            try
            {
                workspace.RequestThread("branchtest", null);
                void Open()
                {
                    app.RunUntil(() => app.TryFind(n => n.TestIdentifier == "checkout-branch" && n.IsMounted && n.BoundsInWindow.Width > 0) != null, TimeSpan.FromSeconds(25));
                    var trigger = app.FindByTestId("checkout-branch").BoundsInWindow;
                    app.Window.Click(new Point(trigger.X + trigger.Width / 2, trigger.Y + trigger.Height / 2));
                    app.RunUntil(() => app.FindAllAccessible(SemanticRole.MenuItem).Any(n => n.Name == "notes"), TimeSpan.FromSeconds(15));
                    var panel = app.FindByTestId("checkout-branches-menu").BoundsInWindow;
                    Assert.AreEqual(trigger.Right, panel.Right, 1);
                    Assert.IsTrue(panel.Bottom <= trigger.Y && trigger.Y - panel.Bottom <= 4);
                    Assert.AreEqual(230, panel.Width, 1);
                    Assert.AreEqual(true, app.FindAccessible(SemanticRole.MenuItem, "main").Selected);
                }
                Open();
                app.Press(Key.Escape);
                app.Expect("checkout-branches-menu").IsAbsent();
                Assert.AreEqual("main", Git("branch", "--show-current"));
                // Sidebar grouping is a device preference. Create an actual project draft
                // with the same command used by the UI, then exercise the checkout controls.
                var draft = app.Await(workspace.SendCommand("start_draft", new() { ["project_id"] = "p", ["cwd"] = root }));
                Assert.AreEqual("session_id", (string?)draft?["type"]);
                string? draftId = (string?)draft?["content"];
                Assert.IsFalse(string.IsNullOrWhiteSpace(draftId));
                workspace.RequestThread(draftId!, null);
                app.RunUntil(() => app.TryFind(n => n.TestIdentifier == "checkout-location" && n.IsMounted && n.BoundsInWindow.Width > 0) != null,
                    TimeSpan.FromSeconds(20));
                void Choose(string trigger, string option, string selected)
                {
                    app.Click(trigger);
                    app.RunUntil(() => app.FindAllAccessible(SemanticRole.MenuItem).Any(n => n.Name == option &&
                        n.Bounds.Width > 0 && n.Bounds.Height > 0), TimeSpan.FromSeconds(15));
                    Assert.AreEqual(true, app.FindAccessible(SemanticRole.MenuItem, selected).Selected);
                    var bounds = app.FindAccessible(SemanticRole.MenuItem, option).Bounds;
                    app.Window.Click(new Point(bounds.X + bounds.Width / 2, bounds.Y + bounds.Height / 2));
                }
                app.RunUntil(() => app.FindAllAccessible(SemanticRole.Button).Any(n => n.Name == "Branch main"), TimeSpan.FromSeconds(15));
                Choose("checkout-location", "New worktree", "Project checkout");
                app.RunUntil(() => app.FindAllAccessible(SemanticRole.Button).Any(n => n.Name == "Base branch main"), TimeSpan.FromSeconds(15));
                Choose("checkout-branch", "notes", "main");
                app.RunUntil(() => app.FindAllAccessible(SemanticRole.Button).Any(n => n.Name == "Base branch notes"), TimeSpan.FromSeconds(15));
                Assert.AreEqual("main", Git("branch", "--show-current"));
                Choose("checkout-location", "Project checkout", "New worktree");
                app.RunUntil(() => app.FindAllAccessible(SemanticRole.Button).Any(n => n.Name == "Branch main"), TimeSpan.FromSeconds(15));

                workspace.RequestThread("branchtest", null);
                app.RunUntil(() => app.TryFind(n => n.TestIdentifier == "checkout-location") == null, TimeSpan.FromSeconds(15));
                Open();
                var item = app.FindAccessible(SemanticRole.MenuItem, "notes").Bounds;
                app.Window.Click(new Point(item.X + item.Width / 2, item.Y + item.Height / 2));
                app.RunUntil(() => app.FindAllAccessible(SemanticRole.Button).Any(n => n.Name == "Branch notes"), TimeSpan.FromSeconds(15));
                app.Expect("checkout-branches-menu").IsAbsent();
                Assert.AreEqual("notes", Git("branch", "--show-current"));
            }
            finally { app.Await(workspace.ShutDownForQuit()); }
        }
        finally
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", previous);
            ProfileReadback.RemoveCheckout(profile);
        }
    }
}
