using Fuju;
using Fuju.Testing;
using Microsoft.VisualStudio.TestTools.UnitTesting;

namespace Tcode.Tests;

[TestClass]
public sealed class TerminalTests
{
    [TestMethod]
    public async Task TerminalStreamsFromTheSelectedDirectoryAndAcceptsFurtherCommands()
    {
        using var fixture = new TemporaryDirectory();
        var receipt = Guid.NewGuid().ToString("N");
        File.WriteAllText(Path.Combine(fixture.Path, "receipt.txt"), receipt + Environment.NewLine);
        var changed = new SemaphoreSlim(0);
        using var terminal = new TerminalSession(fixture.Path, () => changed.Release());
        using var timeout = new CancellationTokenSource(TimeSpan.FromSeconds(15));
        terminal.Resize(100, 12);
        Assert.IsTrue(terminal.Send(OperatingSystem.IsWindows() ? "type receipt.txt\r" : "cat receipt.txt\r"));
        while (!terminal.Read(t => t.ReadText(t.ScrollbackCount).Any(row => row.Contains(receipt))))
        {
            Assert.IsFalse(terminal.Completion.IsCompleted, terminal.Status);
            await changed.WaitAsync(timeout.Token);
        }

        for (int i = 0; i < 15; i++) Assert.IsTrue(terminal.Send("echo next\r"));
        Assert.IsTrue(terminal.Send("exit 7\r"));
        await terminal.Completion.WaitAsync(timeout.Token);
        Assert.Contains("7", terminal.Status);
        Assert.IsTrue(terminal.Read(t => t.ReadText(t.ScrollbackCount).Any(row => row.Contains(receipt))));
        Assert.IsFalse(terminal.Send("echo after-exit\r"));
    }

    [TestMethod]
    public void NarrowTerminalAcceptsKeyboardInputAndCopiesItsHistoryAfterShellExit()
    {
        WorkspaceTerminal terminal = null!;
        using var ui = UITest.Mount(() => (terminal = new WorkspaceTerminal(AppWindow.Current,
            Environment.CurrentDirectory)).Build(), new Size(360, 480));
        using (terminal)
        {
            Assert.IsGreaterThan(100f, ui.Find<CanvasNode>().Bounds.Height);
            ui.Type("echo tcode");
            Assert.IsTrue(ui.Press(Key.Enter));
            ui.Type("exit 0");
            Assert.IsTrue(ui.Press(Key.Enter));
            ui.RunUntil(() => ui.FindAllContainingText("Exited · 0").Count == 1, TimeSpan.FromSeconds(10));
            ui.Click(ui.FindByText("Copy output"));
            ui.RunUntil(() => ui.Platform.TestClipboard.Text?.Contains("tcode") == true);
        }
    }

    [TestMethod]
    public async Task ClosingTheWorkspaceEndsAnIdleTerminal()
    {
        var shell = new TerminalSession(Environment.CurrentDirectory, () => { });
        shell.Dispose();
        await shell.Completion.WaitAsync(TimeSpan.FromSeconds(5));
        Assert.IsFalse(shell.Send("echo after-close\r"));
    }

    sealed class TemporaryDirectory : IDisposable
    {
        readonly DirectoryInfo directory = Directory.CreateTempSubdirectory();
        public string Path => directory.FullName;
        public void Dispose() => directory.Delete(recursive: true);
    }
}
