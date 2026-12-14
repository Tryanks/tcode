using System.Text.Json.Nodes;
using Meziantou.Framework.Imaging;
using Microsoft.VisualStudio.TestTools.UnitTesting;
using static Tcode.Host.Tests.SessionFixture;

namespace Tcode.Host.Tests;

[TestClass]
public sealed class ProjectTests
{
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
