using System.Formats.Tar;
using System.Text.Json.Nodes;

namespace Tcode.Host.Tests;

[TestClass]
public sealed class ProjectArchiveTests
{
    private readonly DirectoryInfo root = Directory.CreateTempSubdirectory();
    private readonly CancellationTokenSource timeout = new(TimeSpan.FromSeconds(45));
    private CancellationToken Cancel => timeout.Token;
    private string Folder(string name) => Path.Combine(root.FullName, name);

    [TestCleanup]
    public void Cleanup()
    {
        timeout.Dispose();
        MoveArchives.RemoveStaging(root.FullName);
    }

    private GitProcess Git(string path) => new(path, Cancel, new Dictionary<string, string?>
    {
        ["GIT_CONFIG_GLOBAL"] = OperatingSystem.IsWindows() ? "NUL" : "/dev/null",
        ["GIT_CONFIG_NOSYSTEM"] = "1",
        ["GIT_AUTHOR_NAME"] = "Test", ["GIT_AUTHOR_EMAIL"] = "test@localhost",
        ["GIT_COMMITTER_NAME"] = "Test", ["GIT_COMMITTER_EMAIL"] = "test@localhost"
    });

    private async Task<string> ChangeAsync(string directory, string tag)
    {
        var git = Git(directory);
        await File.WriteAllTextAsync(Path.Combine(directory, "a.txt"), "staged " + tag, Cancel);
        await git.ReadAsync("add", "a.txt");
        await File.AppendAllTextAsync(Path.Combine(directory, "a.txt"), " working", Cancel);
        await File.WriteAllTextAsync(Path.Combine(directory, "untracked.txt"), tag, Cancel);
        await File.WriteAllTextAsync(Path.Combine(directory, "ignored.txt"), tag, Cancel);
        await File.WriteAllTextAsync(Path.Combine(directory, "skip.bin"), tag, Cancel);
        return await git.ReadAsync("status", "--porcelain");
    }

    [TestMethod]
    public async Task PreserveIndexDirtyFilesBranchesDetachedWorktreeAndOptedInIgnoredFiles()
    {
        var source = Directory.CreateDirectory(Folder("source")).FullName;
        var git = Git(source);
        await git.ReadAsync("init", "--quiet", "-b", "main");
        await File.WriteAllTextAsync(Path.Combine(source, "a.txt"), "tracked", Cancel);
        await File.WriteAllTextAsync(Path.Combine(source, ".gitignore"), "ignored.txt\nskip.bin\n", Cancel);
        await File.WriteAllTextAsync(Path.Combine(source, ".worktreeinclude"), "ignored.txt\n", Cancel);
        await git.ReadAsync("add", "-A");
        await git.ReadAsync("commit", "--quiet", "-m", "initial");
        await git.ReadAsync("remote", "add", "origin", Folder("local.git"));
        var branch = Folder("work");
        var detached = Folder("detached");
        await git.ReadAsync("worktree", "add", "--quiet", "-b", "feature", branch);
        await git.ReadAsync("worktree", "add", "--quiet", "--detach", detached);
        string[] paths = [source, branch, detached];
        var status = new List<string>();
        for (int i = 0; i < paths.Length; i++) status.Add(await ChangeAsync(paths[i], i.ToString()));
        var refs = await git.ReadAsync("show-ref");
        var meta = new JsonObject
        {
            ["id"] = "thread", ["title"] = "Work", ["cwd"] = branch,
            ["worktree"] = new JsonObject { ["root_project_path"] = source },
            ["other_worktrees"] = new JsonArray(new JsonObject { ["path"] = detached, ["root_project_path"] = source })
        };
        var info = await MoveGit.InspectAsync(source, [meta], Cancel);
        Assert.AreEqual(0, info.Blockers.Count);
        Assert.AreEqual(3, info.Dirty);
        Assert.AreEqual(2, info.Branches);
        CollectionAssert.AreEqual(new[] { "ignored.txt" }, info.Ignored.ToArray());
        var journal = new JsonObject
        {
            ["project_name"] = "Project", ["move_id"] = "move", ["project_root"] = source, ["include_ignored"] = true
        };
        var body = new MoveThread(meta, []);
        var parts = await MoveArchives.PrepareAsync(Folder("outbound"), journal, [body], Cancel);
        var output = MoveArchives.Location(Folder("outbound"), "move", false);
        await MoveArchives.VerifyAsync(output, parts, Cancel);
        var manifest = JsonNode.Parse(await File.ReadAllTextAsync(Path.Combine(output, "manifest.json"), Cancel))!;
        var destination = Directory.CreateDirectory(Folder("checkout")).FullName;
        var arrived = await MoveGit.RestoreAsync("move", Folder("inbound"), destination, Path.Combine(output, "code.bundle"),
            manifest["git"]!.AsObject(), [], Cancel);
        await MoveTar.ExtractAsync(Path.Combine(output, "ignored.tar"), destination, Cancel, checkouts: arrived);
        Assert.AreEqual(refs, await git.ReadAsync("show-ref"));
        Assert.AreEqual(refs, await Git(destination).ReadAsync("show-ref"));
        Assert.AreEqual(Folder("local.git"), await Git(destination).ReadAsync("remote", "get-url", "origin"));
        int index = 0;
        foreach (var directory in arrived.Values)
        {
            Assert.AreEqual(status[index], await Git(paths[index]).ReadAsync("status", "--porcelain"));
            Assert.AreEqual(status[index], await Git(directory).ReadAsync("status", "--porcelain"));
            Assert.AreEqual("staged " + index, await Git(directory).ReadAsync("show", ":a.txt"));
            Assert.AreEqual($"staged {index} working", await File.ReadAllTextAsync(Path.Combine(directory, "a.txt"), Cancel));
            Assert.AreEqual(index.ToString(), await File.ReadAllTextAsync(Path.Combine(directory, "untracked.txt"), Cancel));
            Assert.AreEqual(index.ToString(), await File.ReadAllTextAsync(Path.Combine(directory, "ignored.txt"), Cancel));
            Assert.IsFalse(File.Exists(Path.Combine(directory, "skip.bin")));
            index++;
        }
        Assert.IsNull(await Git(arrived["worktree-2"]).CurrentBranchAsync());
    }

    [TestMethod]
    public async Task PlainArchivePreservesDirectoriesAndMetadataAndRefusesMissingHistory()
    {
        var project = Directory.CreateDirectory(Folder("plain")).FullName;
        Directory.CreateDirectory(Path.Combine(project, "empty"));
        await File.WriteAllTextAsync(Path.Combine(project, "啊.txt"), "hello", Cancel);
        var data = Folder("outbound");
        var journal = new JsonObject { ["move_id"] = "pending", ["project_name"] = "Plain", ["project_root"] = project };
        var meta = new JsonObject { ["id"] = "a", ["cwd"] = project };
        var failed = new MoveThread(meta, [new JsonObject { ["missing_blobs"] = new JsonArray("photo") }]);
        await Assert.ThrowsAsync<InvalidDataException>(() => MoveArchives.PrepareAsync(data, journal, [failed], Cancel));
        var record = new JsonObject { ["ts"] = 12, ["event"] = new JsonObject { ["type"] = "turn_started" } };
        var ready = new MoveThread(meta, [record]);
        var parts = await MoveArchives.PrepareAsync(data, journal, [ready], Cancel);
        var output = MoveArchives.Location(data, "pending", false);
        var destination = Directory.CreateDirectory(Folder("destination")).FullName;
        await MoveTar.ExtractAsync(Path.Combine(output, "code.tar"), destination, Cancel, links: true);
        Assert.IsTrue(Directory.Exists(Path.Combine(destination, "empty")));
        Assert.AreEqual("hello", await File.ReadAllTextAsync(Path.Combine(destination, "啊.txt"), Cancel));
        await MoveTar.ExtractAsync(Path.Combine(output, "threads.tar"), destination, Cancel);
        Assert.AreEqual(record.ToJsonString(), (await File.ReadAllLinesAsync(Path.Combine(destination, "a", "events.jsonl"), Cancel))[0]);
        await File.AppendAllTextAsync(Path.Combine(output, "threads.tar"), "damage", Cancel);
        await Assert.ThrowsAsync<InvalidDataException>(() => MoveArchives.VerifyAsync(output, parts, Cancel));
    }
}
