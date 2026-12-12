using System.Runtime.CompilerServices;
using Microsoft.VisualStudio.TestTools.UnitTesting;

namespace Tcode.Tests;

[TestClass]
public sealed class WorkspaceTests : IDisposable
{
    private readonly DirectoryInfo folder = Directory.CreateTempSubdirectory("tcode-tests-");
    private LibraryStore Store => new(Path.Combine(folder.FullName, "library.json"));

    public void Dispose() => folder.Delete(true);

    private sealed class TestAgent : IAgent
    {
        public async IAsyncEnumerable<AgentEvent> Run(AgentRequest request, Approve approve,
            [EnumeratorCancellation] CancellationToken cancellation)
        {
            var session = request.SessionId ?? "session-" + request.Prompt;
            yield return new AgentEvent(EventKind.Session, session);
            if (!await approve(request.Prompt, cancellation))
            {
                yield return new AgentEvent(EventKind.Error, "Tool rejected");
                yield break;
            }
            if (request.Prompt == "disconnect") throw new IOException("Lost connection");
            yield return new AgentEvent(EventKind.Text, session);
            yield return new AgentEvent(EventKind.Text, " · " + request.Prompt);
        }
    }

    private static async Task<View> Until(Workspace workspace, Func<View, bool> ready)
    {
        var signal = new TaskCompletionSource<View>(TaskCreationOptions.RunContinuationsAsynchronously);
        void Check()
        {
            var view = workspace.Snapshot();
            if (ready(view)) signal.TrySetResult(view);
        }

        workspace.Changed += Check;
        try
        {
            Check();
            return await signal.Task.WaitAsync(TimeSpan.FromSeconds(10));
        }
        finally { workspace.Changed -= Check; }
    }

    [TestMethod]
    public async Task SimultaneousThreadsIsolatePermissionsAndQueueOnlyResumesItsOwnSession()
    {
        using var workspace = new Workspace(Store, new TestAgent());
        var path = workspace.Open(folder.FullName);
        var a = workspace.Create(path, new Profile(Harness.Pi), "first");
        var b = workspace.Create(path, new Profile(Harness.Codex), "other");
        var view = await Until(workspace, v => v.Active.GetValueOrDefault(a) != null && v.Active.GetValueOrDefault(b) != null);
        var first = view.Active[a]!;
        var other = view.Active[b]!;
        workspace.Send(a, "follow-up");
        workspace.Respond(a, other.Id, false);
        workspace.Respond(a, first.Id, true);
        var next = await Until(workspace, v => v.Active.GetValueOrDefault(a)?.Description == "follow-up");
        Assert.AreEqual(other, next.Active[b]);
        Assert.IsEmpty(next.Data.Find(a)!.Queue);
        workspace.Respond(a, first.Id, false);
        workspace.Respond(a, next.Active[a]!.Id, true);
        workspace.Stop(b);
        var done = await Until(workspace, v => v.Active.Count == 0);
        CollectionAssert.AreEqual(new[] { "session-first · first", "session-first · follow-up" },
            done.Data.Find(a)!.Messages.Where(m => m.Role == "assistant").Select(m => m.Text).ToArray());
        var cancelled = done.Data.Find(b)!;
        Assert.IsFalse(cancelled.Messages.Any(m => m.Role is "assistant" or "error"));
        Assert.AreEqual("Stopped", cancelled.Messages[^1].Text);
    }

    [TestMethod]
    [DataRow("disconnect", true, "Lost connection")]
    [DataRow("denied", false, "Tool rejected")]
    public async Task FailurePausesTheQueueUntilExplicitSend(string prompt, bool allow, string error)
    {
        using var workspace = new Workspace(Store, new TestAgent());
        var path = workspace.Open(folder.FullName);
        var id = workspace.Create(path, new Profile(Harness.Claude), prompt);
        var pending = await Until(workspace, v => v.Active.GetValueOrDefault(id) != null);
        workspace.Send(id, "discard");
        workspace.Send(id, "try again");
        var queued = workspace.Snapshot().Data.Find(id)!.Queue;
        workspace.Dequeue(id, queued[0].Id, false);
        workspace.Dequeue(id, queued[0].Id, false);
        workspace.Respond(id, pending.Active[id]!.Id, allow);
        var view = await Until(workspace, v => v.Active.Count == 0);
        var thread = view.Data.Find(id)!;
        Assert.AreEqual(error, thread.Messages.Single(m => m.Role == "error").Text);
        CollectionAssert.AreEqual(new[] { "try again" }, thread.Queue.Select(m => m.Text).ToArray());
        workspace.Dequeue(id, queued[1].Id, true);
        var retry = await Until(workspace, v => v.Active.GetValueOrDefault(id) != null);
        workspace.Respond(id, retry.Active[id]!.Id, true);
        var done = await Until(workspace, v => v.Active.Count == 0);
        Assert.AreEqual($"session-{prompt} · try again", done.Data.Find(id)!.Messages[^1].Text);
    }

    [TestMethod]
    public async Task ClosingWithOutstandingWorkPreservesRecoveryStateWithoutRerunningPrompts()
    {
        var profile = new Profile(Harness.Acp, "local", "custom-agent", ["serve"]);
        Guid id;
        using (var workspace = new Workspace(Store, new TestAgent()))
        {
            workspace.SetDefault(profile);
            id = workspace.Create(workspace.Open(folder.FullName), profile, "started");
            await Until(workspace, v => v.Active.GetValueOrDefault(id) != null);
            workspace.Send(id, "later");
            workspace.Rename(id, "Renamed");
            workspace.Pin(id);
            Assert.Throws<IOException>(() => { using var other = new Workspace(Store, new TestAgent()); });
        }
        using var reopened = new Workspace(Store, new TestAgent());
        var current = reopened.Snapshot();
        Assert.IsEmpty(current.Active);
        Assert.AreEqual(Harness.Acp, current.Data.DefaultAgent);
        CollectionAssert.AreEqual(new[] { "serve" }, current.Data.Resolve(Harness.Acp).Arguments);
        var saved = current.Data.Find(id)!;
        Assert.AreEqual("session-started", saved.Session);
        Assert.AreEqual("Renamed", saved.Title);
        Assert.IsTrue(saved.Pinned);
        Assert.IsFalse(saved.Interrupted);
        Assert.AreEqual("Interrupted when Tcode closed.", saved.Messages[^1].Text);
        CollectionAssert.AreEqual(new[] { "later" }, saved.Queue.Select(m => m.Text).ToArray());

        reopened.Archive(id, true);
        reopened.Dequeue(id, saved.Queue[0].Id, true);
        var archived = reopened.Snapshot();
        Assert.IsEmpty(archived.Active);
        CollectionAssert.AreEqual(new[] { "later" }, archived.Data.Find(id)!.Queue.Select(m => m.Text).ToArray());
    }
}
