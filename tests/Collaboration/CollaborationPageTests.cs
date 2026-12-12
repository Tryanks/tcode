using System.Runtime.CompilerServices;
using Fuju;
using Fuju.Controls;
using Fuju.Testing;
using Microsoft.VisualStudio.TestTools.UnitTesting;

namespace Tcode.Tests;

[TestClass]
public sealed class CollaborationPageTests : IDisposable
{
    private readonly DirectoryInfo folder = Directory.CreateTempSubdirectory("collaboration-tests-");
    public void Dispose() => folder.Delete(true);

    private sealed class Agent : IAgent
    {
        public async IAsyncEnumerable<AgentEvent> Run(AgentRequest request, Approve approve,
            [EnumeratorCancellation] CancellationToken cancellation)
        {
            if (request.Provider == Harness.Pi && !await approve("Read", cancellation))
            {
                yield return new AgentEvent(EventKind.Error, "Denied");
                yield break;
            }
            yield return new AgentEvent(EventKind.Thinking, "Private thought");
            yield return new AgentEvent(EventKind.Tool, "Tool output");
            yield return new AgentEvent(EventKind.Text, "Answer from " + request.Provider + ": " + request.Prompt);
        }
    }

    [TestMethod]
    public void LaunchRequiresConsentAndSynthesisOnlySendsTheEditedPrompt()
    {
        using var workspace = new Workspace(new LibraryStore(Path.Combine(folder.FullName, "threads.json")), new Agent());
        var path = workspace.Open(folder.FullName);
        workspace.SetDefault(new Profile(Harness.Pi, "local"));
        Guid selected = Guid.Empty;
        var page = new CollaborationPage(workspace, path, (_, id) => selected = id);
        Guid waiting;
        using (var ui = UITest.Mount(page.Build, new Size(760, 980)))
        {
            ui.Fill("shared-prompt", "Review the parser.");
            ui.Check("member-Codex");
            ui.Check("member-Pi");
            ui.Expect("start-comparison").IsDisabled();
            ui.Check("shared-tree");
            ui.Click("start-comparison");
            ui.RunUntil(() => ui.FindAllContainingText("Needs approval").Count > 0, TimeSpan.FromSeconds(5));
            var members = workspace.Snapshot().Data.Threads;
            Assert.HasCount(2, members);
            Assert.IsTrue(members.All(t => t.Messages.First().Text == "Review the parser."));
            waiting = members.Single(t => t.Agent.Provider == Harness.Pi && t.Agent.Model == "local").Id;
            ui.Click("open-Pi");
            Assert.AreEqual(waiting, selected);
            Assert.IsEmpty(ui.FindAllContainingText("Prepare synthesis"));
        }

        workspace.Respond(waiting, workspace.Snapshot().Active[waiting]!.Id, true);
        using var next = UITest.Mount(page.Build, new Size(540, 1100));
        next.RunUntil(() => next.FindAllContainingText("Prepare synthesis").Count > 0, TimeSpan.FromSeconds(5));
        var codex = workspace.Snapshot().Data.Threads.Single(t => t.Agent.Provider == Harness.Codex);
        workspace.Send(codex.Id, "Private follow-up");
        next.RunUntil(() => workspace.Snapshot().Active.Count == 0, TimeSpan.FromSeconds(5));
        next.RunUntilIdle();
        next.Click("prepare-synthesis");
        var editor = next.FindByTestId<TextEditorNode>("synthesis-prompt");
        Assert.Contains("Answer from Pi", editor.Text);
        Assert.Contains("Answer from Codex", editor.Text);
        Assert.DoesNotContain("Private follow-up", editor.Text);
        Assert.DoesNotContain("Private thought", editor.Text);
        Assert.DoesNotContain("Tool output", editor.Text);
        Assert.HasCount(2, workspace.Snapshot().Data.Threads);
        next.Select("synthesis-agent", "Claude Code");
        next.Fill(editor, "Only send this.");
        next.Click("send-synthesis");
        var library = workspace.Snapshot().Data;
        Assert.HasCount(3, library.Threads);
        var combined = library.Find(selected)!;
        Assert.AreEqual(Harness.Claude, combined.Agent.Provider);
        Assert.AreEqual("Only send this.", combined.Messages.First().Text);
    }

    [TestMethod]
    public void FailedMemberIsExcludedAndASecondRoundRequiresFreshConsent()
    {
        using var workspace = new Workspace(new LibraryStore(Path.Combine(folder.FullName, "threads.json")), new Agent());
        var path = workspace.Open(folder.FullName);
        var page = new CollaborationPage(workspace, path, (_, _) => { });
        using var ui = UITest.Mount(page.Build, new Size(390, 1000));
        ui.Fill("shared-prompt", "Check the tests.");
        ui.Check("member-Pi");
        ui.Check("shared-tree");
        ui.Expect("start-comparison").IsDisabled();
        ui.Check("member-Codex");
        ui.Expect("start-comparison").IsDisabled();
        ui.Check("shared-tree");
        ui.Click("start-comparison");
        ui.RunUntil(() => ui.FindAllContainingText("Needs approval").Count > 0, TimeSpan.FromSeconds(5));
        var pending = workspace.Snapshot().Active.Single(entry => entry.Value != null);
        workspace.Respond(pending.Key, pending.Value!.Id, false);
        ui.RunUntil(() => ui.FindAllContainingText("New comparison").Count > 0, TimeSpan.FromSeconds(5));
        Assert.IsNotEmpty(ui.FindAllContainingText("Denied"));
        Assert.IsEmpty(ui.FindAllContainingText("Prepare synthesis"));
        ui.Click(ui.FindByText("New comparison"));
        ui.Expect("start-comparison").IsDisabled();
        Assert.HasCount(2, workspace.Snapshot().Data.Threads);
    }
}
