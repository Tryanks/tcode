using System.Text;
using Fuju;
using Fuju.Testing;
using Microsoft.VisualStudio.TestTools.UnitTesting;

namespace Tcode.Tests;

[TestClass]
public sealed class WorkspaceToolsTests
{
    private readonly DirectoryInfo root = Directory.CreateTempSubdirectory("tcode-tools-");

    [TestCleanup]
    public void Clean()
    {
        if (OperatingSystem.IsWindows())
            foreach (var file in root.EnumerateFiles("*", SearchOption.AllDirectories))
                file.IsReadOnly = false;
        root.Delete(true);
    }

    [TestMethod]
    public async Task SavePreservesBomAndNewlinesAndRejectsChangesFromOtherWindows()
    {
        var path = Path.Combine(root.FullName, "test.txt");
        var files = new WorkspaceFiles(root.FullName);
        await File.WriteAllTextAsync(path, "alpha\r\n", Encoding.UTF8);
        var original = await files.Read("test.txt", default);
        await files.Save(original, "beta\ngamma\n", default);
        await Assert.ThrowsAsync<IOException>(() => files.Save(original, "delta", default));
        CollectionAssert.AreEqual("\uFEFFbeta\r\ngamma\r\n"u8.ToArray(), await File.ReadAllBytesAsync(path));
    }

    [TestMethod]
    public async Task ProjectEditorRejectsTraversalBinaryAndLinks()
    {
        var files = new WorkspaceFiles(root.FullName);
        files.Create("", "src", true);
        await File.WriteAllBytesAsync(Path.Combine(root.FullName, "binary"), [5, 0, 3]);
        await Assert.ThrowsAsync<IOException>(() => files.Read("binary", default));
        await Assert.ThrowsAsync<IOException>(() => files.List("..", default));
        Assert.Throws<IOException>(() => files.Create("src", "../other", false));
        if (!OperatingSystem.IsWindows())
        {
            Directory.CreateSymbolicLink(Path.Combine(root.FullName, "alias"), root.FullName);
            await Assert.ThrowsAsync<IOException>(() => files.List("alias", default));
        }
    }

    [TestMethod]
    public async Task GitUsesLiteralFilenamesAndSeparatesWorkingAndStagedChanges()
    {
        Task<string> Git(params string[] args) => WorkspaceCommand.Run(root.FullName, "git", args, default);
        await Git("init", "-b", "main");
        await Git("config", "user.email", "test@example.invalid");
        await Git("config", "user.name", "Workspace test");
        await Git("config", "commit.gpgsign", "false");
        var git = new WorkspaceGit(root.FullName);
        const string name = "file [a].txt";
        string path = Path.Combine(root.FullName, name);
        await File.WriteAllTextAsync(path, "one\n");
        await File.WriteAllTextAsync(Path.Combine(root.FullName, "file a.txt"), "other");
        var status = await git.Status(default);
        var file = status.Changes.Single(c => c.Path == name);
        await git.Stage(file, default);
        Assert.AreEqual(name, (await git.Status(default)).Changes.Single(c => c.Staged).Path);
        await git.Unstage(file, status.Unborn, default);
        Assert.IsFalse((await git.Status(default)).Changes.Any(c => c.Staged));
        Assert.IsTrue(File.Exists(path));
        await git.Stage(file, default);
        await git.Commit("Initial", default);
        var initial = (await git.History(default)).Single();
        StringAssert.Contains(await git.Show(initial, default), "+one");
        await git.Checkout("work", true, default);
        await File.WriteAllTextAsync(path, "two\n");
        await git.Stage(file, default);
        await File.WriteAllTextAsync(path, "three\n");
        var modified = (await git.Status(default)).Changes.Single(c => c.Path == name);
        StringAssert.Contains(await git.Diff(modified, true, default), "+two");
        StringAssert.Contains(await git.Diff(modified, false, default), "+three");
        await git.Unstage(modified, false, default);
        Assert.IsFalse((await git.Status(default)).Changes.Any(c => c.Staged));
        await git.Checkout("main", false, default);
        Assert.AreEqual("main", (await git.Status(default)).Heading);
    }

    [TestMethod]
    public async Task LinkedWorktreeOpensInNarrowViewAndOnlyRemovesWhenStillCleanAndUnlocked()
    {
        var main = root.CreateSubdirectory("main").FullName;
        Task<string> Git(params string[] args) => WorkspaceCommand.Run(main, "git", args, default);
        await Git("init", "-b", "main");
        await File.WriteAllTextAsync(Path.Combine(main, ".gitignore"), "cache.private\n");
        await Git("add", ".gitignore");
        await Git("-c", "user.name=Test", "-c", "user.email=test@example.invalid", "commit", "--no-gpg-sign", "-m", "Seed");
        var git = new WorkspaceGit(main);
        var directory = Path.Combine(root.FullName, "linked workspace");
        string? opened = null;
        using (var ui = UITest.Mount(() => new WorkspaceTools(main, path => opened = path).Build(), new Size(320, 620)))
        {
            void Wait(string label) => ui.RunUntil(() => ui.FindAllContainingText(label).Count > 0, TimeSpan.FromSeconds(8));
            ui.Click(ui.FindByText("Git"));
            Wait("Worktrees");
            ui.Click(ui.FindByText("Worktrees"));
            Wait("New worktree");
            ui.Click(ui.FindByText("New worktree"));
            Wait("Create");
            ui.Type("worktree-branch", "topic/one");
            ui.Type("worktree-path", directory);
            ui.Click(ui.FindByText("Create"));
            Wait("Open");
            ui.RunAnimations();
            ui.Click(ui.FindByText("Open"));
            ui.Click(ui.FindByText("Remove…"));
            Wait("Cancel");
            ui.Click(ui.FindByText("Cancel"));
            Assert.IsTrue(Directory.Exists(directory));
        }

        var list = await git.Worktrees(default);
        var mainTree = list.Single(w => w.Main);
        var linked = list.Single(w => w.Branch == "topic/one");
        Assert.AreEqual(linked.Path, opened);
        Assert.IsTrue(mainTree.Current);
        await Assert.ThrowsAsync<IOException>(() => git.RemoveWorktree(mainTree, default));
        var active = new WorkspaceGit(directory);
        var current = (await active.Worktrees(default)).Single(w => w.Current);
        await Assert.ThrowsAsync<IOException>(() => active.RemoveWorktree(current, default));

        await Git("worktree", "lock", directory);
        await Assert.ThrowsAsync<IOException>(() => git.RemoveWorktree(linked, default));
        await Git("worktree", "unlock", directory);
        foreach (string name in new[] { "cache.private", "local.txt" })
        {
            string local = Path.Combine(directory, name);
            await File.WriteAllTextAsync(local, "local only");
            await Assert.ThrowsAsync<IOException>(() => git.RemoveWorktree(linked, default));
            Assert.AreEqual("local only", await File.ReadAllTextAsync(local));
            File.Delete(local);
        }
        await git.RemoveWorktree(linked, default);
        Assert.IsFalse(Directory.Exists(directory));
        CollectionAssert.Contains((await git.Status(default)).Branches, "topic/one");
    }

    [TestMethod]
    public void NarrowEditorCanOpenEditAndSaveAnActualFile()
    {
        string path = Path.Combine(root.FullName, "editor.txt");
        File.WriteAllText(path, "");
        using var ui = UITest.Mount(() => UI.Stack(new WorkspaceTools(root.FullName).Build()).AlignItems(Align.Stretch).Padding(12).Grow(), new Size(320, 620));
        void WaitFor(string label) => ui.RunUntil(() => ui.FindAllContainingText(label).Count > 0, TimeSpan.FromSeconds(8));
        WaitFor("editor.txt");
        ui.Click(ui.FindByText("editor.txt"));
        WaitFor("Save");
        ui.Type(ui.FindAll<TextEditorNode>().Single(), "Notes");
        ui.Click(ui.FindByText("Save"));
        WaitFor("Saved");
        Assert.AreEqual("Notes", File.ReadAllText(path));
    }

    [TestMethod]
    public void NarrowGitViewStagesOnlyTheReviewedFile()
    {
        WorkspaceCommand.Run(root.FullName, "git", ["init", "-b", "main"], default).GetAwaiter().GetResult();
        File.WriteAllText(Path.Combine(root.FullName, "review.txt"), "hello");
        using var ui = UITest.Mount(() => UI.Stack(new WorkspaceTools(root.FullName).Build()).AlignItems(Align.Stretch).Padding(12).Grow(), new Size(320, 620));
        void WaitFor(string label) => ui.RunUntil(() => ui.FindAllContainingText(label).Count > 0, TimeSpan.FromSeconds(8));
        ui.Click(ui.FindByText("Git"));
        WaitFor("1 change");
        ui.Click(ui.FindByText("review.txt"));
        WaitFor("Stage file");
        ui.Click(ui.FindByText("Stage file"));
        WaitFor("1 staged");
        ui.Click(ui.FindByText("review.txt"));
        WaitFor("Unstage file");
        ui.Click(ui.FindByText("Unstage file"));
        WaitFor("0 staged");
        Assert.AreEqual("hello", File.ReadAllText(Path.Combine(root.FullName, "review.txt")));
    }
}
