using System.Text.Json.Nodes;
using Fuju;
using Fuju.Testing;
using Tcode.Host;
using static Fuju.UI;

namespace Tcode.Tests;

[TestClass, DoNotParallelize]
public sealed class CommandPaletteTests
{
    private static readonly TimeSpan Limit = TimeSpan.FromSeconds(30);

    [TestMethod]
    public Task WindowShortcutOpensTheSelectedMachineWhenNoEditorHasFocus() => PairedHosts.Run((_, ids) =>
    {
        var machines = new Machines(["Tcode", "--connect", ids[0]]);
        var margin = Row().Height(24);
        using var app = UITest.Mount(() => Column(margin, machines.Grow()).AlignItems(Align.Stretch), new Size(1200, 800));
        try
        {
            app.RunUntil(() => app.FindAll<Workspace>().Any(w => w.GroupThreads("Studio").Any()), Limit);
            var selected = app.FindAll<Workspace>().Single(w => w.HostId == ids[0]);
            app.Click(margin);
            Assert.IsNull(app.FocusedNode);
            Assert.IsTrue(app.PressShortcut('k'));
            app.RunUntil(() => selected.Page == "palette", Limit);
            Assert.IsTrue(app.FindAll<Workspace>().All(w => w == selected || w.Page != "palette"));
            app.Press(Key.Escape);
            Assert.AreNotEqual("palette", selected.Page);
            app.Click(margin);
            Assert.IsNull(app.FocusedNode);
            Assert.IsTrue(app.PressShortcut('1'));
            app.RunUntil(() => app.FindAll<TextNode>().Any(n =>
                n.TestIdentifier == "header-thread-title" && n.Content == "Studio"), Limit);
        }
        finally { app.Await(machines.ConfirmQuit(), Limit); }
    });

    [TestMethod]
    public void SplittingFromThePaletteStartsADraftInTheNewPane()
    {
        using var ui = new ThreadSidebar(new Size(1840, 950));
        ui.Ready();
        ui.Open("a", "North");
        var app = ui.App;
        app.Click("sidebar-search");
        ui.Wait(() => ui.Has("palette-query"));
        app.Type("Split right");
        app.Press(Key.Enter);
        ui.Wait(() => ui.Has("pane-content-1") &&
            app.Within("pane-content-1").TryFind(n => n.TestIdentifier == "message-input") != null);
        app.Click(app.Within("pane-content-1").FindByTestId("message-input"));
        app.Type("north by rail");
        ui.Wait(() => ui.Shell.GroupThreads("").Any(s => (string?)s["draft_text"] == "north by rail" &&
            (string?)s["project_id"] == "notes"));
        Assert.IsTrue(ui.Title("North"));
    }

    [TestMethod]
    public void EscapeReturnsToTheThreadAfterOpeningSettingsFromThePalette()
    {
        using var ui = new ThreadSidebar();
        ui.Ready();
        ui.Open("a", "North");
        var app = ui.App;
        app.Click("sidebar-search");
        ui.Wait(() => ui.Has("palette-query"));
        app.Type("Open settings");
        app.Press(Key.Enter);
        ui.Wait(() => ui.Shell.Page == "settings");
        app.RunUntilIdle();
        app.Press(Key.Escape);
        Assert.AreNotEqual("settings", ui.Shell.Page);
        ui.Wait(() => ui.Title("North"));
    }

    [TestMethod]
    public Task ADelayedAnswerCannotReplaceANewerQueryOrReopenADismissedPalette() =>
        PairedHosts.Run((hosts, ids) =>
        {
            var host = hosts[0];
            using var pending = new ManualResetEventSlim();
            using var release = new ManualResetEventSlim();
            host.Authorizing += (call, kind) =>
            {
                if (kind == "query" && call.Type == "search_session_content" && (string?)call.Args["query"] == "旧")
                {
                    pending.Set();
                    if (!release.Wait(Limit)) throw new TimeoutException();
                }
            };
            using var app = UITest.Mount(() => new Workspace(ids[0], () => { }), new Size(1200, 800));
            var view = app.Find<Workspace>();
            try
            {
                app.Await(host.OnHostAsync(() =>
                {
                    foreach (string term in new[] { "旧记录", "新记录" })
                        host.Append(host.Session("review"), new(AgentKind.ItemCompleted, new()
                        {
                            ["id"] = term, ["content"] = new JsonObject { ["kind"] = "user_message", ["text"] = term }
                        }));
                    return true;
                }), Limit);
                app.RunUntil(() => view.GroupThreads("").Any(), Limit);
                app.Click("sidebar-search");
                app.RunUntil(() => app.TryFind(n => n.TestIdentifier == "palette-query") != null, Limit);
                var field = (TextEditorNode)app.FindByTestId("palette-query");
                app.Fill(field, "旧");
                app.RunUntil(() => pending.IsSet, Limit);
                app.Fill(field, "新");
                release.Set();
                app.RunUntil(() => app.FindAllContainingText("新记录").Count > 0, Limit);
                Assert.IsEmpty(app.FindAllContainingText("旧记录"));
                app.Press(Key.Escape);
                app.RunUntil(() => view.Page != "palette", Limit);
                app.Click("sidebar-search");
                app.RunUntil(() => app.TryFind(n => n.TestIdentifier == "palette-query") != null, Limit);
                Assert.AreEqual("", ((TextEditorNode)app.FindByTestId("palette-query")).Text);
                Assert.IsEmpty(app.FindAllContainingText("新记录"));
            }
            finally
            {
                release.Set();
                app.Await(view.ShutDownForQuit(), Limit);
            }
        });

    [TestMethod]
    public Task SearchUsesBothMachinesAndOpensTheLastPageAtTheRightHost() =>
        PairedHosts.Run((hosts, ids) =>
        {
            var selected = new Signal<int>(0);
            var views = new Workspace[2];
            var queries = new int[2];
            for (int machine = 0; machine < hosts.Length; machine++)
            {
                int i = machine;
                var host = hosts[i];
                host.Authorizing += (call, kind) =>
                {
                    if (kind == "query" && call.Type == "search_session_content") Interlocked.Increment(ref queries[i]);
                };
                views[i] = new Workspace(ids[i], () => { }, () => selected.Value == i)
                {
                    ProjectPickerHosts = () => views,
                    HostLabel = () => i == 0 ? "Studio" : "Laptop",
                    ActivateForNotification = () => selected.Value = i
                };
            }
            using var app = UITest.Mount(() => Stack(views[0].TestId("studio").Visible(() => selected.Value == 0),
                views[1].Visible(() => selected.Value == 1)).AlignItems(Align.Stretch), new Size(1200, 800));
            try
            {
                for (int i = 0; i < hosts.Length; i++)
                {
                    var host = hosts[i];
                    int count = i == 0 ? 1 : 53;
                    app.Await(host.OnHostAsync(() =>
                    {
                        for (int j = 0; j < count; j++)
                            host.Append(host.Session("review"), new(AgentKind.ItemCompleted, new()
                            {
                                ["id"] = $"note-{j}", ["content"] = new JsonObject
                                {
                                    ["kind"] = "user_message", ["text"] = $"海星-{count}-{j}"
                                }
                            }));
                        return true;
                    }), Limit);
                }
                app.RunUntil(() => views.All(w => w.GroupThreads("").Any()), Limit);
                app.Click(app.Within("studio").FindByTestId("sidebar-search"));
                app.RunUntil(() => app.TryFind(n => n.TestIdentifier == "palette-query") != null, Limit);
                var field = (TextEditorNode)app.FindByTestId("palette-query");
                bool Has(string label) => app.FindAllContainingText(label).Any(n => n.Content == label);
                app.Fill(field, ">海星");
                Assert.IsFalse(Has("海星-1-0"));
                app.Fill(field, "海星");
                app.RunUntil(() => Has("Messages on Studio") && Has("Messages on Laptop") && Has("Show more messages"), Limit);
                Assert.IsTrue(Has("海星-1-0") && Has("海星-53-49"));
                Assert.IsFalse(Has("海星-53-52"));
                app.Press(Key.ArrowUp);
                app.RunUntilIdle();
                Assert.IsTrue(app.FindByTestId("palette-more").BoundsInWindow.Y < 800);
                app.Press(Key.Enter);
                Assert.AreEqual("palette", views[0].Page);
                app.RunUntil(() => Has("海星-53-52") && !Has("Show more messages"), Limit);
                CollectionAssert.AreEqual(new[] { 1, 2 }, queries);
                Assert.AreEqual("palette", views[0].Page);
                app.Press(Key.ArrowDown);
                app.Press(Key.ArrowDown);
                app.Press(Key.Enter);
                app.RunUntil(() => selected.Value == 1 && views[1].Page == "chat" && Has("海星-53-52"), Limit);
                Assert.AreNotEqual("palette", views[0].Page);
                Assert.IsFalse(Has("海星-1-0"));
            }
            finally { app.Await(Task.WhenAll(views.Select(w => w.ShutDownForQuit())), Limit); }
        });
}
