using System.Text.Json.Nodes;
using Microsoft.VisualStudio.TestTools.UnitTesting;

namespace Tcode.Host.Tests;

[TestClass]
public sealed class GitActionsTests
{
    [TestMethod]
    public async Task ControlReturnsTheTranscriptAndHonorsTheSameAccessDecisions()
    {
        await using var repo = new TemporaryCheckout();
        await repo.InitializeAsync();
        var args = new JsonObject { ["session_id"] = repo.Session.Id, ["action"] = "Commit", ["message"] = "From Control" };
        Task<JsonNode?> Run(HostPeer peer) => repo.Host.OnHostAsync(() =>
            repo.Host.Git!.RunControlGitAsync(new HostCall(peer, "run_git_action", args, CancellationToken.None)));
        await File.WriteAllTextAsync(repo.FilePath("file.txt"), "modified");
        var refusal = await Assert.ThrowsAsync<ProtocolException>(() => Run(new HostPeer("remote", ViewOnly: true)));
        Assert.AreEqual("view_only", refusal.Code);
        Assert.AreEqual("Initial commit", await repo.Git("log", "-1", "--format=%s"));
        var transcript = (string?)await Run(HostPeer.Local);
        Assert.Contains("From Control", transcript!);
        Assert.AreEqual("From Control", await repo.Git("log", "-1", "--format=%s"));
    }

    [TestMethod]
    public async Task DeselectionCannotStageEverythingAndPartialCommitPreservesUnrelatedIndexEntries()
    {
        await using var repo = new TemporaryCheckout();
        await repo.InitializeAsync();
        var sub = Directory.CreateDirectory(repo.FilePath("sub"));
        repo.Session.Meta["cwd"] = sub.FullName;
        await File.WriteAllTextAsync(repo.FilePath("file.txt"), "staged\n");
        await repo.Git("add", "file.txt");
        await File.WriteAllTextAsync(repo.FilePath("file.txt"), "unstaged\n");
        const string chosen = "sub/新 [1].txt";
        await File.WriteAllTextAsync(repo.FilePath(chosen), "first\n");
        await File.WriteAllTextAsync(repo.FilePath("sub/新 1.txt"), "second\n");
        var status = await repo.Status();
        Assert.IsTrue(status["changed_files"]!.AsArray().Any(item => (string?)item!["path"] == chosen));
        var before = await repo.Git("write-tree");
        var args = new JsonObject
        {
            ["action"] = "Commit", ["message"] = "Add a file", ["feature_branch"] = "tcode/files", ["included"] = new JsonArray()
        };
        var empty = await Assert.ThrowsAsync<ProtocolException>(() => repo.Command("run_git_action", args));
        Assert.AreEqual("no_files", empty.Code);
        var generate = await Assert.ThrowsAsync<ProtocolException>(() =>
            repo.Host.InvokeAsync(HostPeer.Local, "query", "generate_commit_message", args));
        Assert.AreEqual("no_files", generate.Code);
        Assert.AreEqual("main", await repo.Git("branch", "--show-current"));
        Assert.AreEqual(before, await repo.Git("write-tree"));
        args["included"] = new JsonArray(chosen);
        await repo.Command("run_git_action", args);
        Assert.AreEqual("tcode/files", await repo.Git("branch", "--show-current"));
        Assert.AreEqual(chosen, await repo.Git("-c", "core.quotepath=false", "diff-tree", "--no-commit-id", "--name-only", "-r", "HEAD"));
        Assert.AreEqual("initial", await repo.Git("show", "HEAD:file.txt"));
        Assert.AreEqual("staged", await repo.Git("show", ":file.txt"));
        Assert.AreEqual("unstaged\n", await File.ReadAllTextAsync(repo.FilePath("file.txt")));
    }

    [TestMethod]
    public async Task DiffUsesRepositoryMetadataForBinaryAndRenamedFilesAndSeparateTextsForEachRevision()
    {
        await using var repo = new TemporaryCheckout();
        await repo.InitializeAsync();
        await repo.Git("config", "diff.external", "tcode-test-unavailable-driver");
        await repo.Git("config", "diff.noprefix", "true");
        await repo.Git("checkout", "-b", "feature");
        await repo.Git("mv", "file.txt", "源 file.txt");
        await File.WriteAllBytesAsync(repo.FilePath("binary.dat"), [0, 1, 2, 3]);
        await File.WriteAllTextAsync(repo.FilePath("added.txt"), "added\n");
        await repo.Git("add", "--", "binary.dat");
        var diff = await repo.Diff();
        var paths = Changes(diff);
        Assert.AreEqual("rename", (string?)paths["源 file.txt"].Change["kind"]);
        Assert.AreEqual("initial\n", (string?)paths["源 file.txt"].Texts["old"]);
        Assert.AreEqual("initial\n", (string?)paths["源 file.txt"].Texts["new"]);
        Assert.AreEqual("create", (string?)paths["binary.dat"].Change["kind"]);
        Assert.IsNull(paths["binary.dat"].Texts["new"]);
        Assert.AreEqual("added\n", (string?)paths["added.txt"].Texts["new"]);
        await repo.Command("run_git_action", new() { ["action"] = "Commit", ["message"] = "Rename and add files" });
        await File.WriteAllTextAsync(repo.FilePath("added.txt"), "  added  \n");
        Assert.IsEmpty((await repo.Diff(ignore: true))["changes"]!.AsArray());
        await File.WriteAllTextAsync(repo.FilePath("added.txt"), "local edit\n");
        var branch = Changes(await repo.Diff("branch", "main"));
        Assert.AreEqual("added\n", (string?)branch["added.txt"].Texts["new"]);
        Assert.AreEqual("initial\n", (string?)branch["源 file.txt"].Texts["old"]);
        await File.WriteAllTextAsync(repo.FilePath("large.txt"), new string('x', 600 * 1024));
        var clipped = await repo.Diff();
        Assert.IsTrue((bool)clipped["truncated"]!);
        Assert.IsNull(Changes(clipped)["large.txt"].Texts["new"]);
    }

    [TestMethod]
    public async Task WorkspaceAndCheckoutRespectIgnoreFilesAndUntrackedWork()
    {
        await using var repo = new TemporaryCheckout();
        async Task<HashSet<string>> Listed()
        {
            var response = await repo.Host.InvokeAsync(HostPeer.Local, "query", "list_active_workspace",
                new() { ["session_id"] = repo.Session.Id });
            return response["content"]!["entries"]!.AsArray().Select(item => item!.AsObject().Required("rel_path")).ToHashSet();
        }
        Directory.CreateDirectory(repo.FilePath("node_modules"));
        Directory.CreateDirectory(repo.FilePath("lib"));
        await File.WriteAllTextAsync(repo.FilePath("lib/new.txt"), "new");
        var plain = await Listed();
        Assert.IsTrue(plain.Contains("lib/new.txt"));
        Assert.IsFalse(plain.Contains("node_modules"));
        await repo.InitializeAsync();
        await repo.Git("branch", "other");
        await File.WriteAllTextAsync(repo.FilePath(".gitignore"), "*.tmp\nnode_modules/\n");
        await File.WriteAllTextAsync(repo.FilePath("lib/ignored.tmp"), "ignored");
        var versioned = await Listed();
        Assert.IsFalse(versioned.Contains("lib/ignored.tmp"));
        Assert.IsTrue(versioned.Contains("lib"));
        await repo.Command("load_branches");
        Assert.IsTrue(repo.Session.Status["branches"]!.AsArray().Any(item => (string?)item == "other"));
        await Assert.ThrowsAsync<ProtocolException>(() => repo.Command("checkout_branch", new() { ["branch"] = "other" }));
        Assert.AreEqual("main", await repo.Git("branch", "--show-current"));
        await repo.Command("run_git_action", new() { ["action"] = "Commit", ["message"] = "Include lib" });
        await repo.Command("checkout_branch", new() { ["branch"] = "other" });
        Assert.AreEqual("other", await repo.Git("branch", "--show-current"));
    }

    [TestMethod]
    public async Task PublishAndRetryPushKeepOneCommitEvenWhenTheRemoteIsInitiallyMissing()
    {
        await using var repo = new TemporaryCheckout();
        await repo.InitializeAsync();
        var destination = Path.Combine(repo.Home.FullName, "remote.git");
        await repo.Git("remote", "add", "origin", destination);
        await File.WriteAllTextAsync(repo.FilePath("file.txt"), "my change\n");
        await Assert.ThrowsAsync<ProtocolException>(() => repo.Command("run_git_action",
            new() { ["action"] = "CommitPush", ["message"] = "Commit while offline" }));
        var committed = await repo.Git("rev-parse", "HEAD");
        await repo.Git("init", "--bare", destination);
        await File.WriteAllTextAsync(repo.FilePath("unrelated.txt"), "keep this out");
        await repo.Command("run_git_action", new() { ["action"] = "PublishBranch", ["feature_branch"] = "main" });
        Assert.AreEqual(committed, await repo.Git("rev-parse", "@{upstream}"));
        Assert.AreEqual("2", await repo.Git("rev-list", "--count", "HEAD"));
        Assert.IsTrue((bool)(await repo.Status())["has_upstream"]!);
        Assert.AreEqual("?? unrelated.txt", await repo.Git("status", "--porcelain"));
    }

    private static Dictionary<string, (JsonObject Change, JsonObject Texts)> Changes(JsonObject result) =>
        result["changes"]!.AsArray().Select((change, index) => (Change: change!.AsObject(), Texts: result["texts"]![index]!.AsObject()))
            .ToDictionary(pair => Path.GetFileName(pair.Change.Required("path")));
}
