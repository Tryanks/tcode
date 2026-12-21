using System.Text.Json.Nodes;
using Microsoft.VisualStudio.TestTools.UnitTesting;

namespace Tcode.Host.Tests;

[TestClass]
public sealed class GitSelectionTests
{
    [TestMethod]
    public async Task BoundedPromptsContainOnlySelectedTextAndLeaveTheIndexAlone()
    {
        await using var repo = new TemporaryCheckout();
        await repo.InitializeAsync();
        await File.WriteAllTextAsync(repo.FilePath("file.txt"), "EXCLUDED\n");
        await repo.Git("add", "file.txt");
        await File.WriteAllTextAsync(repo.FilePath("include.txt"), "INCLUDED\n" + new string('测', 4000));
        var before = await repo.Git("write-tree");
        var git = new GitProcess(repo.Root, CancellationToken.None);
        var changes = await GitStatus.ReadAsync(git, new ForgeHosts(new()));
        using var selection = new GitSelection(git, changes.Select(["include.txt"]));
        await selection.PrepareAsync();
        var prompt = await selection.PromptAsync();
        Assert.Contains("INCLUDED", prompt);
        Assert.DoesNotContain("EXCLUDED", prompt);
        Assert.Contains("patch truncated", prompt);
        Assert.DoesNotContain("\uFFFD", prompt);
        Assert.AreEqual(before, await repo.Git("write-tree"));
        Assert.AreEqual("EXCLUDED", await repo.Git("show", ":file.txt"));
    }

    [TestMethod]
    public async Task FullCommitRespectsExplicitlyStagedFilesAndRefusesUnresolvedConflicts()
    {
        await using var repo = new TemporaryCheckout();
        await repo.InitializeAsync();
        await File.WriteAllTextAsync(repo.FilePath(".gitignore"), "*.dat\n");
        await File.WriteAllTextAsync(repo.FilePath("chosen.dat"), "Chosen");
        await File.WriteAllTextAsync(repo.FilePath("other.dat"), "Other");
        await repo.Git("add", "--force", "chosen.dat");
        await repo.Command("run_git_action", new() { ["action"] = "Commit", ["message"] = "Include explicitly staged data" });
        Assert.AreEqual("Chosen", await repo.Git("show", "HEAD:chosen.dat"));
        Assert.AreEqual("", await repo.Git("ls-files", "other.dat"));

        await repo.Git("checkout", "-b", "topic");
        await File.WriteAllTextAsync(repo.FilePath("file.txt"), "Topic\n");
        await repo.Git("commit", "-am", "Topic edit");
        await repo.Git("checkout", "main");
        await File.WriteAllTextAsync(repo.FilePath("file.txt"), "Main\n");
        await repo.Git("commit", "-am", "Main edit");
        await Assert.ThrowsAsync<ProtocolException>(() => repo.Git("merge", "topic"));
        var before = await repo.Git("ls-files", "--unmerged");
        var conflict = await Assert.ThrowsAsync<ProtocolException>(() =>
            repo.Command("run_git_action", new() { ["action"] = "Commit", ["message"] = "Do not resolve" }));
        Assert.AreEqual("git_conflicts", conflict.Code);
        Assert.AreEqual(before, await repo.Git("ls-files", "--unmerged"));
        Assert.AreEqual("Main edit", await repo.Git("log", "-1", "--format=%s"));
    }

    [TestMethod]
    public async Task AConcurrentWriteIsRefusedBeforeResolvingTheCheckout()
    {
        await using var repo = new TemporaryCheckout();
        await repo.InitializeAsync();
        await File.WriteAllTextAsync(repo.FilePath("file.txt"), "changed");
        HostCall Commit(string text) => new(HostPeer.Local, "run_git_action", new()
        {
            ["session_id"] = repo.Session.Id, ["action"] = "Commit", ["message"] = text
        }, CancellationToken.None);
        await repo.Host.OnHostAsync(async () =>
        {
            var first = repo.Host.Git!.RunControlGitAsync(Commit("Only once"));
            var duplicate = await Assert.ThrowsAsync<ProtocolException>(() => repo.Host.Git.RunControlGitAsync(Commit("Twice")));
            Assert.AreEqual("git_busy", duplicate.Code);
            await first;
        });
        Assert.AreEqual("Only once", await repo.Git("log", "-1", "--format=%s"));
        Assert.AreEqual("2", await repo.Git("rev-list", "--count", "HEAD"));
    }

    [TestMethod]
    public async Task AnOfflineCommitCannotPublishAChangedTipOnRetry()
    {
        await using var repo = new TemporaryCheckout();
        await repo.InitializeAsync();
        var destination = Path.Combine(repo.Home.FullName, "remote.git");
        await repo.Git("remote", "add", "origin", destination);
        await File.WriteAllTextAsync(repo.FilePath("file.txt"), "offline");
        await Assert.ThrowsAsync<ProtocolException>(() =>
            repo.Command("run_git_action", new() { ["action"] = "CommitPush", ["message"] = "Written once" }));
        await repo.Git("init", "--bare", destination);
        await repo.Git("commit", "--allow-empty", "-m", "External commit");
        var command = new JsonObject { ["action"] = "PublishBranch", ["feature_branch"] = "main" };
        var changed = await Assert.ThrowsAsync<ProtocolException>(() => repo.Command("run_git_action", command));
        Assert.AreEqual("git_retry_changed", changed.Code);
        Assert.AreEqual("", await repo.Git("ls-remote", "--heads", "origin"));
    }
}
