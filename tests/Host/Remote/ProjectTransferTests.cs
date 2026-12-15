using System.Security.Cryptography;
using System.Text.Json.Nodes;
using Tcode.Remote;

namespace Tcode.Host.Tests;

[TestClass]
public sealed class ProjectTransferTests
{
    private readonly DirectoryInfo root = Directory.CreateTempSubdirectory();
    private readonly CancellationTokenSource timeout = new(TimeSpan.FromSeconds(65));
    private CancellationToken Cancel => timeout.Token;
    private string Folder(string name) => Path.Combine(root.FullName, name);
    private string Source => Folder("source");
    private string Destination => Path.Combine(Folder("arrivals"), "Test");
    private string? target;
    private HostRuntime? left;
    private HostRuntime? right;

    [TestCleanup]
    public async Task Cleanup()
    {
        if (left != null) await left.DisposeAsync();
        if (right != null) await right.DisposeAsync();
        timeout.Dispose();
        MoveArchives.RemoveStaging(root.FullName);
    }

    private async Task<HostRuntime> StartAsync(string name, bool seed = false, ushort port = 0, bool terminals = false)
    {
        var host = new HostRuntime(Folder(name));
        await ProfileStore.OpenAsync(host, cancel: Cancel);
        host.Settings = new JsonObject
        {
            ["remote_hosting_enabled"] = true, ["remote_host_name"] = name,
            ["new_project_dir"] = Folder("arrivals"), ["traverse"] = new JsonObject { ["mode"] = "off" }
        };
        if (seed)
        {
            Directory.CreateDirectory(Source);
            host.Projects.Add("project", new JsonObject
            {
                ["id"] = "project", ["name"] = "Test", ["root"] = Source, ["created_at"] = 1L
            });
            foreach (var id in new[] { "active", "archived" })
            {
                var session = new SessionState(id);
                var meta = session.Meta;
                meta["project_id"] = "project";
                meta["title"] = id;
                meta["cwd"] = Source;
                meta["provider"] = "codex";
                meta["profile_id"] = "source-account";
                meta["created_at"] = 2L;
                meta["updated_at"] = 3L;
                if (id == "archived") meta["archived_at"] = 4L;
                SessionFixture.AddTurn(session, 1);
                host.Sessions.Add(id, session);
            }
            foreach (var kind in new[] { "attachments", "write-journals" })
            {
                var files = Directory.CreateDirectory(Path.Combine(host.DataDirectory, kind, "active"));
                await File.WriteAllTextAsync(Path.Combine(files.FullName, "a.txt"), kind, Cancel);
            }
        }
        host.Register(new SessionModule(Folder(name + "-scratch")));
        host.Register(new RemoteModule(port: port, advertise: false));
        if (terminals) host.Register(new ToolsModule());
        await host.StartAsync();
        return host;
    }

    private async Task<JsonObject> Hosting(HostRuntime host, JsonObject action)
    {
        var result = await host.InvokeAsync(HostPeer.Local, "query", "hosting", new JsonObject { ["action"] = action }, Cancel);
        return result["content"]!.AsObject();
    }

    private async Task PairAsync(bool accepts = true, bool terminals = false)
    {
        left = await StartAsync("desktop", seed: true, terminals: terminals);
        right = await StartAsync("laptop");
        await Hosting(left, Wire.Tag("group", Wire.Tag("create", new JsonObject { ["name"] = "Devices" })));
        var link = (await Hosting(left, Wire.Tag("new_invitation"))).Required("invite");
        var state = await Hosting(right, Wire.Tag("group", Wire.Tag("join", new JsonObject
        {
            ["link"] = link, ["address"] = "127.0.0.1"
        })));
        target = state["group"]!["machines"]!.AsArray().OfType<JsonObject>().Single(m => (bool)m["this_machine"]!).Required("id");
        if (accepts) await Accept();
    }

    private Task Accept() => Hosting(right!, Wire.Tag("group", Wire.Tag("set_accept_projects", true)));

    private Task<JsonObject> Preview() => left!.InvokeAsync(HostPeer.Local, "query", "project_move_preview",
        new JsonObject { ["project_id"] = "project", ["machine"] = target }, Cancel);

    private Task<JsonObject> Submit() => left!.InvokeAsync(HostPeer.Local, "command", "move_project",
        new JsonObject { ["project_id"] = "project", ["machine"] = target, ["root"] = Destination, ["include_ignored"] = false }, Cancel);

    private Task<JsonObject> Status() => left!.InvokeAsync(HostPeer.Local, "subscribe", "project_moves", new(), Cancel);

    private async Task<JsonObject> Ended()
    {
        while (true)
        {
            var state = (await Status())["content"]!.AsObject();
            if (state["ended"] is JsonArray { Count: > 0 } ended) return ended[0]!.AsObject();
            if (state["moving"] is JsonArray { Count: > 0 } moving && (string?)moving[0]?["phase"] == "paused")
                Assert.Fail(moving[0]!.ToJsonString());
            await Task.Delay(20, Cancel);
        }
    }

    [TestMethod]
    public async Task EncryptedHandoffKeepsSourceFilesAndRestoresHistoryAttachmentsAndRedirects()
    {
        await PairAsync(accepts: false);
        var contents = RandomNumberGenerator.GetBytes(3 * 1024 * 1024 + 11);
        await File.WriteAllBytesAsync(Path.Combine(Source, "a.bin"), contents, Cancel);
        var refused = (await Preview())["content"]!;
        Assert.AreEqual("target_refuses", (string?)refused["blockers"]?[0]?["type"]);
        await Accept();
        var preview = (await Preview())["content"]!;
        Assert.AreEqual(WorkspaceAccess.LocalPath(Destination), (string?)preview["default_root"]);
        Assert.AreEqual(1, (int?)preview["threads"]);
        Assert.AreEqual(1, (int?)preview["archived_threads"]);
        Assert.AreEqual(contents.LongLength, (long?)preview["bytes"]);
        Assert.AreEqual(0, preview["blockers"]!.AsArray().Count);
        Directory.CreateDirectory(Destination);
        var inside = Path.Combine(Destination, "existing");
        await File.WriteAllTextAsync(inside, "preserve", Cancel);
        var error = await Assert.ThrowsAsync<ProtocolException>(() => Submit());
        Assert.AreEqual("invalid_move_root", error.Code);
        Assert.AreEqual("preserve", await File.ReadAllTextAsync(inside, Cancel));
        File.Delete(inside);
        var steps = new List<string>();
        var subscription = await left!.OnHostAsync(() => left.Subscribe(new HostCall(HostPeer.Local, "project_moves", new(), Cancel), value =>
        {
            foreach (var row in value["content"]!["moving"]!.AsArray()) steps.Add((string)row!["phase"]!);
        }));
        await Submit();
        var denied = await Assert.ThrowsAsync<ProtocolException>(() => left.InvokeAsync(HostPeer.Local, "command", "rename_session",
            new JsonObject { ["session_id"] = "active", ["title"] = "Renamed" }, Cancel));
        Assert.AreEqual("project_moving", denied.Code);
        await left.InvokeAsync(HostPeer.Local, "command", "mark_session_read", new JsonObject { ["session_id"] = "active", ["through"] = Wire.Now / 1000 }, Cancel);
        var ended = await Ended();
        await left.OnHostAsync(subscription.Dispose);
        Assert.AreEqual("moved", (string?)ended["outcome"]?["type"]);
        CollectionAssert.IsSubsetOf(new[] { "preparing", "sending_code", "sending_threads", "committing" }, steps);
        CollectionAssert.AreEqual(contents, await File.ReadAllBytesAsync(Path.Combine(Source, "a.bin"), Cancel));
        CollectionAssert.AreEqual(contents, await File.ReadAllBytesAsync(Path.Combine(Destination, "a.bin"), Cancel));
        Assert.IsFalse(Directory.Exists(MoveArchives.Location(left.DataDirectory, ended.Required("move_id"), false)));
        Assert.IsFalse(Directory.Exists(MoveArchives.Location(right!.DataDirectory, ended.Required("move_id"), true)));
        await left.DisposeAsync();
        left = null;
        await right.DisposeAsync();
        right = null;
        await using var oldProfile = new HostRuntime(Folder("desktop"));
        await ProfileStore.OpenAsync(oldProfile, cancel: Cancel);
        Assert.AreEqual(0, oldProfile.Sessions.Count);
        Assert.AreEqual(0, oldProfile.Projects.Count);
        Assert.AreEqual(target, (string?)oldProfile.Extras["moved_threads"]?["active"]);
        await using var profile = new HostRuntime(Folder("laptop"));
        await ProfileStore.OpenAsync(profile, cancel: Cancel);
        var project = profile.Projects.Values.Single();
        Assert.AreNotEqual("project", project.Required("id"));
        Assert.AreEqual(WorkspaceAccess.LocalPath(Destination), project.Required("root"));
        var session = profile.Session("active");
        Assert.AreEqual(project.Required("id"), session.ProjectId);
        Assert.AreEqual(Source, (string?)session.Meta["moved_from"]);
        Assert.AreEqual(WorkspaceAccess.LocalPath(Destination), session.Cwd);
        Assert.IsNull(session.Meta["profile_id"]);
        Assert.AreEqual(6, session.Records.Count);
        Assert.AreEqual("thread_moved", (string?)session.Records[^1]["event"]?["type"]);
        Assert.AreEqual("desktop", (string?)session.Records[^1]["event"]?["from_machine_name"]);
        Assert.AreEqual("Result 1", (string?)session.Records[2]["event"]?["content"]?["text"]);
        Assert.IsNotNull(profile.Session("archived").Meta["archived_at"]);
        foreach (var kind in new[] { "attachments", "write-journals" })
            Assert.AreEqual(kind, await File.ReadAllTextAsync(Path.Combine(profile.DataDirectory, kind, "active", "a.txt"), Cancel));
    }

    [TestMethod]
    public async Task ClosingTheShellAndRestoringTheMissingWorktreeEachRemoveOneBlocker()
    {
        await PairAsync(terminals: true);
        var args = new JsonObject { ["session_id"] = "active" };
        await left!.InvokeAsync(HostPeer.Local, "command", "toggle_terminal_panel", args, Cancel);
        long? terminal;
        while ((terminal = await left.OnHostAsync(() => (long?)left.Session("active").Status["active_terminal_id"])) is null)
            await Task.Delay(15, Cancel);
        string missing = Folder("deleted-checkout");
        await left.OnHostAsync(() =>
        {
            var row = left.Session("archived").Meta;
            row["worktree"] = new JsonObject { ["root_project_path"] = Source };
            row["cwd"] = missing;
        });
        async Task<JsonNode[]> Blockers() => (await Preview())["content"]!["blockers"]!.AsArray().OfType<JsonNode>().ToArray();
        var blockers = await Blockers();
        Assert.AreEqual(2, blockers.Length);
        Assert.AreEqual("terminals_open", (string?)blockers[0]["type"]);
        Assert.AreEqual(1, (int?)blockers[0]["content"]);
        Assert.AreEqual("missing_checkout", (string?)blockers[1]["type"]);
        Assert.AreEqual(missing, (string?)blockers[1]["content"]?["path"]);
        Assert.AreEqual("move_blocked", (await Assert.ThrowsAsync<ProtocolException>(() => Submit())).Code);
        await left.InvokeAsync(HostPeer.Local, "command", "close_terminal",
            new JsonObject { ["session_id"] = "active", ["terminal_id"] = terminal.Value }, Cancel);
        Assert.AreEqual("missing_checkout", (string?)(await Blockers()).Single()["type"]);
        await left.OnHostAsync(() =>
        {
            var row = left.Session("archived").Meta;
            row.Remove("worktree");
            row["cwd"] = Source;
        });
        Assert.IsEmpty(await Blockers());
        await Submit();
        Assert.AreEqual("moved", (string?)(await Ended())["outcome"]?["type"]);
    }

    [TestMethod]
    public async Task EarlyCancelReleasesTheSourceAndDiscardsTransferParts()
    {
        await PairAsync();
        await File.WriteAllBytesAsync(Path.Combine(Source, "a.bin"), RandomNumberGenerator.GetBytes(2 * 1024 * 1024), Cancel);
        await Submit();
        await left!.InvokeAsync(HostPeer.Local, "command", "cancel_project_move", new JsonObject { ["project_id"] = "project" }, Cancel);
        var ended = await Ended();
        Assert.AreEqual("cancelled", (string?)ended["outcome"]?["type"]);
        Assert.AreEqual(2, left.Sessions.Count);
        Assert.IsFalse(left.Remote!.MovingProject("project"));
        Assert.AreEqual(0, right!.Sessions.Count);
        Assert.IsFalse(Directory.Exists(MoveArchives.Location(left.DataDirectory, ended.Required("move_id"), false)));
        Assert.IsFalse(Directory.Exists(MoveArchives.Location(right.DataDirectory, ended.Required("move_id"), true)));
    }

    [TestMethod]
    [DataRow(false)]
    [DataRow(true)]
    public async Task RestartContinuesFromVerifiedOffsetsWithoutDuplicatingThreads(bool restartDestination)
    {
        await PairAsync();
        var contents = RandomNumberGenerator.GetBytes(5 * 1024 * 1024);
        await File.WriteAllBytesAsync(Path.Combine(Source, "large.bin"), contents, Cancel);
        var firstChunk = new TaskCompletionSource<string>(TaskCreationOptions.RunContinuationsAsynchronously);
        await left!.OnHostAsync(() => left.Subscribe(new HostCall(HostPeer.Local, "project_moves", new(), Cancel), value =>
        {
            foreach (var row in value["content"]!["moving"]!.AsArray())
                if ((long)row!["done"]! > 1024 * 1024 && (string?)row["phase"] == "sending_code")
                    firstChunk.TrySetResult((string)row["move_id"]!);
        }));
        await Submit();
        var move = await firstChunk.Task.WaitAsync(Cancel);
        await left.DisposeAsync();
        left = null;
        var partial = Path.Combine(MoveArchives.Location(right!.DataDirectory, move, true), MoveArchives.Plain);
        var received = new FileInfo(partial).Length;
        Assert.IsGreaterThan(0L, received);
        if (restartDestination)
        {
            var invite = Invitation.Parse((await Hosting(right, Wire.Tag("new_invitation"))).Required("invite"));
            await right.DisposeAsync();
            right = null;
            right = await StartAsync("laptop", port: invite.Port);
            Assert.AreEqual(received, new FileInfo(partial).Length);
        }
        left = await StartAsync("desktop");
        var result = await Ended();
        Assert.AreEqual(move, (string?)result["move_id"]);
        Assert.AreEqual("moved", (string?)result["outcome"]?["type"]);
        Assert.AreEqual(2, right.Sessions.Count);
        CollectionAssert.AreEqual(contents, await File.ReadAllBytesAsync(Path.Combine(Destination, "large.bin"), Cancel));
    }

    [TestMethod]
    public async Task LostCommitAcknowledgementChecksDestinationWithoutReimporting()
    {
        await PairAsync();
        var captured = new TaskCompletionSource<JsonObject>(TaskCreationOptions.RunContinuationsAsynchronously);
        await left!.OnHostAsync(() => left.Subscribe(new HostCall(HostPeer.Local, "project_moves", new(), Cancel), value =>
        {
            foreach (var row in value["content"]!["moving"]!.AsArray())
                if ((string?)row!["phase"] == "committing")
                    captured.TrySetResult(left.Extras["project_moves"]!.DeepClone().AsObject());
        }));
        await Submit();
        var beforeReply = await captured.Task.WaitAsync(Cancel);
        var result = await Ended();
        var project = right!.Projects.Values.Single().Required("id");
        await left.DisposeAsync();
        left = null;
        await using (var old = new HostRuntime(Folder("desktop")))
        {
            await ProfileStore.OpenAsync(old, cancel: Cancel);
            old.Extras["project_moves"] = beforeReply;
            old.Extras.Remove("moved_threads");
            await old.OnHostAsync(() => old.FlushAsync(Cancel));
        }
        left = await StartAsync("desktop", seed: true);
        var recovered = await Ended();
        Assert.AreEqual(result.Required("move_id"), recovered.Required("move_id"));
        Assert.AreEqual(project, right.Projects.Values.Single().Required("id"));
        Assert.AreEqual(2, right.Sessions.Count);
        Assert.AreEqual(6, right.Session("active").Records.Count);
        Assert.AreEqual(target, (string?)left.Extras["moved_threads"]?["active"]);
        Assert.AreEqual(0, left.Projects.Count);
    }

    [TestMethod]
    public async Task UnknownCommitRequiresExplicitUncertaintyBeforeCancellation()
    {
        left = new HostRuntime(Folder("desktop"));
        await ProfileStore.OpenAsync(left, cancel: Cancel);
        left.Projects.Add("a", new JsonObject { ["id"] = "a", ["name"] = "preserve", ["root"] = Source });
        left.Extras["project_moves"] = new JsonObject
        {
            ["pending"] = new JsonObject
            {
                ["move_id"] = "pending", ["project_id"] = "a", ["machine"] = new string('e', 64),
                ["project_name"] = "preserve", ["root"] = Destination, ["project_root"] = Source,
                ["include_ignored"] = false, ["thread_ids"] = new JsonArray(), ["stage"] = Wire.Tag("commit_sent")
            }
        };
        left.Register(new RemoteModule(enabled: false));
        await left.StartAsync();
        var request = new JsonObject { ["project_id"] = "a" };
        var error = await Assert.ThrowsAsync<ProtocolException>(() =>
            left.InvokeAsync(HostPeer.Local, "command", "cancel_project_move", request, Cancel));
        Assert.AreEqual("move_commit_unknown", error.Code);
        Assert.IsTrue((bool)(await Status())["content"]!["moving"]![0]!["commit_unknown"]!);
        request["force"] = true;
        await left.InvokeAsync(HostPeer.Local, "command", "cancel_project_move", request, Cancel);
        var ended = await Ended();
        Assert.IsTrue((bool)ended["outcome"]!["content"]!["forced"]!);
        Assert.IsTrue(left.Projects.ContainsKey("a"));
    }
}
