using System.Text.Json.Nodes;
using Fuju;
using Fuju.Testing;
using Tcode.Host;
using static Fuju.UI;

namespace Tcode.Tests;

[TestClass, DoNotParallelize]
public sealed class MobileLifecycleTests
{
    private static readonly TimeSpan Limit = TimeSpan.FromSeconds(30);

    [TestMethod]
    [DataRow(true)]
    [DataRow(false)]
    public Task ASystemPickerReturnsToTheSamePairedThreadAfterParking(bool chooseWhileParked) => PairedHosts.Run((hosts, ids) =>
    {
        var view = new Workspace(ids[0], () => { });
        using var app = UITest.Mount(() => view, new Size(1100, 750));
        var writes = new System.Collections.Concurrent.ConcurrentQueue<(int Machine, string Session, string Path)>();
        for (int i = 0; i < hosts.Length; i++)
        {
            int index = i;
            hosts[i].Authorizing += (call, kind) =>
            {
                if (kind == "query" && call.Type == "write_upload")
                    writes.Enqueue((index, call.SessionId!, (string)call.Args["path"]!));
            };
        }
        try
        {
            view.RequestThread("review", null);
            app.RunUntil(() => view.Online && app.TryFind(n => n.TestIdentifier == "message-input") != null, Limit);
            void Pick(string label)
            {
                app.Click(app.FindByLabel("Add"));
                app.RunUntil(() => app.FindAll<TextNode>().Any(n => n.Content == label && n.IsEffectivelyVisible));
                app.Click(app.FindByText(label));
                app.RunUntil(() => app.OpenFilePicker != null);
            }
            app.Fill(app.FindByTestId("message-input"), "Keep the notes");
            Pick("Photo library");
            app.CancelFilePicker();
            app.RunUntil(() => app.FindByLabel("Add").IsEffectivelyEnabled);
            Assert.IsEmpty(writes);
            Pick("Attach files");
            view.UpdateVisibility(AppState.Background);
            Assert.IsFalse(view.Online);
            var bytes = "ticket 127"u8.ToArray();
            void Choose() => app.AnswerFilePicker(new MemoryAttachment("乗車券.txt", bytes));
            if (chooseWhileParked)
            {
                Choose();
                app.RunUntil(() => app.FindAllContainingText("乗車券.txt").Count > 0);
                Assert.IsEmpty(writes);
            }
            view.UpdateVisibility(AppState.Active);
            app.RunUntil(() => view.Online, Limit);
            if (!chooseWhileParked) Choose();
            app.RunUntil(() => !writes.IsEmpty && app.FindAllContainingText("乗車券.txt").Count > 0, Limit);
            app.RunUntil(() => app.TryFind(n => n.TestIdentifier == "send-message" && n.IsEffectivelyEnabled) != null, Limit);
            var delivery = writes.Single();
            Assert.AreEqual(0, delivery.Machine);
            Assert.AreEqual("review", delivery.Session);
            CollectionAssert.AreEqual(bytes, File.ReadAllBytes(delivery.Path));
            Assert.AreEqual("Keep the notes", ((TextEditorNode)app.FindByTestId("message-input")).Text);
            Assert.IsEmpty(view.Error, view.Error);
        }
        finally { app.Await(view.ShutDownForQuit(), Limit); }
    });

    private sealed class DelayedFile(byte[] bytes) : FileItem("transfer.bin", null)
    {
        internal readonly TaskCompletionSource Started = new(TaskCreationOptions.RunContinuationsAsynchronously);
        internal readonly TaskCompletionSource Continue = new(TaskCreationOptions.RunContinuationsAsynchronously);
        private int opens;
        public override bool CanWrite => false;
        public override Task<Stream> OpenWriteAsync(CancellationToken cancellationToken = default) => throw new NotSupportedException();
        public override Task<Stream> OpenReadAsync(CancellationToken cancellationToken = default) =>
            Task.FromResult<Stream>(Interlocked.Increment(ref opens) == 1
                ? new DelayedRead(bytes, Started, Continue)
                : new MemoryStream(bytes, writable: false));

        private sealed class DelayedRead(byte[] content, TaskCompletionSource started, TaskCompletionSource resume)
            : MemoryStream(content, writable: false)
        {
            public override async ValueTask<int> ReadAsync(Memory<byte> buffer, CancellationToken cancellationToken = default)
            {
                if (Position > 0 && started.TrySetResult()) await resume.Task.WaitAsync(cancellationToken);
                return await base.ReadAsync(buffer, cancellationToken);
            }
        }
    }

    [TestMethod]
    [DataRow(true)]
    [DataRow(false)]
    public Task ASecondDisconnectDuringAPickerUploadRestartsOnlyTheUncancelledFile(bool remove) => PairedHosts.Run((hosts, ids) =>
    {
        var view = new Workspace(ids[0], () => { });
        using var app = UITest.Mount(() => view, new Size(1100, 750));
        var writes = new System.Collections.Concurrent.ConcurrentQueue<string>();
        var bytes = new byte[524288 + 53];
        Random.Shared.NextBytes(bytes);
        var source = new DelayedFile(bytes);
        try
        {
            hosts[0].Authorizing += (call, kind) =>
            {
                if (kind == "query" && call.Type == "write_upload") writes.Enqueue((string)call.Args["path"]!);
            };
            view.RequestThread("review", null);
            app.RunUntil(() => view.Online && app.TryFind(n => n.TestIdentifier == "message-input") != null, Limit);
            app.Fill(app.FindByTestId("message-input"), "Keep this draft");
            app.Click(app.FindByLabel("Add"));
            app.Click(app.FindByText("Attach files"));
            app.RunUntil(() => app.OpenFilePicker != null);
            view.UpdateVisibility(AppState.Background);
            app.AnswerFilePicker(source);
            view.UpdateVisibility(AppState.Active);
            app.RunUntil(() => source.Started.Task.IsCompleted, Limit);
            var partial = writes.Single();
            Assert.AreEqual(524288L, new FileInfo(partial).Length);
            view.UpdateVisibility(AppState.Background);
            if (remove) app.Click(app.FindByLabel("Remove file transfer.bin"));
            view.UpdateVisibility(AppState.Active);
            app.RunUntil(() => view.Online, Limit);
            source.Continue.TrySetResult();
            app.RunUntil(() => app.TryFind(n => n.TestIdentifier == "send-message" && n.IsEffectivelyEnabled) != null ||
                app.FindAllContainingText("Retry").Count > 0, Limit);
            Assert.IsEmpty(app.FindAllContainingText("Retry"));
            app.RunUntil(() => !File.Exists(partial), Limit);
            if (remove) Assert.HasCount(1, writes);
            else
            {
                Assert.HasCount(3, writes);
                Assert.AreNotEqual(partial, writes.Last());
                CollectionAssert.AreEqual(bytes, File.ReadAllBytes(writes.Last()));
            }
            Assert.AreEqual("Keep this draft", ((TextEditorNode)app.FindByTestId("message-input")).Text);
            Assert.IsEmpty(view.Error, view.Error);
        }
        finally { source.Continue.TrySetResult(); app.Await(view.ShutDownForQuit(), Limit); }
    });

    [TestMethod]
    public Task AThreadDeletedOnAnotherDeviceWhileParkedDoesNotBlockTheOtherHost() => PairedHosts.Run((hosts, ids) =>
    {
        var selected = new Signal<int>(0);
        var views = ids.Select((id, i) => new Workspace(id, () => { }, () => selected.Value == i)).ToArray();
        using var app = UITest.Mount(() => Stack(views[0].Visible(() => selected.Value == 0),
            views[1].Visible(() => selected.Value == 1)).AlignItems(Align.Stretch), new Size(1200, 800));
        var subscriptions = new int[2];
        try
        {
            for (int i = 0; i < views.Length; i++)
            {
                int index = i;
                hosts[i].Subscribed += call =>
                {
                    if (call.Type == "session_events" && call.SessionId == "review") Interlocked.Increment(ref subscriptions[index]);
                };
                views[i].RequestThread("review", null);
            }
            app.RunUntil(() => Volatile.Read(ref subscriptions[0]) == 1 && Volatile.Read(ref subscriptions[1]) == 1, Limit);
            foreach (var view in views) view.UpdateVisibility(AppState.Background);
            app.Await(hosts[0].InvokeAsync(HostPeer.Local, "command", "delete_session", new() { ["session_id"] = "review" }), Limit);
            foreach (var view in views) view.UpdateVisibility(AppState.Active);
            app.RunUntil(() => views.Any(v => v.Error.Length != 0) ||
                views[0].Online && views[0].Page == "threads" && Volatile.Read(ref subscriptions[1]) == 2, Limit);
            foreach (var view in views) Assert.IsEmpty(view.Error, view.Error);
            Assert.IsFalse(views[0].GroupThreads("Studio").Any());
            selected.Value = 1;
            app.RunUntil(() => views[1].GroupThreads("Laptop").Any() && app.FindAllContainingText("Laptop").Count != 0, Limit);
            Assert.AreEqual("chat", views[1].Page);
        }
        finally { app.Await(Task.WhenAll(views.Select(view => view.ShutDownForQuit())), Limit); }
    });

    [TestMethod]
    public Task TwoPairedHostsResumeTheirOwnThreadAndReplayEachPendingWriteOnce() => PairedHosts.Run(Exercise);

    private static void Exercise(HostRuntime[] hosts, string[] ids)
    {
        var selected = new Signal<int>(0);
        var sessions = new int[2];
        var writes = new int[2];
        var views = ids.Select((id, i) =>
        {
            hosts[i].Subscribed += call =>
            {
                if (call.Type == "session_events" && call.SessionId == "review") Interlocked.Increment(ref sessions[i]);
            };
            hosts[i].Authorizing += (call, kind) =>
            {
                if (kind == "command" && call.Type == "rename_session") Interlocked.Increment(ref writes[i]);
            };
            return new Workspace(id, () => { }, () => selected.Value == i);
        }).ToArray();
        using var app = UITest.Mount(() => Stack(views[0].Visible(() => selected.Value == 0),
            views[1].Visible(() => selected.Value == 1)).AlignItems(Align.Stretch), new Size(1200, 800));
        try
        {
            foreach (var w in views) w.RequestThread("review", null);
            app.RunUntil(() => views.All(w => w.GroupThreads("").Any()) &&
                Volatile.Read(ref sessions[0]) > 0 && Volatile.Read(ref sessions[1]) > 0, Limit);
            CollectionAssert.AreEqual(new[] { 1, 1 }, sessions);
            foreach (var w in views)
            {
                Assert.AreEqual("LAN · Connected", w.MachineStatus);
                w.UpdateVisibility(AppState.Inactive);
                Assert.IsTrue(w.Online);
                w.UpdateVisibility(AppState.Background);
                w.UpdateVisibility(AppState.Suspended);
                w.UpdateVisibility(AppState.Background);
                Assert.IsFalse(w.Online);
            }
            var pending = views.Select((w, i) => w.SendCommand("rename_session",
                new() { ["session_id"] = "review", ["title"] = "Pending " + i })).ToArray();
            for (int i = 0; i < hosts.Length; i++)
            {
                var host = hosts[i];
                string message = "Received while away " + i;
                app.Await(host.OnHostAsync(() =>
                {
                    host.Append(host.Session("review"), new(AgentKind.ItemCompleted, new()
                    {
                        ["id"] = "offline", ["content"] = new JsonObject { ["kind"] = "user_message", ["text"] = message }
                    }));
                    return true;
                }), Limit);
                Assert.IsFalse(pending[i].IsCompleted);
            }
            foreach (var w in views)
            {
                w.UpdateVisibility(AppState.Inactive);
                w.UpdateVisibility(AppState.Active);
            }
            for (int i = 0; i < hosts.Length; i++)
            {
                selected.Value = i;
                Assert.AreEqual("unit", (string?)app.Await(pending[i], Limit)?["type"], views[i].Error);
                app.RunUntil(() => views[i].GroupThreads("Pending " + i).Any(), Limit);
                string message = "Received while away " + i;
                app.RunUntil(() => app.FindAllContainingText(message).Count > 0, Limit);
                Assert.AreEqual(1, app.FindAllContainingText(message).Count);
                Assert.AreEqual(2, Volatile.Read(ref sessions[i]));
                Assert.AreEqual("LAN · Connected", views[i].MachineStatus);
                Assert.AreEqual(1, Volatile.Read(ref writes[i]));
                Assert.IsFalse(views[i].GroupThreads("Pending " + (1 - i)).Any());
            }
        }
        catch (UITestException error)
        {
            Assert.Fail($"{error.Message} Subscriptions {string.Join(',', sessions)}, writes {string.Join(',', writes)}. " +
                $"{string.Join(", ", views.Select(w => w.Page + " " + w.Error))} {error.StackTrace}");
        }
        finally
        {
            app.Await(Task.WhenAll(views.Select(w => w.ShutDownForQuit())), Limit);
        }
    }
}
