using System.Runtime.CompilerServices;
using Fuju;
using Fuju.Testing;
using Microsoft.VisualStudio.TestTools.UnitTesting;

namespace Tcode.Tests;

[TestClass]
public sealed class ActivityPageTests : IDisposable
{
    private readonly DirectoryInfo folder = Directory.CreateTempSubdirectory("activity-tests-");
    private LibraryStore Store => new(Path.Combine(folder.FullName, "library.json"));
    public void Dispose() => folder.Delete(true);

    private sealed class ApprovalAgent : IAgent
    {
        public async IAsyncEnumerable<AgentEvent> Run(AgentRequest request, Approve approve,
            [EnumeratorCancellation] CancellationToken cancellation)
        {
            if (await approve("Read project", cancellation))
                yield return new AgentEvent(EventKind.Usage, "↑ 34  ↓ 2");
        }
    }

    [TestMethod]
    public void NarrowViewTracksApprovalsAndNavigatesToTheCorrectThread()
    {
        using var workspace = new Workspace(Store, new ApprovalAgent());
        string path = workspace.Open(folder.FullName);
        (string, Guid) target = default;
        using var ui = UITest.Mount(() => new ActivityPage(workspace, (p, id) => target = (p, id)).Build(), new Size(360, 720));
        ui.RunUntilIdle();
        Assert.IsNotEmpty(ui.FindAllContainingText("No activity yet"));

        var id = workspace.Create(path, new Profile(Harness.Codex), "Explore this project");
        ui.RunUntil(() => ui.FindAllContainingText("Needs approval").Count > 0, TimeSpan.FromSeconds(5));
        var card = ui.FindByTestId($"activity-{id}");
        Assert.IsLessThanOrEqualTo(360f, card.BoundsInWindow.Right);
        ui.Click(card);
        Assert.AreEqual((path, id), target);
        workspace.Respond(id, workspace.Snapshot().Active[id]!.Id, true);
        ui.RunUntil(() => ui.FindAllContainingText("34 input · 2 output").Count == 1, TimeSpan.FromSeconds(5));
        Assert.IsEmpty(ui.FindAllContainingText("Needs approval"));
    }

    [TestMethod]
    public void TokenReportsExcludeContextCapacityAndPromptTextAcrossArchivedAndActiveThreads()
    {
        var recent = new Conversation(Guid.NewGuid(), folder.FullName, "Current", new Profile(Harness.Grok))
            .Add("user", "↑ 900  ↓ 200").Add("usage", "100 / 8000 tokens").Add("usage", "↑ 5  ↓ 20");
        var older = new Conversation(Guid.NewGuid(), folder.FullName, "Older", new Profile(Harness.Grok))
            .Add("user", "Hello").Add("usage", "↑ 60  ↓ –") with { Archived = true, Updated = DateTimeOffset.Now.AddDays(-5) };
        var secondProject = Path.Combine(folder.FullName, "web");
        var other = new Conversation(Guid.NewGuid(), secondProject, "No usage", new Profile(Harness.Acp))
            .Add("usage", "50 / 65000 tokens");
        Store.Write(new Library { Projects = [folder.FullName, secondProject], Threads = [recent, older, other] });
        using var workspace = new Workspace(Store, new ApprovalAgent());
        using var ui = UITest.Mount(() => new ActivityPage(workspace, (_, _) => { }).Build(), new Size(1000, 800));
        ui.RunUntilIdle();
        Assert.IsNotEmpty(ui.FindAllContainingText("65 input · 20 output"));
        Assert.IsNotEmpty(ui.FindAllContainingText("No token counts reported"));
        Assert.IsNotEmpty(ui.FindAllContainingText("Context 50 / 65000 tokens"));
        Assert.IsNotEmpty(ui.FindAllContainingText(older.Updated.LocalDateTime.ToString("D")));
        ui.Select("activity-project", secondProject);
        Assert.IsEmpty(ui.FindAllContainingText("65 input · 20 output"));
        Assert.IsEmpty(ui.FindAllContainingText("Older"));
        Assert.IsNotEmpty(ui.FindAllContainingText("No usage"));
    }
}
