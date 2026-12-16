using System.Text.Json.Nodes;
using Fuju;
using Fuju.Platform;
using Fuju.Testing;

namespace Tcode.Tests;

[TestClass]
[DoNotParallelize]
public sealed class TerminalDockIntegrationTests
{
    [TestMethod]
    public async Task TerminalDockCommitsCompositionPastesAndSplitsARealShell()
    {
        var root = Directory.CreateTempSubdirectory("tcode-terminal-ui-");
        var previous = Environment.GetEnvironmentVariable("TCODE_DATA_DIR");
        var timeout = TimeSpan.FromSeconds(30);
        try
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", root.FullName);
            string path = root.CreateSubdirectory("project").FullName;
            await File.WriteAllTextAsync(Path.Join(root.FullName, "mobile.json"),
                """{"language":"en","sidebar_layout":"grouped","navigation":{"panel":"terminal"}}""");
            string projectId;
            await using (var host = new Connection())
            {
                using var deadline = new CancellationTokenSource(timeout);
                await host.StartAsync(null, _ => { }, _ => { });
                var project = await host.RequestAsync("command", "create_project", new JsonObject { ["root"] = path }, deadline.Token);
                projectId = (string)project!["content"]!;
            }
            using var app = UITest.Mount(() => new Machines(), new Size(1300, 870));
            var workspace = app.Find<Workspace>();
            Node[] Find(string prefix) => app.FindAll<Node>().Where(n =>
                n.TestIdentifier?.StartsWith(prefix, StringComparison.Ordinal) == true).ToArray();
            void Wait(Func<bool> ready, [System.Runtime.CompilerServices.CallerArgumentExpression(nameof(ready))] string? step = null)
            {
                try { app.RunUntil(ready, timeout); }
                catch (UITestException error)
                {
                    Assert.Fail($"{step} failed. {error.Message}. Page={workspace.Page}, error={workspace.Error}. " +
                        string.Join(' ', Find("terminal-").Select(n => n.TestIdentifier)));
                }
            }
            void Click(string name)
            {
                Point center = default;
                Wait(() =>
                {
                    var target = Find(name).SingleOrDefault(n => n.TestIdentifier == name);
                    if (target is not { IsMounted: true }) return false;
                    center = UITest.CenterOf(target);
                    for (var hit = app.Host.HitTest(center); hit != null; hit = hit.Parent)
                        if (hit == target) return true;
                    return false;
                }, $"click {name}");
                app.Window.Click(center);
                app.RunUntilIdle();
            }
            string PaneId(string? except = null) => Find("terminal-grid-")
                .Select(n => n.TestIdentifier!["terminal-grid-".Length..]).Single(id => id != except);
            bool Written(string file, string expected)
            {
                string output = Path.Join(path, file);
                // Windows creates the directory entry before the shell releases
                // its redirection handle. Poll again only on sharing violations.
                try { return File.Exists(output) && File.ReadAllText(output).Trim() == expected; }
                catch (IOException error) when (OperatingSystem.IsWindows() && (error.HResult & 0xffff) == 32)
                {
                    return false;
                }
            }
            try
            {
                Click("new-in-project-" + projectId);
                Wait(() => Find("message-input").Length > 0);
                Click("toggle-terminal-dock");
                Wait(() => Find("terminal-grid-").Length == 1);
                string original = PaneId();
                Click($"terminal-grid-{original}");
                Wait(() => app.Window.TextInput.IsActive);
                app.Commit("echo ");
                string word = OperatingSystem.IsWindows() ? "commit" : "中文";
                app.Window.CompositionStart();
                app.Window.CompositionUpdate("provisional", 2, 0);
                app.Window.Type(word);
                app.Window.CompositionEnd();
                app.Type(" > ime.txt");
                app.Press(Key.Enter);
                Wait(() => Written("ime.txt", word));
                app.Platform.TestClipboard.Text = "echo pasted > paste.txt";
                var shortcut = OperatingSystem.IsMacOS() ? KeyModifiers.Meta : KeyModifiers.Control | KeyModifiers.Shift;
                app.Press(Key.FromCodePoint('v'), shortcut);
                app.Press(Key.Enter);
                Wait(() => Written("paste.txt", "pasted"));
                Wait(() =>
                {
                    app.Window.Events.OnTextCommand(TextCommand.SelectAll, false);
                    app.Window.Events.OnTextCommand(TextCommand.Copy, false);
                    return app.Platform.TestClipboard.Text?.Contains("ime.txt") == true &&
                        app.Platform.TestClipboard.Text.Contains("paste.txt");
                });
                app.Platform.TestClipboard.Text = "";
                Assert.IsTrue(app.Window.Events.OnTextCommand(TextCommand.SelectAll, false));
                app.Press(Key.FromCodePoint('c'), shortcut);
                Assert.Contains("paste.txt", app.Platform.TestClipboard.Text);
                Click("terminal-split-horizontal");
                Wait(() => Find("terminal-grid-").Length == 2);
                var halves = Find("terminal-grid-").Select(n => n.BoundsInWindow).OrderBy(r => r.X).ToArray();
                Assert.IsTrue(halves[0].Width > 100 && halves[1].Width > 100 && halves[0].X + halves[0].Width <= halves[1].X);
                Assert.IsTrue(halves.All(r => r.Height > 30), $"Split panel bounds: {halves[0]}, {halves[1]}");
                string horizontal = PaneId(original);
                Click($"terminal-grid-{horizontal}");
                app.Commit("echo split > split.txt");
                app.Press(Key.Enter);
                Wait(() => Written("split.txt", "split"));
                Click($"terminal-close-{horizontal}");
                Wait(() => Find("terminal-grid-").Length == 1);
                Click("terminal-split-vertical");
                Wait(() => Find("terminal-grid-").Length == 2);
                var stacked = Find("terminal-grid-").Select(n => n.BoundsInWindow).OrderBy(r => r.Y).ToArray();
                Assert.IsTrue(stacked[0].Height > 30 && stacked[1].Height > 30 && stacked[0].Y + stacked[0].Height <= stacked[1].Y);
                string vertical = PaneId(original);
                Click($"terminal-tab-{original}");
                Wait(() => app.FocusedNode?.TestIdentifier == $"terminal-{original}");
                app.Commit("echo first > first.txt");
                app.Press(Key.Enter);
                Wait(() => Written("first.txt", "first"));
                Click($"terminal-close-{vertical}");
                Wait(() => Find("terminal-grid-").Length == 1);
                app.Window.Resize(new Size(460, 790), 1);
                app.Window.SetKeyboardInsets(new Edges(0, 0, 0, 180));
                Wait(() => Find("terminal-grid-").Single().BoundsInWindow.Width < 460);
                Click($"terminal-grid-{original}");
                Wait(() => Find("terminal-special-keys").Length == 1);
                Click("terminal-key-control");
                Assert.IsTrue(app.Window.TextInput.IsActive);
                Assert.AreEqual(1, Find("terminal-special-keys").Length);
                Assert.IsTrue(app.Press(Key.FromCodePoint(OperatingSystem.IsWindows() ? 'c' : 'u')), "Sticky Ctrl did not consume the first key.");
                app.Commit("echo one > once.txt");
                app.Press(Key.Enter);
                Wait(() => Written("once.txt", "one"));
                Assert.IsTrue(app.Focus("message-input"));
                Wait(() => Find("terminal-special-keys").Length == 0);
                Assert.IsEmpty(workspace.Error, workspace.Error);
            }
            finally { app.Await(workspace.ShutDownForQuit(), timeout); }
        }
        finally
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", previous);
            root.Delete(true);
        }
    }
}
