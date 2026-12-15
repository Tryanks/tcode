using System.Diagnostics;
using System.Text.Json.Nodes;
using Fuju;

namespace Tcode.Tests;

[TestClass]
[DoNotParallelize]
public sealed class GitControlTests
{
    [TestMethod]
    public void QuickActionAndMenuFollowTheCheckoutAndTheRemoteGrant()
    {
        var status = new JsonObject();
        GitControls Actions(bool remote = true, bool busy = false) => GitControls.For(status, busy, remote);
        void Primary(string action, string? hint = null) => Assert.AreEqual(new GitChoice(action, hint), Actions().Primary);
        Primary("InitializeGit");
        Assert.AreEqual("in_progress", Actions(busy: true).Primary.Hint);
        status["is_repo"] = true;
        status["branch"] = "main";
        status["has_origin_remote"] = true;
        Primary("Commit", "no_commits");
        status["has_working_tree_changes"] = true;
        Primary("Commit");
        status["has_commits"] = true;
        status["has_working_tree_changes"] = false;
        Primary("PublishBranch");
        Assert.AreEqual(new GitChoice("Commit", "no_changes"), Actions(remote: false).Primary);
        Assert.AreEqual("no_upstream", Actions().Menu.Single(item => item.Action == "Push").Hint);
        status["has_origin_remote"] = false;
        Primary("Commit", "no_remote");
        status["has_origin_remote"] = true;
        status["has_upstream"] = true;
        Primary("Commit", "up_to_date");
        status["ahead"] = 1;
        Primary("Push");
        status["behind"] = 2;
        Primary("Pull", "diverged");
        Assert.IsTrue(Actions().Menu.Where(item => item.Action != "Commit").All(item => item.Hint == "diverged"));
        status["ahead"] = 0;
        Primary("Pull");
        Assert.AreEqual("behind", Actions().Menu.Single(item => item.Action == "Push").Hint);
        status["has_working_tree_changes"] = true;
        Primary("CommitPush");
        var local = Actions(remote: false);
        Assert.AreEqual(new GitChoice("Commit"), local.Primary);
        Assert.AreEqual(local.Primary, local.Menu.Single());
        status["detached"] = true;
        Primary("Commit", "detached");
    }

    [TestMethod]
    public void BranchUsesTheEditedSubjectAndTrimsSeparatorsAtTheLengthBoundary()
    {
        Assert.AreEqual("tcode/feat-add-toast-system", Workspace.CommitBranchName("feat: add toast system!\n\nDetails."));
        Assert.AreEqual("tcode/update", Workspace.CommitBranchName(" 🙂  / ?"));
        Assert.AreEqual("tcode/its/a_fix", Workspace.CommitBranchName(" \u0060It's\u0060//a_fix"));
        var prefix = new string('a', 47);
        Assert.AreEqual("tcode/" + prefix, Workspace.CommitBranchName(prefix + "-more"));
    }

    internal static string Git(string root, params string[] arguments)
    {
        var info = new ProcessStartInfo("git")
        {
            WorkingDirectory = root, RedirectStandardOutput = true, RedirectStandardError = true
        };
        foreach (string argument in arguments) info.ArgumentList.Add(argument);
        using var git = Process.Start(info)!;
        string output = git.StandardOutput.ReadToEnd();
        string error = git.StandardError.ReadToEnd();
        git.WaitForExit();
        Assert.AreEqual(0, git.ExitCode, error);
        return output.TrimEnd();
    }

    private static void Setup(string root, JsonObject settings)
    {
        settings["providers"] = new JsonObject
        {
            ["claude"] = new JsonObject { ["enabled"] = false, ["binary_path"] = Path.Join(root, "absent-claude") }
        };
        Git(root, "init", "--quiet", "--initial-branch=main");
        Git(root, "config", "user.name", "Fixture");
        Git(root, "config", "user.email", "fixture@example.invalid");
        Git(root, "config", "commit.gpgsign", "false");
        Git(root, "commit", "--allow-empty", "--quiet", "-m", "Start");
        Git(root, "update-ref", "refs/remotes/origin/main", "main");
        Git(root, "symbolic-ref", "refs/remotes/origin/HEAD", "refs/remotes/origin/main");
        File.WriteAllText(Path.Join(root, "chosen.txt"), "chosen\n");
        File.WriteAllText(Path.Join(root, "other.txt"), "other\n");
    }

    [TestMethod]
    [DataRow(false)]
    [DataRow(true)]
    public void FailedPushCanBeRetriedFromTheNotificationOnlyOnTheOriginalHead(bool changeHead)
    {
        using var fixture = new TimelineFixture(Setup, ("thread",
            ["""{"type":"turn_started","turn_id":"one"}""", """{"type":"turn_completed","turn_id":"one","status":"completed"}"""]));
        var root = fixture.Root;
        var app = fixture.App;
        var remote = Path.Combine(Path.GetDirectoryName(root)!, "unavailable.git");
        Git(root, "remote", "add", "origin", remote);
        bool Has(string text) => app.FindAll<TextNode>().Any(t => t.Content == text);
        var result = app.Await(fixture.Shell.SendCommand("run_git_action", new()
        {
            ["session_id"] = "thread", ["action"] = "CommitPush", ["message"] = "Offline",
            ["included"] = new JsonArray("chosen.txt")
        }));
        Assert.IsNull(result);
        app.RunUntil(() => Has("Git action failed") && Has("Retry"));
        Assert.IsFalse(Has("Committing and pushing…"));
        var committed = Git(root, "rev-parse", "HEAD");
        Assert.AreEqual("Offline", Git(root, "log", "-1", "--format=%s"));
        Git(root, "init", "--bare", remote);
        if (changeHead) Git(root, "commit", "--allow-empty", "-m", "Another change");
        fixture.ClickText("Retry");
        if (changeHead)
        {
            app.RunUntil(() => Has("Git action failed") && !Has("Retry"));
            Assert.AreEqual("", Git(root, "ls-remote", "--heads", "origin"));
        }
        else
        {
            app.RunUntil(() => Has("Branch published"));
            Assert.IsFalse(Has("Git action failed"));
            Assert.AreEqual(committed, Git(root, "rev-parse", "@{upstream}"));
            Assert.AreEqual("2", Git(root, "rev-list", "--count", "HEAD"));
        }
        Assert.AreEqual("?? other.txt", Git(root, "status", "--porcelain"));
    }

    [TestMethod]
    public void FailedRegenerationLeavesAnEditableCommitWithOnlyCheckedFilesOnANewBranch()
    {
        using var fixture = new TimelineFixture(Setup, ("thread",
            ["""{"type":"turn_started","turn_id":"one"}""", """{"type":"turn_completed","turn_id":"one","status":"completed"}"""]));
        var app = fixture.App;
        bool Has(string id) => app.TryFind(n => n.TestIdentifier == id) != null;
        app.RunUntil(() => Has("git-quick-action"), TimeSpan.FromSeconds(15));
        app.Click("git-quick-action");
        app.RunUntil(() => Has("git-generation-error"));
        app.Click("git-include-other.txt");
        app.Click("git-include-chosen.txt");
        Assert.IsFalse(app.Find(n => n.TestIdentifier == "git-regenerate").IsEffectivelyEnabled);
        Assert.IsFalse(app.Find(n => n.TestIdentifier == "git-confirm-commit").IsEffectivelyEnabled);
        app.Click("git-include-chosen.txt");
        app.Click("git-regenerate");
        app.RunUntil(() => Has("git-generation-error"));
        app.Click("git-create-feature-branch");
        app.Click("git-commit-message");
        app.Commit("Pick one file");
        app.RunUntil(() => app.FindAll<TextNode>().Any(t => t.Content == "Commit on tcode/pick-one-file"));
        string before = Git(fixture.Root, "rev-parse", "HEAD");
        string branch = Path.Join(fixture.Root, ".git", "refs", "heads", "tcode", "pick-one-file");
        app.Click("git-confirm-commit");
        app.RunUntil(() => !Has("git-generation-error") && !Has("git-confirm-commit"));
        try { app.RunUntil(() => File.Exists(branch) && File.ReadAllText(branch).Trim() != before, TimeSpan.FromSeconds(25)); }
        catch (Fuju.Testing.UITestException error)
        {
            Assert.Fail($"{error.Message} {fixture.Shell.Error} {fixture.Shell.CommitSummary} {Git(fixture.Root, "status", "--short", "--branch")} " +
                string.Join("|", app.FindAll<TextNode>().Select(t => t.Content)));
        }
        Assert.AreEqual("Pick one file", Git(fixture.Root, "log", "-1", "--format=%s"));
        Assert.AreEqual("tcode/pick-one-file", Git(fixture.Root, "branch", "--show-current"));
        Assert.AreEqual("chosen.txt", Git(fixture.Root, "ls-tree", "--name-only", "HEAD"));
        Assert.AreEqual("?? other.txt", Git(fixture.Root, "status", "--porcelain"));
    }
}
