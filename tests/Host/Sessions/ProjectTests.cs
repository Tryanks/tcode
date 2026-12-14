using System.Text.Json.Nodes;
using Meziantou.Framework.Imaging;
using Microsoft.VisualStudio.TestTools.UnitTesting;
using static Tcode.Host.Tests.SessionFixture;

namespace Tcode.Host.Tests;

[TestClass]
public sealed class ProjectTests
{
    [TestMethod]
    public async Task RepairingAMissingRootRetriesTheStrandedPromptInTheNewDirectory()
    {
        await using var f = new SessionFixture();
        var state = f.Add("waiting", "claude_code");
        Directory.Move(f.Project, f.Scratch);
        f.Host.Settings["providers"] = new JsonObject
        {
            ["claude"] = new JsonObject { ["binary_path"] = Path.Combine(f.Scratch, "missing-agent") }
        };
        f.Host.Register(new ProviderModule());
        await f.Host.StartAsync();
        await f.Command("send_turn", state.Id, """{"text":"Review this","attachment_paths":[]}""");
        int Failures() => state.Records.Count(row => (string?)row["event"]?["type"] == "provider_start_failed");
        await f.WaitUntil(() => Failures() == 1);
        StringAssert.Contains((string)state.Records[^1]["event"]!["error"]!, f.Project);
        await f.Command("set_project_root", new JsonObject
        {
            ["project_id"] = f.ProjectId, ["root"] = f.Scratch, ["move_files"] = false
        });
        await f.WaitUntil(() => Failures() == 2);
        Assert.AreEqual(f.Scratch, state.Cwd);
        StringAssert.Contains((string)state.Records[^1]["event"]!["error"]!, "executable");
        Assert.AreEqual("Review this", (string?)state.Extras["queue"]!.AsArray().Single()?["text"]);
    }

    [TestMethod]
    public async Task RootMergeKeepsHeldMessagesAndDestinationPreferencesButRefusesAnActiveTurn()
    {
        await using var f = new SessionFixture();
        var held = f.Add("held");
        held.Extras = Data("""{"queue_held":true,"queue":[{"origin":"human","id":8,"text":"Check first"}]}""");
        var active = f.Add("active");
        f.Host.Projects[f.ProjectId]["permission_defaults"] = Data("""{"codex":"ask","claude":"auto"}""");
        f.Host.Settings["collapsed_projects"] = new JsonArray(f.ProjectId);
        Directory.CreateDirectory(f.Scratch);
        f.Host.Projects["destination"] = new JsonObject
        {
            ["id"] = "destination", ["root"] = f.Scratch, ["name"] = "Existing",
            ["permission_defaults"] = Data("""{"codex":"read_only"}""")
        };
        await f.Host.StartAsync();
        await f.Host.OnHostAsync(() => f.Sessions.Receive(active, new(AgentKind.TurnStarted, Data("""{"turn_id":"live"}"""))));
        var target = new JsonObject { ["project_id"] = f.ProjectId, ["root"] = f.Scratch, ["move_files"] = false };
        var error = await Assert.ThrowsAsync<ProtocolException>(() => f.Command("set_project_root", target));
        Assert.AreEqual("project_busy", error.Code);
        Assert.AreEqual(f.Project, held.Cwd);
        await f.Host.OnHostAsync(() => f.Sessions.Receive(active, new(AgentKind.TurnCompleted,
            Data("""{"turn_id":"live","status":"completed","usage":null}"""))));
        await f.Command("set_project_root", target);
        Assert.AreEqual("destination", held.ProjectId);
        Assert.AreEqual(f.Scratch, held.Cwd);
        Assert.AreEqual(true, (bool?)held.Extras["queue_held"]);
        Assert.AreEqual("Check first", (string?)held.Extras["queue"]!.AsArray().Single()?["text"]);
        Assert.IsFalse(f.Host.Projects.ContainsKey(f.ProjectId));
        Assert.IsEmpty(f.Host.Settings["collapsed_projects"]!.AsArray());
        var defaults = f.Host.Projects["destination"]["permission_defaults"]!;
        Assert.AreEqual("read_only", (string?)defaults["codex"]);
        Assert.AreEqual("auto", (string?)defaults["claude"]);
    }

    [TestMethod]
    public async Task CrossVolumeMovePreservesRelativeLinksAndFileContents()
    {
        await using var f = new SessionFixture();
        Directory.CreateDirectory(Path.Combine(f.Project, "nested"));
        string name = Path.Combine("nested", "contents");
        byte[] data = new byte[18000];
        data[^1] = 123;
        await File.WriteAllBytesAsync(Path.Combine(f.Project, name), data);
        if (!OperatingSystem.IsWindows()) File.CreateSymbolicLink(Path.Combine(f.Project, "linked"), name);
        var copy = ProjectCopy.Publish(f.Project, f.Scratch, default);
        Assert.IsTrue(Directory.Exists(f.Project));
        copy.RemoveOriginals();
        Assert.IsFalse(Directory.Exists(f.Project));
        CollectionAssert.AreEqual(data, await File.ReadAllBytesAsync(Path.Combine(f.Scratch, name)));
        if (!OperatingSystem.IsWindows())
        {
            string linked = Path.Combine(f.Scratch, "linked");
            Assert.AreEqual(name, new FileInfo(linked).LinkTarget);
            CollectionAssert.AreEqual(data, await File.ReadAllBytesAsync(linked));
        }
    }

    [TestMethod]
    public async Task MoveKeepsTheWholeSourceWhenANewChildAppearsWithTheSameDirectoryTime()
    {
        await using var f = new SessionFixture();
        var nested = Directory.CreateDirectory(Path.Combine(f.Project, "nested")).FullName;
        await File.WriteAllTextAsync(Path.Combine(nested, "saved"), "one");
        var stamp = Directory.GetLastWriteTimeUtc(nested);
        var copy = ProjectCopy.Publish(f.Project, f.Scratch, default);
        await File.WriteAllTextAsync(Path.Combine(nested, "added"), "two");
        Directory.SetLastWriteTimeUtc(nested, stamp);
        Assert.Throws<IOException>(copy.RemoveOriginals);
        Assert.AreEqual("one", await File.ReadAllTextAsync(Path.Combine(nested, "saved")));
        Assert.AreEqual("two", await File.ReadAllTextAsync(Path.Combine(nested, "added")));
    }

    [TestMethod]
    public async Task CrossVolumeMoveKeepsConcurrentEditsEvenIfTimestampsArePreserved()
    {
        await using var f = new SessionFixture();
        string source = Path.Combine(f.Project, "file");
        await File.WriteAllTextAsync(source, "old");
        var modified = File.GetLastWriteTimeUtc(source);
        using var stop = new CancellationTokenSource();
        stop.Cancel();
        Assert.Throws<OperationCanceledException>(() => ProjectCopy.Publish(f.Project, f.Scratch, stop.Token));
        Assert.IsFalse(Directory.Exists(f.Scratch));
        var copy = ProjectCopy.Publish(f.Project, f.Scratch, default);
        await File.WriteAllTextAsync(source, "new");
        File.SetLastWriteTimeUtc(source, modified);
        Assert.Throws<IOException>(copy.RemoveOriginals);
        Assert.AreEqual("old", await File.ReadAllTextAsync(Path.Combine(f.Scratch, "file")));
        Assert.AreEqual("new", await File.ReadAllTextAsync(source));
    }

    [TestMethod]
    public async Task DeleteOnlyCleansUpManagedThreadDirectories()
    {
        await using var f = new SessionFixture();
        var normal = f.Add("regular");
        var imported = f.Add("nested/thread");
        string[] folders = ["attachments", "write-journals"];
        foreach (var kind in folders)
        {
            Directory.CreateDirectory(Path.Combine(f.Host.DataDirectory, kind, normal.Id));
            Directory.CreateDirectory(Path.Combine(f.Host.DataDirectory, kind, imported.Id));
        }
        await f.Host.StartAsync();
        await f.Command("delete_session", normal.Id);
        await f.Command("delete_session", imported.Id);
        foreach (var kind in folders)
        {
            Assert.IsFalse(Directory.Exists(Path.Combine(f.Host.DataDirectory, kind, normal.Id)));
            Assert.IsTrue(Directory.Exists(Path.Combine(f.Host.DataDirectory, kind, imported.Id)));
        }
    }

    [TestMethod]
    public async Task ProjectPreferencesAndManagedIconsFollowTheExistingProject()
    {
        await using var f = new SessionFixture();
        f.Host.Register(new HostFiles(f.Scratch));
        await f.Host.StartAsync();
        var args = new JsonObject { ["parent"] = f.Project, ["name"] = "  New project " };
        var id = (await f.Command("create_new_project", args)).Required("content");
        string folder = Path.Combine(f.Project, "New project");
        Assert.IsTrue(Directory.Exists(folder));
        Assert.AreEqual(id, (await f.Command("create_project", new JsonObject { ["root"] = folder })).Required("content"));
        args["name"] = "../outside";
        await Assert.ThrowsAsync<ProtocolException>(() => f.Command("create_new_project", args));
        await f.Command("cycle_project_sort", new JsonObject());
        Assert.AreEqual("name_asc", (string?)f.Host.Settings["project_sort"]);
        await f.Command("cycle_project_sort", new JsonObject());
        Assert.AreEqual("recent_activity", (string?)f.Host.Settings["project_sort"]);
        var project = new JsonObject { ["project_id"] = id };
        await f.Command("toggle_project_collapsed", project);
        Assert.AreEqual(id, (string?)f.Host.Settings["collapsed_projects"]?[0]);
        string icon = Path.Combine(f.Project, "icon.png");
        using (var image = new Image<Rgba32>(32, 32, new Rgba32(84, 103, 120, 255))) image.Save(icon);
        var raw = await File.ReadAllBytesAsync(icon);
        project["png"] = new JsonArray(raw.Select(b => JsonValue.Create((int)b)).ToArray());
        await f.Command("set_project_icon", project);
        string saved = f.Host.Projects[id].Required("icon_path");
        CollectionAssert.AreEqual(raw, await File.ReadAllBytesAsync(saved));
        var png = await f.Host.InvokeAsync(HostPeer.Local, "query", "read_project_icon",
            new JsonObject { ["project_id"] = id, ["pixels"] = 32 });
        HostFiles.ValidateIcon(Convert.FromBase64String(png.Required("content")));
        project["png"] = new JsonArray(0, 1, 2);
        await Assert.ThrowsAsync<ProtocolException>(() => f.Command("set_project_icon", project));
        Assert.AreEqual(saved, f.Host.Projects[id].Required("icon_path"));
        project["png"] = null;
        await f.Command("set_project_icon", project);
        Assert.IsFalse(File.Exists(saved));
        Assert.IsTrue(File.Exists(icon));
        await f.Command("delete_project", project);
        Assert.IsFalse(f.Host.Projects.ContainsKey(id));
        Assert.IsEmpty(f.Host.Settings["collapsed_projects"]!.AsArray());
        Assert.IsTrue(Directory.Exists(folder));
    }

    [TestMethod]
    public async Task ArchivedCheckoutSharingChangesWhenAThreadMovesAndStaysWithinItsSpace()
    {
        await using var f = new SessionFixture();
        var owner = f.Add("owner");
        var coworker = f.Add("coworker");
        var path = Directory.CreateDirectory(Path.Combine(f.Project, "linked")).FullName;
        var nested = Directory.CreateDirectory(Path.Combine(path, "nested")).FullName;
        owner.Meta["cwd"] = path;
        owner.Meta["worktree"] = new JsonObject { ["root_project_path"] = f.Project, ["base"] = "main", ["branch"] = "my-work" };
        var other = f.Add("outside");
        other.Meta["project_id"] = "other";
        other.Meta["cwd"] = nested;
        await f.Host.StartAsync();
        var restricted = new HostPeer("restricted", "d", "mine", new HashSet<string> { f.ProjectId });
        Assert.IsEmpty((await f.Topic("index", peer: restricted))["worktree_shared"]!.AsArray());
        Assert.AreEqual(owner.Id, (string?)(await f.Topic("index"))["worktree_shared"]?[0]);
        await f.Command("delete_session", other.Id, """{"remove_worktree":false}""");
        await f.Command("archive_session", owner.Id);
        var before = await f.Query("archived_sessions");
        Assert.IsEmpty(before["worktree_shared"]!.AsArray());
        var move = new JsonObject { ["project_id"] = f.ProjectId, ["session_id"] = coworker.Id, ["cwd"] = nested };
        await f.Command("move_session", move);
        var shared = await f.Query("archived_sessions");
        Assert.IsTrue((long?)shared["revision"] > (long?)before["revision"]);
        Assert.AreEqual(owner.Id, (string?)shared["worktree_shared"]?[0]);
        move["cwd"] = f.Project;
        await f.Command("move_session", move);
        var independent = await f.Query("archived_sessions");
        Assert.IsTrue((long?)independent["revision"] > (long?)shared["revision"]);
        Assert.IsEmpty(independent["worktree_shared"]!.AsArray());
    }

    [TestMethod]
    public async Task NativeSummaryIsBoundedAndLateChildItemsCannotRestartAFinishedMirror()
    {
        await using var f = new SessionFixture();
        var lead = f.Add("lead");
        await f.Host.StartAsync();
        string preview = new string('a', 237) + "  \n 😺bcd";
        await f.Host.OnHostAsync(() =>
        {
            var content = Data("""{"kind":"subagent","agent_type":"reviewer","description":"Read tests","status":"completed"}""");
            content["summary"] = preview;
            f.Sessions.Receive(lead, new(AgentKind.ItemCompleted, new() { ["id"] = "worker", ["content"] = content }));
            f.Sessions.Receive(lead, new(AgentKind.ItemCompleted, Data("""
                {"id":"late","parent_item_id":"worker","content":{"kind":"assistant_message","text":"finished"}}
                """)));
        });
        var mirror = f.Host.Sessions.Values.Single(r => r != lead);
        Assert.IsFalse(f.Sessions.Timeline(mirror).Running);
        Assert.AreEqual("finished", (string?)f.Sessions.Timeline(mirror).Last("late")?.Content["text"]);
        Assert.IsNull(f.Sessions.Timeline(lead).Last("late"));
        var status = await f.Topic("session_status", lead.Id);
        Assert.AreEqual(new string('a', 237) + " 😺b…", (string?)status["native_subagents"]?[0]?["preview"]);
    }
}
