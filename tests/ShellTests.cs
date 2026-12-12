using System.Runtime.CompilerServices;
using Fuju;
using Fuju.Testing;
using Microsoft.VisualStudio.TestTools.UnitTesting;

namespace Tcode.Tests;

[TestClass]
public sealed class ShellTests : IDisposable
{
    private readonly DirectoryInfo root = Directory.CreateTempSubdirectory("tcode-window-");
    public void Dispose() => root.Delete(true);

    private sealed class LocalAgent : IAgent
    {
        public async IAsyncEnumerable<AgentEvent> Run(AgentRequest request, Approve approve,
            [EnumeratorCancellation] CancellationToken token)
        {
            yield return new(EventKind.Session, "local");
            if (!await approve("Review " + request.Prompt, token)) yield break;
            yield return new(EventKind.Text, "**Result**");
        }
    }

    [TestMethod]
    public void ComposerSurvivesNavigationAndResolvesApprovalsForTheSelectedThread()
    {
        using var workspace = new Workspace(new(Path.Combine(root.FullName, "state.json")), new LocalAgent());
        workspace.Open(root.FullName);
        var app = new TcodeApp(workspace, Launch.Parse([]));
        using var ui = UITest.Mount(() => new Shell(app, workspace), new Size(1100, 740));
        ui.Type("prompt", "Read files");
        ui.Click("send");
        ui.RunUntil(() => ui.FindAllContainingText("Review Read files").Count != 0, TimeSpan.FromSeconds(5));
        var thread = workspace.Snapshot().Data.Threads.Single();
        ui.Type("prompt", "Follow-up");
        ui.Click("send");
        ui.RunUntil(() => ui.FindAllContainingText("Follow-up").Count != 0);
        ui.Click(ui.FindByText("Allow once"));
        ui.RunUntil(() => ui.FindAllContainingText("Review Follow-up").Count != 0, TimeSpan.FromSeconds(5));
        ui.Click(ui.FindByText("Deny"));
        ui.RunUntil(() => workspace.Snapshot().Active.Count == 0, TimeSpan.FromSeconds(5));
        ui.Type("prompt", "Saved draft");
        ui.Window.Resize(new Size(375, 720), 1);
        ui.RunUntilIdle();
        ui.Click("sidebar");
        ui.Click(ui.FindByText("Settings"));
        ui.Click(ui.FindByText("Chat"));
        Assert.IsLessThanOrEqualTo(375f, ui.FindByTestId("send").BoundsInWindow.Right);
        ui.Click("send");
        ui.RunUntil(() => ui.FindAllContainingText("Review Saved draft").Count != 0, TimeSpan.FromSeconds(5));
        ui.Click(ui.FindByText("Deny"));
        ui.RunUntil(() => workspace.Snapshot().Active.Count == 0);
        var result = workspace.Snapshot().Data.Threads.Single();
        Assert.AreEqual(thread.Id, result.Id);
        CollectionAssert.AreEqual(new[] { "Read files", "Follow-up", "Saved draft" },
            result.Messages.Where(m => m.Role == "user").Select(m => m.Text).ToArray());
        Assert.AreEqual(1, result.Messages.Count(m => m.Role == "assistant"));
    }

    [TestMethod]
    public void BrowserLaunchRequiresExplicitNetworkOptIn()
    {
        var options = Launch.Parse(["--web", "--port", "7766", root.FullName]);
        Assert.IsTrue(options.Web);
        Assert.IsFalse(options.BrowserOnly);
        Assert.AreEqual(System.Net.IPAddress.Loopback, options.Options.Address);
        Assert.AreEqual(7766, options.Options.Port);
        Assert.IsNull(options.Options.Token);
        Assert.Throws<ArgumentException>(() => Launch.Parse(["--port", "70000"]));
        Assert.Throws<ArgumentException>(() => Launch.Parse(["--listen"]));
    }
}
