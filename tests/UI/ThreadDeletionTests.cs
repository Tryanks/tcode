using System.Diagnostics;
using System.Text.Json;
using Fuju;
using Fuju.Accessibility;
using Fuju.Testing;

namespace Tcode.Tests;

[TestClass]
[DoNotParallelize]
public sealed class ThreadDeletionTests
{
    [TestMethod]
    [DataRow(false)]
    [DataRow(true)]
    public void DeleteAnOwnedWorktreeOnlyWhenRequested(bool remove)
    {
        var profile = Directory.CreateTempSubdirectory("tcode-delete-thread-");
        string? previous = Environment.GetEnvironmentVariable("TCODE_DATA_DIR");
        try
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", profile.FullName);
            string root = profile.CreateSubdirectory("project").FullName;
            string linked = Path.Combine(profile.FullName, "linked");
            string Git(params string[] arguments)
            {
                var info = new ProcessStartInfo("git") { WorkingDirectory = root, RedirectStandardOutput = true, RedirectStandardError = true };
                foreach (string arg in arguments) info.ArgumentList.Add(arg);
                using var git = Process.Start(info)!;
                string output = git.StandardOutput.ReadToEnd();
                var error = git.StandardError.ReadToEnd();
                git.WaitForExit();
                Assert.AreEqual(0, git.ExitCode, error);
                return output;
            }

            Git("init", "--quiet", "--initial-branch=main");
            Git("-c", "user.name=Fixture", "-c", "user.email=fixture@example.invalid", "commit", "--allow-empty", "--quiet", "-m", "Notebook");
            Git("worktree", "add", "--quiet", "-b", "sample", linked);
            // Git resolves macOS /var -> /private/var, even when the profile keeps its logical path.
            var registered = Path.GetFullPath(Git("-C", linked, "rev-parse", "--show-toplevel").TrimEnd());
            bool IsRegistered() => Git("worktree", "list", "--porcelain", "-z").Split('\0')
                .Any(line => line.StartsWith("worktree ", StringComparison.Ordinal) && Path.GetFullPath(line[9..]) == registered);
            Assert.IsTrue(IsRegistered());
            File.WriteAllText(Path.Combine(profile.FullName, "sessions.json"), JsonSerializer.Serialize(new {
                projects = new[] { new { id = "project", name = "Notes", root, created_at = 1 } },
                sessions = new[] { new { id = "thread", title = "Temporary notebook", provider = "codex", project_id = "project",
                    cwd = linked, created_at = 2, updated_at = 3, worktree = new { root_project_path = root, @base = "main", branch = "sample" } } }
            }));

            using var app = UITest.Mount(() => new Workspace("", () => { }), new Size(1200, 1000));
            var workspace = app.Find<Workspace>();
            try
            {
                void WaitFor(Func<bool> ready) => app.RunUntil(ready, TimeSpan.FromSeconds(25));
                bool HasThread() => app.TryFind(n => n.TestIdentifier == "thread-thread" && n.IsMounted) != null;
                bool Dialog(string title) => app.FindAllAccessible(SemanticRole.Dialog).Any(dialog => dialog.Name == title);
                void Open()
                {
                    app.RightClick(app.FindByLabel("Thread Temporary notebook"));
                    WaitFor(() => app.TryFind(n => n is TextNode { Content: "Delete" } && n.IsMounted && n.BoundsInWindow.Width > 0) != null);
                    app.Click(app.FindByText("Delete"));
                    WaitFor(() => Dialog("Delete thread \"Temporary notebook\"?"));
                }

                WaitFor(() => workspace.Online && HasThread());
                Open();
                app.Click(app.FindByText("Cancel"));
                WaitFor(() => !Dialog("Delete thread \"Temporary notebook\"?"));
                Assert.IsTrue(HasThread());
                Assert.IsTrue(Directory.Exists(linked));

                Open();
                app.Click(app.FindByText("Delete"));
                WaitFor(() => Dialog("Remove worktree?"));
                Assert.IsEmpty(app.FindAllContainingText("Cancel").Where(node => node.Content == "Cancel" && node.IsVisible));
                app.Click(app.FindByText(remove ? "Remove worktree" : "Keep worktree"));
                WaitFor(() => !HasThread());
                if (remove) WaitFor(() => !Directory.Exists(linked));
                Assert.AreEqual(!remove, Directory.Exists(linked));
                Assert.AreEqual(!remove, IsRegistered());
                Assert.IsTrue(Directory.Exists(root));
            }
            finally { app.Await(workspace.ShutDownForQuit(), TimeSpan.FromSeconds(30)); }
        }
        finally
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", previous);
            ProfileReadback.RemoveCheckout(profile);
        }
    }
}
