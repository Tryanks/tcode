using System.Text.Json.Nodes;
using Fuju;
using Fuju.Testing;
using Tcode.Host;

namespace Tcode.Tests;

[TestClass, DoNotParallelize]
public sealed class OriginalStreamTests
{
    private const string Pixel = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR4nGOI7tr3HwAFigKjZ9TtQgAAAABJRU5ErkJggg==";

    private sealed class SlowReader : MemoryStream
    {
        internal readonly TaskCompletionSource Started = new(TaskCreationOptions.RunContinuationsAsynchronously);
        internal readonly TaskCompletionSource Resume = new(TaskCreationOptions.RunContinuationsAsynchronously);

        public override async ValueTask WriteAsync(ReadOnlyMemory<byte> buffer, CancellationToken cancellationToken = default)
        {
            await base.WriteAsync(buffer, cancellationToken);
            Started.TrySetResult();
            await Resume.Task.WaitAsync(cancellationToken);
        }
    }

    private sealed class GatedRecords(IOriginalSource source) : IOriginalSource
    {
        internal readonly TaskCompletionSource First = new(TaskCreationOptions.RunContinuationsAsynchronously);
        internal readonly TaskCompletionSource Release = new(TaskCreationOptions.RunContinuationsAsynchronously);
        internal int Calls;

        public async Task<OriginalData> OpenAsync(HostPeer peer, JsonObject target, CancellationToken cancel)
        {
            if ((string?)target["type"] == "record" && Interlocked.Increment(ref Calls) == 1)
            {
                First.TrySetResult();
                await Release.Task.WaitAsync(cancel);
            }
            return await source.OpenAsync(peer, target, cancel);
        }
    }

    [TestMethod]
    public Task WithheldHistoryCanBeCancelledAndLoadedOnTheSameThread() => PairedHosts.Run((hosts, ids) =>
    {
        var limit = TimeSpan.FromSeconds(35);
        var host = hosts[0];
        var gated = new GatedRecords(host.Originals!);
        using var app = UITest.Mount(() => new Workspace(ids[0], () => { }), new Size(1200, 800));
        var workspace = app.Find<Workspace>();
        bool Visible(string id) => app.TryFind(n => n.TestIdentifier == id && n.IsMounted && n.IsVisible) != null;
        bool Shows(string text) => app.FindAllContainingText(text).Any();
        try
        {
            app.Await(host.OnHostAsync(() =>
            {
                host.Originals = gated;
                host.Append(host.Session("review"), new(AgentKind.ItemCompleted, new()
                {
                    ["id"] = "proof", ["content"] = new JsonObject { ["kind"] = "assistant_message",
                        ["text"] = "Review the last figure", ["metadata"] = new string('x', 16 * 1024 * 1024) }
                }));
            }), limit);
            app.RunUntil(() => workspace.GroupThreads("Studio").Any(), limit);
            workspace.RequestThread("review", null);
            app.RunUntil(() => Visible("withheld-0"), limit);
            Assert.IsFalse(Shows("Review the last figure"));
            app.Click(app.FindByLabel("Load"));
            app.RunUntil(() => gated.First.Task.IsCompleted && Shows("Loading this"), limit);
            Assert.IsTrue(Visible("record-progress"));
            app.Click(app.FindByLabel("Cancel"));
            app.RunUntil(() => Shows("was not sent to this device"), limit);
            Assert.IsFalse(Visible("record-progress"));
            gated.Release.TrySetResult();
            app.Click(app.FindByLabel("Load"));
            app.RunUntil(() => Shows("Review the last figure") && !Visible("withheld-0"), limit);
            Assert.AreEqual(2, gated.Calls);
            Assert.IsEmpty(workspace.Error, workspace.Error);
        }
        finally
        {
            gated.Release.TrySetResult();
            app.Await(workspace.ShutDownForQuit(), limit);
        }
    });

    [TestMethod]
    public async Task ADeviceCanRestartAnOriginalButCannotFinishAfterTheProjectLeavesItsSpace()
    {
        var root = Directory.CreateTempSubdirectory("tcode-original-");
        var previous = Environment.GetEnvironmentVariable("TCODE_DATA_DIR");
        using var stop = new CancellationTokenSource(TimeSpan.FromSeconds(45));
        var cancel = stop.Token;
        try
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", root.CreateSubdirectory("guest").FullName);
            await using var host = await ApplicationHost.OpenAsync(root.CreateSubdirectory("host").FullName, cancel: cancel,
                options: new(Port: 0, RemoteEnabled: true, Advertise: false, Traverse: []));
            var folder = root.CreateSubdirectory("notes").FullName;
            var data = new byte[2 * 1024 * 1024 + 17];
            Random.Shared.NextBytes(data);
            var path = Path.Join(folder, "draft.pdf");
            await File.WriteAllBytesAsync(path, data, cancel);
            var project = (string)(await host.InvokeAsync(HostPeer.Local, "command", "create_project",
                new() { ["root"] = folder }, cancel))["content"]!;
            await host.OnHostAsync(() =>
            {
                var session = host.Sessions["proof"] = new("proof");
                session.Meta = new() { ["id"] = session.Id, ["title"] = "Notes", ["project_id"] = project,
                    ["provider"] = "codex", ["cwd"] = folder, ["created_at"] = 3L, ["updated_at"] = 4L };
                host.Append(session, new(AgentKind.ItemCompleted, new() { ["id"] = "diagram", ["content"] = new JsonObject
                {
                    ["kind"] = "tool_call", ["name"] = "read",
                    ["image_reads"] = new JsonArray(new JsonObject { ["media_type"] = "image/png", ["data_base64"] = Pixel })
                } }));
            });
            async Task<JsonNode> Space(string kind, JsonObject args) =>
                (await host.InvokeAsync(HostPeer.Local, "query", "hosting", new()
                { ["action"] = Wire.Tag("spaces", Wire.Tag(kind, args)) }, cancel))["content"]!;
            var state = await Space("create", new() { ["name"] = "Read" });
            var space = (string)state["created_space_id"]!;
            Task<JsonNode> Share(JsonArray projects) => Space("set_projects", new() { ["id"] = space, ["project_ids"] = projects });
            state = await Share(new JsonArray(project));
            var hostId = await Connection.PairAsync((string)state["spaces"]![0]!["link"]!, "127.0.0.1", cancel);
            var lost = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
            await using var client = new Connection();
            await client.StartAsync(hostId, _ => { }, _ => lost.TrySetResult());
            Assert.AreEqual("lan", client.Path);
            Assert.AreEqual(AttachmentUpload.Decision.Send, AttachmentUpload.Decide(client.Path, data.Length, 2 << 20));
            var file = new JsonObject { ["type"] = "file", ["path"] = path };
            using var first = new MemoryStream();
            using var interrupt = CancellationTokenSource.CreateLinkedTokenSource(cancel);
            await Assert.ThrowsAsync<OperationCanceledException>(() => client.CopyOriginalAsync(file, first, interrupt.Token,
                step => { if (step.Received > 0) interrupt.Cancel(); }));
            Assert.IsTrue(first.Length > 0 && first.Length < data.Length);
            using var retry = new MemoryStream();
            var progress = new List<ImageTransferProgress>();
            await client.CopyOriginalAsync(file, retry, cancel, progress.Add);
            CollectionAssert.AreEqual(data, retry.ToArray());
            Assert.AreEqual(0L, progress[0].Received);
            Assert.AreEqual("application/pdf", progress[0].Mime);
            Assert.AreEqual(data.LongLength, progress[0].Total);
            Assert.AreEqual(data.LongLength, progress[^1].Received);
            Assert.IsTrue(progress.Zip(progress.Skip(1)).All(pair => pair.First.Received < pair.Second.Received));
            progress.Clear();
            var image = new JsonObject { ["type"] = "item", ["item_id"] = "diagram", ["session_id"] = "proof" };
            using var original = new MemoryStream();
            await client.CopyOriginalAsync(image, original, cancel, progress.Add);
            Assert.AreEqual("image/png", progress[0].Mime);
            Assert.AreEqual(new Fuju.Size(1, 1), progress[0].Dimensions);
            Assert.AreEqual(Pixel, Convert.ToBase64String(original.ToArray()));
            using var record = new MemoryStream();
            var target = new JsonObject { ["type"] = "record", ["session_id"] = "proof", ["row"] = 0 };
            await client.CopyOriginalAsync(target, record, cancel);
            Assert.AreEqual("diagram", (string?)JsonNode.Parse(record.ToArray())?["event"]?["id"]);

            using var slow = new SlowReader();
            var copying = client.CopyOriginalAsync(file, slow, cancel);
            try
            {
                await slow.Started.Task.WaitAsync(cancel);
                var ping = await client.RequestAsync("query", "ping", null, cancel);
                Assert.AreEqual("pong", (string?)ping?["type"]);
                await Share([]);
                await lost.Task.WaitAsync(cancel);
            }
            finally { slow.Resume.TrySetResult(); }
            try
            {
                await copying;
                Assert.Fail("The device finished a transfer after losing the project.");
            }
            catch (Exception error) when (error is IOException or OperationCanceledException) { }
            Assert.IsLessThan(data.LongLength, slow.Length);
            await using var reconnect = new Connection();
            await reconnect.StartAsync(hostId, _ => { }, _ => { });
            foreach (var denied in new[] { file, image, target })
                await Assert.ThrowsAsync<IOException>(() => reconnect.CopyOriginalAsync(denied, Stream.Null, cancel));
            Assert.IsFalse(cancel.IsCancellationRequested);
        }
        finally
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", previous);
            root.Delete(true);
        }
    }
}
