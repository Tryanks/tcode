using System.Text.Json.Nodes;
using Microsoft.VisualStudio.TestTools.UnitTesting;

namespace Tcode.Host.Tests;

[TestClass]
public sealed class WorktreeTests
{
    private static Task<JsonObject> Provision(TemporaryCheckout repo, string? branch = null) =>
        repo.Host.OnHostAsync(() => repo.Module.CreateWorktreeAsync(repo.Session, branch, CancellationToken.None));

    private static Task<JsonObject> Request(TemporaryCheckout repo, string? name = null, string? path = null, SessionState? actor = null) =>
        repo.Host.OnHostAsync(() => repo.Module.HandleWorktreeAsync(actor ?? repo.Session, path == null
            ? new JsonObject { ["kind"] = "create", ["cwd"] = repo.Session.Cwd, ["name"] = name }
            : new JsonObject { ["kind"] = "remove", ["path"] = path }, CancellationToken.None));

    private static async Task Commit(GitProcess git, string file, string content)
    {
        await File.WriteAllTextAsync(Path.Combine(git.Directory, file), content);
        await git.ReadAsync("add", "--", file);
        await git.ReadAsync("commit", "-m", "Add " + content);
    }

    [TestMethod]
    public async Task DraftStartsOnItsSelectedBaseAndSeedsOnlyMatchingIgnoredFiles()
    {
        await using var repo = new TemporaryCheckout();
        await repo.InitializeAsync();
        await repo.Git("checkout", "-b", "custom");
        await Commit(new(repo.Root, CancellationToken.None), "base.txt", "custom");
        await repo.Git("checkout", "main");
        await repo.Git("branch", "tcode/thread");
        await File.WriteAllTextAsync(repo.FilePath(".gitignore"), "config/\n.env.*\ncache/\n");
        await File.WriteAllTextAsync(repo.FilePath(".worktreeinclude"), ".env.*\nconfig/**/*.json\n!**/skip.json\nnotes.txt\n[bad\n");
        Directory.CreateDirectory(repo.FilePath("config/nested"));
        Directory.CreateDirectory(repo.FilePath("cache"));
        await File.WriteAllTextAsync(repo.FilePath(".env.local"), "test");
        await File.WriteAllTextAsync(repo.FilePath("config/nested/keep.json"), "{}");
        await File.WriteAllTextAsync(repo.FilePath("config/nested/skip.json"), "[]");
        await File.WriteAllTextAsync(repo.FilePath("cache/ignored.json"), "[]");
        await File.WriteAllTextAsync(repo.FilePath("notes.txt"), "untracked");
        if (!OperatingSystem.IsWindows()) File.CreateSymbolicLink(repo.FilePath(".env.link"), repo.FilePath(".env.local"));
        var messages = new List<JsonObject>();
        repo.Host.Topic("runtime_events", (HostCall _) => (JsonObject?)null);
        using var subscription = repo.Host.Subscribe(new(HostPeer.Local, "runtime_events", new(), CancellationToken.None), messages.Add);
        await Assert.ThrowsAsync<ProtocolException>(() => Provision(repo, "missing"));
        Assert.AreEqual(repo.Root, repo.Session.Cwd);
        var created = await Provision(repo, "custom");
        var checkout = created.Required("path");
        Assert.AreEqual("tcode/thread-2", (string?)created["info"]?["branch"]);
        Assert.AreEqual("custom", await File.ReadAllTextAsync(Path.Combine(checkout, "base.txt")));
        Assert.AreEqual("test", await File.ReadAllTextAsync(Path.Combine(checkout, ".env.local")));
        Assert.AreEqual("{}", await File.ReadAllTextAsync(Path.Combine(checkout, "config/nested/keep.json")));
        Assert.IsFalse(Path.Exists(Path.Combine(checkout, "config/nested/skip.json")));
        Assert.IsFalse(Path.Exists(Path.Combine(checkout, ".env.link")));
        Assert.IsFalse(Path.Exists(Path.Combine(checkout, "cache")));
        Assert.IsFalse(Path.Exists(Path.Combine(checkout, "notes.txt")));
        var notice = messages.Single()["content"]!["content"]!["content"]!;
        Assert.AreEqual(2, (int?)notice["copied_files"]);
        Assert.IsTrue(notice["skipped"]!.AsArray().Any(v => (string?)v == "[bad"));
    }

    [TestMethod]
    public async Task NativeCheckoutIsReusedAndOnlyAnUnsharedOwnerCanRemoveIt()
    {
        await using var repo = new TemporaryCheckout();
        await repo.InitializeAsync();
        var checkout = (await Provision(repo)).Required("path");
        var first = await Request(repo, "child #1");
        Assert.AreEqual("ready", (string?)first["kind"], first.ToJsonString());
        var child = first.Required("path");
        Assert.AreEqual(Path.GetDirectoryName(checkout), Path.GetDirectoryName(child));
        var second = await Request(repo, "child #1");
        Assert.IsTrue((bool)second["reused"]!);
        var other = new SessionState("other");
        other.Meta["cwd"] = Path.Combine(child, "nested");
        await repo.Host.OnHostAsync(() => repo.Host.Sessions.Add(other.Id, other));
        Assert.AreEqual("refused", (string?)(await Request(repo, path: child, actor: other))["kind"]);
        Assert.AreEqual("refused", (string?)(await Request(repo, path: child))["kind"]);
        await repo.Host.OnHostAsync(() => repo.Host.Sessions.Remove(other.Id));
        await Commit(new(child, CancellationToken.None), "private.txt", "independent");
        Assert.AreEqual("removed", (string?)(await Request(repo, path: child))["kind"]);
        Assert.AreEqual("independent", await repo.Git("show", "tcode/child--1:private.txt"));
        Assert.IsFalse(Directory.Exists(child));
        await repo.Host.OnHostAsync(() => repo.Module.RemoveWorktreeAsync(repo.Session, CancellationToken.None));
        Assert.IsFalse(Directory.Exists(checkout));
        Assert.IsFalse((await repo.Git("branch", "--list", "tcode/thread")).Contains("tcode/thread", StringComparison.Ordinal));
    }

    [TestMethod]
    public async Task MergeRefusesDirtyTreesFastForwardsMergesDivergenceAndAbortsConflicts()
    {
        await using var repo = new TemporaryCheckout();
        await repo.InitializeAsync();
        var checkout = (await Provision(repo)).Required("path");
        var source = new GitProcess(checkout, CancellationToken.None);
        var target = new GitProcess(repo.Root, CancellationToken.None);
        await File.WriteAllTextAsync(Path.Combine(checkout, "dirty"), "pending");
        Assert.AreEqual("dirty_worktree", (await Assert.ThrowsAsync<ProtocolException>(() => repo.Command("merge_worktree"))).Code);
        File.Delete(Path.Combine(checkout, "dirty"));
        await Commit(source, "source", "source");
        await File.WriteAllTextAsync(repo.FilePath("dirty"), "pending");
        Assert.AreEqual("dirty_destination", (await Assert.ThrowsAsync<ProtocolException>(() => repo.Command("merge_worktree"))).Code);
        File.Delete(repo.FilePath("dirty"));
        await repo.Command("merge_worktree");
        Assert.AreEqual(await source.ResolveAsync("HEAD"), await repo.Git("rev-parse", "HEAD"));
        await Commit(source, "source", "changed");
        await Commit(target, "target", "another");
        await repo.Command("merge_worktree");
        Assert.AreEqual(await source.ResolveAsync("HEAD"), await repo.Git("rev-parse", "HEAD^2"));
        await Commit(source, "file.txt", "left");
        await Commit(target, "file.txt", "right");
        var before = await target.ResolveAsync("HEAD");
        Assert.AreEqual("diverged_conflict", (await Assert.ThrowsAsync<ProtocolException>(() => repo.Command("merge_worktree"))).Code);
        Assert.AreEqual(before, await target.ResolveAsync("HEAD"));
        Assert.AreEqual("", await target.ReadAsync("status", "--porcelain"));
        Assert.IsNull(await target.OptionalAsync("rev-parse", "--verify", "MERGE_HEAD"));
        await repo.Git("checkout", "--detach", "HEAD");
        Assert.AreEqual("destination_detached", (await Assert.ThrowsAsync<ProtocolException>(() => repo.Command("merge_worktree"))).Code);
    }

    [TestMethod]
    public async Task ASubfolderProjectOnlyAcceptsTheCorrespondingPrefixOfAnotherCheckout()
    {
        await using var repo = new TemporaryCheckout();
        await repo.InitializeAsync();
        Directory.CreateDirectory(repo.FilePath("lib"));
        var linked = Path.Combine(repo.Home.FullName, "linked");
        await repo.Git("worktree", "add", "-b", "sample", linked);
        var folder = Directory.CreateDirectory(Path.Combine(linked, "lib", "deeper"));
        var unrelated = Directory.CreateDirectory(Path.Combine(linked, "another"));
        var git = new GitProcess(repo.FilePath("lib"), CancellationToken.None);
        Assert.IsTrue(await GitWorktrees.ContainsDirectoryAsync(git, folder.FullName));
        Assert.IsFalse(await GitWorktrees.ContainsDirectoryAsync(git, unrelated.FullName));
        Assert.IsFalse(await GitWorktrees.ContainsDirectoryAsync(git, linked));
    }

    [TestMethod]
    public async Task ExplicitDeletionOfALegacyOwnedWorktreeRequiresAnActualRegistrationInTheProject()
    {
        await using var repo = new TemporaryCheckout();
        await repo.InitializeAsync();
        var linked = Path.Combine(repo.Home.FullName, "linked");
        await repo.Git("worktree", "add", "-b", "sample", linked);
        repo.Session.Meta["cwd"] = linked;
        repo.Session.Meta["worktree"] = new ManagedWorktree(linked, repo.Root, "main", "sample").Info();
        await repo.Host.OnHostAsync(() => repo.Module.RemoveWorktreeAsync(repo.Session, CancellationToken.None));
        Assert.IsFalse(Directory.Exists(linked));
        Assert.IsTrue((await repo.Git("branch", "--list", "sample")).Contains("sample", StringComparison.Ordinal));
        Directory.CreateDirectory(linked);
        repo.Session.Meta["cwd"] = linked;
        repo.Session.Meta["worktree"] = new ManagedWorktree(linked, repo.Root, "main", "sample").Info();
        await Assert.ThrowsAsync<ProtocolException>(() =>
            repo.Host.OnHostAsync(() => repo.Module.RemoveWorktreeAsync(repo.Session, CancellationToken.None)));
        Assert.IsTrue(Directory.Exists(linked));
        Assert.IsTrue(Directory.Exists(repo.Root));
    }

    [TestMethod]
    public async Task StaleRegistrationsRecoverAndMovedRootsAreRepaired()
    {
        await using var repo = new TemporaryCheckout();
        await repo.InitializeAsync();
        var path = (await Request(repo, "stale")).Required("path");
        Directory.Delete(path, recursive: true);
        var retry = await Request(repo, "stale");
        Assert.AreEqual("ready", (string?)retry["kind"], retry.ToJsonString());
        Assert.AreEqual(path, (string?)retry["path"]);
        var moved = Path.Combine(repo.Home.FullName, "moved");
        Directory.Move(repo.Root, moved);
        await repo.Module.RepairWorktreesAsync(moved, [path], CancellationToken.None);
        Assert.AreEqual("tcode/stale", await new GitProcess(path, CancellationToken.None).CurrentBranchAsync());
    }

    [TestMethod]
    public async Task StartupSweepPreservesRecentRetainedSharedAndDirtyCheckoutsInBothLayouts()
    {
        await using var repo = new TemporaryCheckout();
        await repo.InitializeAsync();
        async Task<string> Make(string relative, bool recent = false)
        {
            var path = Path.Combine(repo.Data, "worktrees", relative);
            await repo.Git("worktree", "add", "-b", "tcode/" + Path.GetFileName(relative), path);
            if (!recent) Directory.SetLastWriteTimeUtc(path, DateTime.UtcNow.AddDays(-1));
            return path;
        }
        var retained = await Make("our/retained");
        var inUse = await Make("our/thread");
        var recent = await Make("new", recent: true);
        var dirty = await Make("dirty");
        await File.WriteAllTextAsync(Path.Combine(dirty, "file.txt"), "edits");
        var old = await Make("orphan");
        var nested = await Make("our/unused");
        var unrelated = Directory.CreateDirectory(Path.Combine(repo.Data, "worktrees", "other"));
        repo.Host.Extras["kept_worktrees"] = new JsonArray(retained);
        await repo.Host.OnHostAsync(() => repo.Module.CleanupOrphansAsync(CancellationToken.None));
        foreach (var path in new[] { retained, inUse, recent, dirty, unrelated.FullName }) Assert.IsTrue(Directory.Exists(path), path);
        Assert.IsFalse(Directory.Exists(old));
        Assert.IsFalse(Directory.Exists(nested));
    }
}
