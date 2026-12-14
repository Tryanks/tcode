using System.Text.Json.Nodes;
using Microsoft.VisualStudio.TestTools.UnitTesting;

namespace Tcode.Host.Tests;

[TestClass]
public sealed class WorkspaceStatusTests
{
    [TestMethod]
    public async Task APlainWorkspaceReportsUnreadableSubdirectoriesAndBoundsEntries()
    {
        await using var repo = new TemporaryCheckout();
        async Task<JsonObject> List()
        {
            var result = await repo.Host.InvokeAsync(HostPeer.Local, "query", "list_active_workspace",
                new() { ["session_id"] = repo.Session.Id });
            return result["content"]!.AsObject();
        }

        if (!OperatingSystem.IsWindows())
        {
            var restricted = Directory.CreateDirectory(repo.FilePath("restricted"));
            File.SetUnixFileMode(restricted.FullName, UnixFileMode.None);
            try
            {
                var listing = await List();
                Assert.IsFalse((bool)listing["truncated"]!);
                try { _ = restricted.GetFileSystemInfos(); }
                catch (UnauthorizedAccessException)
                {
                    Assert.Contains("restricted", listing["unreadable"]!.AsArray().Single()!.ToString());
                }
            }
            finally
            {
                File.SetUnixFileMode(restricted.FullName, UnixFileMode.UserRead | UnixFileMode.UserWrite | UnixFileMode.UserExecute);
            }
        }
        for (var i = 0; i <= 8000; ++i) File.Create(repo.FilePath($"{i}.txt")).Dispose();
        var capped = await List();
        Assert.AreEqual(8000, capped["entries"]!.AsArray().Count);
        Assert.IsTrue((bool)capped["truncated"]!);
    }

    [TestMethod]
    public async Task StatusSeparatesNoRepoUnbornDetachedAndDamagedIndex()
    {
        await using var repo = new TemporaryCheckout();
        Assert.IsFalse((bool)(await repo.Status())["is_repo"]!);
        await repo.Command("run_git_action", new() { ["action"] = "InitializeGit" });
        var empty = await repo.Status();
        Assert.IsTrue((bool)empty["is_repo"]!);
        Assert.IsFalse((bool)empty["has_commits"]!);
        await repo.Git("config", "user.name", "Tcode Tests");
        await repo.Git("config", "user.email", "tests@example.invalid");
        await repo.Git("config", "commit.gpgsign", "false");
        await File.WriteAllTextAsync(repo.FilePath("file.txt"), "a\n");
        await repo.Command("run_git_action", new() { ["action"] = "Commit", ["message"] = "First" });
        Assert.IsTrue((bool)(await repo.Status())["has_commits"]!);
        await repo.Git("checkout", "--detach");
        var detached = await repo.Status();
        Assert.IsTrue((bool)detached["detached"]!);
        Assert.IsNull(detached["branch"]);
        await File.WriteAllTextAsync(repo.FilePath(".git/index"), "bad index");
        var response = await repo.Host.InvokeAsync(HostPeer.Local, "subscribe", "git_status", new() { ["session_id"] = repo.Session.Id });
        Assert.IsNull(response["content"]!["status"]);
        Assert.Contains("index", (string)response["content"]!["error"]!);
    }

    [TestMethod]
    public async Task PublishesPushesFastForwardsAndRefusesAnUnrelatedLocalCommit()
    {
        await using var repo = new TemporaryCheckout();
        await repo.InitializeAsync();
        var origin = Path.Combine(repo.Home.FullName, "remote.git");
        await repo.Git("init", "--bare", "--initial-branch=main", origin);
        await repo.Git("remote", "add", "origin", origin);
        Task<JsonObject> Run(string action) => repo.Command("run_git_action", new() { ["action"] = action });
        await Run("PublishBranch");
        await repo.Git("remote", "set-head", "origin", "main");
        var published = await repo.Status();
        Assert.IsTrue((bool)published["is_default_branch"]!);
        Assert.IsTrue((bool)published["has_upstream"]!);
        Assert.AreEqual(0, (int)published["ahead"]!);
        var second = Path.Combine(repo.Home.FullName, "second");
        await repo.Git("clone", "--quiet", origin, second);
        var other = new GitProcess(second, CancellationToken.None);
        await other.ReadAsync("config", "user.name", "Other test");
        await other.ReadAsync("config", "user.email", "other@example.invalid");
        await other.ReadAsync("config", "commit.gpgsign", "false");
        async Task UpdateOther(string change)
        {
            await File.WriteAllTextAsync(Path.Combine(second, "other.txt"), change);
            await other.ReadAsync("add", "other.txt");
            await other.ReadAsync("commit", "-m", change);
            await other.ReadAsync("push");
            await repo.Git("fetch", "origin");
        }
        async Task Local(string change)
        {
            await File.WriteAllTextAsync(repo.FilePath("file.txt"), change);
            await repo.Command("run_git_action", new() { ["action"] = "Commit", ["message"] = change });
        }

        await UpdateOther("from remote");
        Assert.AreEqual(1, (int)(await repo.Status())["behind"]!);
        await Run("Pull");
        Assert.AreEqual("from remote", await File.ReadAllTextAsync(repo.FilePath("other.txt")));
        await Local("local commit");
        Assert.AreEqual(1, (int)(await repo.Status())["ahead"]!);
        await Run("Push");
        await other.ReadAsync("pull", "--ff-only");
        Assert.AreEqual("local commit", await File.ReadAllTextAsync(Path.Combine(second, "file.txt")));
        await Local("local fork");
        await UpdateOther("remote fork");
        var divergent = await repo.Status();
        Assert.AreEqual(1, (int)divergent["behind"]!);
        Assert.AreEqual(1, (int)divergent["ahead"]!);
        var tip = await repo.Git("rev-parse", "HEAD");
        await Assert.ThrowsAsync<ProtocolException>(() => Run("Pull"));
        Assert.AreEqual(tip, await repo.Git("rev-parse", "HEAD"));
        Assert.AreEqual("", await repo.Git("status", "--porcelain"));
    }
}
