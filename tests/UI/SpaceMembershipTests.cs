using System.Text.Json.Nodes;
using Tcode.Host;
using Tcode.Remote;

namespace Tcode.Tests;

[TestClass, DoNotParallelize]
public sealed class SpaceMembershipTests
{
    [TestMethod]
    public async Task DevicesFollowTheirOwnGrantThroughRotationRenameMoveAndRevocation()
    {
        var root = Directory.CreateTempSubdirectory("tcode-members-");
        var previous = Environment.GetEnvironmentVariable("TCODE_DATA_DIR");
        using var stop = new CancellationTokenSource(TimeSpan.FromSeconds(40));
        var cancel = stop.Token;
        try
        {
            string Folder(string name) => root.CreateSubdirectory(name).FullName;
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", Folder("reader"));
            await using var host = await ApplicationHost.OpenAsync(Folder("server"),
                options: new(Port: 0, RemoteEnabled: true, Advertise: false, Traverse: []));
            await using var second = new RemoteClient(Folder("second"), "Studio phone");
            async Task<JsonNode> Hosting(JsonObject action) => (await host.InvokeAsync(HostPeer.Local,
                "query", "hosting", new() { ["action"] = action }, cancel))["content"]!;
            Task<JsonNode> Change(string type, JsonObject fields) => Hosting(Wire.Tag("spaces", Wire.Tag(type, fields)));
            async Task<string> Share(string title)
            {
                var project = (await host.InvokeAsync(HostPeer.Local, "command", "create_project",
                    new() { ["root"] = Folder(title) }, cancel))["content"]!.GetValue<string>();
                var space = (string)(await Change("create", new() { ["name"] = title }))["created_space_id"]!;
                await Change("set_projects", new() { ["id"] = space, ["project_ids"] = new JsonArray(project) });
                return space;
            }
            static JsonNode Find(JsonNode state, string id) => state["spaces"]!.AsArray().Single(s => (string?)s?["id"] == id)!;
            static string Link(JsonNode state, string id) => (string)Find(state, id)["link"]!;
            var readers = await Share("Readers");
            var editors = await Share("Editors");
            var state = await Hosting(Wire.Tag("state"));
            string original = Link(state, readers);
            string id = await Connection.PairAsync(original, "127.0.0.1", cancel);
            state = await Hosting(Wire.Tag("state"));
            string device = (string)Find(state, readers)["members"]![0]!["id"]!;
            async Task Subscribe(Connection connection, TaskCompletionSource lost, string space, string name, string project)
            {
                var scope = new TaskCompletionSource<JsonNode>(TaskCreationOptions.RunContinuationsAsynchronously);
                await connection.StartAsync(id, envelope =>
                {
                    if ((string?)envelope["event"]?["type"] == "scope_snapshot")
                        scope.TrySetResult(envelope["event"]!["content"]!);
                }, _ => lost.TrySetResult());
                await connection.RequestAsync("subscribe", "scope", null, cancel);
                var snapshot = await scope.Task.WaitAsync(cancel);
                var entry = snapshot["scope"]!["content"]!;
                Assert.AreEqual(space, (string?)entry["space_id"]);
                Assert.AreEqual(name, (string?)entry["space_name"]);
                Assert.AreEqual(project, (string?)entry["projects"]!.AsArray().Single()!["name"]);
                var saved = (await Connection.ListHostsAsync()).Single()!;
                Assert.AreEqual(space, (string?)saved["space_id"]);
                Assert.AreEqual(name, (string?)saved["space_name"]);
                Assert.AreEqual(Environment.GetFolderPath(Environment.SpecialFolder.UserProfile), (string?)snapshot["home"]);
            }
            var closed = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
            await using var first = new Connection();
            await Subscribe(first, closed, readers, "Readers", "Readers");
            state = await Change("set_link_enabled", new() { ["id"] = readers, ["enabled"] = false });
            Assert.IsNull(Find(state, readers)["link"]);
            var off = await Assert.ThrowsAsync<IOException>(() => second.PairAsync(original, "127.0.0.1", cancel));
            Assert.AreEqual("space_unavailable", off.Message);
            var fresh = Link(await Change("regenerate_link", new() { ["id"] = readers }), readers);
            Assert.AreNotEqual(original, fresh);
            await Assert.ThrowsAsync<IOException>(() => second.PairAsync(original, "127.0.0.1", cancel));
            await second.PairAsync(fresh, "127.0.0.1", cancel);
            await Change("set_hidden_from_threads", new() { ["id"] = readers, ["hidden"] = true });
            await first.RequestAsync("subscribe", "space_index", new JsonObject { ["space_id"] = readers }, cancel);
            Assert.IsFalse(closed.Task.IsCompleted);
            await Change("move_member", new() { ["device_id"] = device, ["space_id"] = editors });
            await closed.Task.WaitAsync(cancel);
            var movedClosed = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
            await using var moved = new Connection();
            await Subscribe(moved, movedClosed, editors, "Editors", "Editors");
            await Assert.ThrowsAsync<Connection.Rejected>(() => moved.RequestAsync("subscribe", "space_index",
                new JsonObject { ["space_id"] = readers }, cancel));
            state = await Change("rename", new() { ["id"] = editors, ["name"] = "Writers" });
            await movedClosed.Task.WaitAsync(cancel);
            var renamedClosed = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
            await using var renamed = new Connection();
            await Subscribe(renamed, renamedClosed, editors, "Writers", "Editors");
            string oldLink = Link(state, editors);
            state = await Change("remove_member", new() { ["device_id"] = device, ["regenerate_link"] = true });
            Assert.AreNotEqual(oldLink, Link(state, editors));
            await renamedClosed.Task.WaitAsync(cancel);
            await using var denied = new Connection();
            var error = await Assert.ThrowsAsync<IOException>(() => denied.StartAsync(id, _ => { }, _ => { }));
            Assert.AreEqual("AuthenticationRejected", error.Message);
            await Change("delete", new() { ["id"] = editors });
            await using (await second.ConnectAsync(id, cancel)) { }
            await Change("delete", new() { ["id"] = readers });
            var removed = await Assert.ThrowsAsync<IOException>(() => second.ConnectAsync(id, cancel));
            Assert.AreEqual("AuthenticationRejected", removed.Message);
        }
        finally
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", previous);
            root.Delete(true);
        }
    }
}
