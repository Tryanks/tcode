using System.Text.Json.Nodes;
using Fuju;
using Fuju.Accessibility;
using Fuju.Platform;
using Fuju.Testing;
using Tcode.Host;

namespace Tcode.Tests;

[TestClass, DoNotParallelize]
public sealed class GroupPaneTests
{
    private static readonly TimeSpan Limit = TimeSpan.FromSeconds(30);

    private static async Task JoinGroup(HostRuntime[] hosts, string[] ids)
    {
        using var stop = new CancellationTokenSource(Limit);
        async Task<JsonNode> Hosting(HostRuntime host, JsonObject action) =>
            (await host.InvokeAsync(HostPeer.Local, "query", "hosting", new() { ["action"] = action }, stop.Token))["content"]!;
        await Hosting(hosts[0], Wire.Tag("group", Wire.Tag("create", new JsonObject { ["name"] = "Rail" })));
        string link = (string)(await Hosting(hosts[0], Wire.Tag("new_invitation")))["invite"]!;
        await Hosting(hosts[1], Wire.Tag("group", Wire.Tag("join",
            new JsonObject { ["link"] = link, ["address"] = "127.0.0.1" })));
        Assert.AreEqual(ids[0], await PairedHosts.Pair(hosts[0]));
        var file = Path.Join(Environment.GetEnvironmentVariable("TCODE_DATA_DIR"), "hosts.json");
        var rows = JsonNode.Parse(File.ReadAllText(file))!.AsArray();
        var group = rows.Single(h => (string?)h?["host_id"] == ids[0])!["group_id"]!.ToString();
        Assert.IsTrue(rows.All(h => (string?)h?["group_id"] == group));
        DevicePreferences.Save(new JsonObject
        {
            ["scope"] = new JsonObject { ["kind"] = "group", ["group_id"] = group }
        }, "workspace");
        DevicePreferences.LastHost = ids[0];
    }

    private static Node? Row(UITest app, string title)
    {
        foreach (var text in app.FindAll<TextNode>().Where(t => t.Content == title))
            for (Node? n = text; n != null; n = n.Parent)
                if (n.TestIdentifier == "thread-review") return n;
        return null;
    }

    [TestMethod]
    public Task DraggingIdenticalIdsAcrossHostsRoutesTheDraftToEachOwner() => PairedHosts.RunAsync(async (hosts, ids) =>
    {
        await JoinGroup(hosts, ids);
        var machines = new Machines();
        using var app = UITest.Mount(() => machines, new Size(1400, 880));
        static bool Shown(Node row)
        {
            for (Node? n = row; n != null; n = n.Parent)
                if (!n.IsVisible) return false;
            return row.BoundsInWindow.Width > 0;
        }
        T[] Visible<T>(string key) where T : Node =>
            app.FindAll<T>().Where(n => n.TestIdentifier == key && Shown(n))
                .OrderBy(n => n.BoundsInWindow.X).ToArray();
        Node[] Both() => Visible<Node>("pane-content-0");
        bool HasHeader(string label) => Visible<TextNode>("header-thread-title").Any(t => t.Content == label);
        try
        {
            app.RunUntil(() => Row(app, "Studio") != null && Row(app, "Laptop") != null, Limit);
            app.Click(Row(app, "Studio")!);
            app.RunUntil(() => HasHeader("Studio"), Limit);
            app.RunUntilIdle();
            var area = Both().Single().BoundsInWindow;
            PaneDropTests.DragTo(app, Row(app, "Laptop")!, area, .95f, .5f, DragEffects.Move);
            app.RunUntil(() => HasHeader("Studio") && HasHeader("Laptop") && Both().Length == 2, Limit);
            var left = Both()[0].BoundsInWindow;
            var right = Both()[1].BoundsInWindow;
            Assert.AreEqual(area.Width, left.Width + right.Width, 2);
            Assert.AreEqual(left.Right, right.X, 2);
            Assert.AreEqual("Studio", Visible<TextNode>("header-thread-title")[0].Content);
            Assert.AreEqual(ids[1], machines.Selected);
            var input = "message-input";
            app.RunUntil(() => Visible<TextEditorNode>(input).Length == 2, Limit);
            app.Click(Visible<TextEditorNode>(input)[0]);
            app.Type("Tickets");
            app.Click(Visible<TextEditorNode>(input)[1]);
            app.Type("Seat 39");
            app.RunUntil(() => Visible<TextEditorNode>(input).Select(n => n.Text).SequenceEqual(["Tickets", "Seat 39"]), Limit);
            app.Window.Resize(new Size(820, 780), 1);
            app.Window.Frame();
            app.RunUntil(() => Visible<TextEditorNode>(input).Length == 1, Limit);
            Assert.AreEqual("Seat 39", Visible<TextEditorNode>(input)[0].Text);
            app.Window.Resize(new Size(1400, 880), 1);
            app.Window.Frame();
            app.RunUntil(() => Visible<TextEditorNode>(input).Select(n => n.Text).SequenceEqual(["Tickets", "Seat 39"]), Limit);
            var leftView = app.FindAll<Workspace>().Single(w => w.HostId == ids[0]);
            var rightView = app.FindAll<Workspace>().Single(w => w.HostId == ids[1]);
            leftView.UpdateVisibility(AppState.Background);
            Assert.IsFalse(leftView.Online);
            Assert.IsTrue(rightView.Online);
            app.Await(rightView.SendCommand("set_follow_up",
                new() { ["session_id"] = "review", ["on"] = true, ["note"] = "Still connected" }), Limit);
            Assert.IsNull(app.Await(hosts[0].OnHostAsync(() => hosts[0].Session("review").Meta["follow_up"]), Limit));
            Assert.AreEqual("Still connected", app.Await(hosts[1].OnHostAsync(() =>
                (string?)hosts[1].Session("review").Meta["follow_up"]?["note"]), Limit));
            Assert.AreEqual(ids[0], app.Await(PairedHosts.Pair(hosts[0]), Limit));
            leftView.PairedAgain();
            leftView.UpdateVisibility(AppState.Active);
            app.RunUntil(() => leftView.Online && leftView.GroupThreads("Studio").Any(), Limit);
            app.RunUntil(() => Visible<TextEditorNode>(input).Select(n => n.Text).SequenceEqual(["Tickets", "Seat 39"]), Limit);
            foreach (var editor in Visible<TextEditorNode>(input))
            {
                Node? n = editor;
                while (n != null && n is not Workspace) n = n.Parent;
                Assert.IsInstanceOfType<Workspace>(n);
                app.Await(((Workspace)n).SendCommand("set_follow_up",
                    new() { ["session_id"] = "review", ["on"] = true, ["note"] = editor.Text }), Limit);
            }
            app.Click(Visible<Node>("pane-menu-0")[0]);
            app.Click(app.FindByRole(SemanticRole.MenuItem, "Focus next pane"));
            app.RunUntil(() => machines.Selected == ids[1], Limit);
            app.Click(Visible<Node>("pane-menu-0")[1]);
            app.Click(app.FindByRole(SemanticRole.MenuItem, "Focus previous pane"));
            app.RunUntil(() => machines.Selected == ids[0], Limit);
            app.Click(Visible<Node>("pane-menu-0")[0]);
            app.Click(app.FindByRole(SemanticRole.MenuItem, "Zoom pane"));
            app.RunUntil(() => HasHeader("Studio") && !HasHeader("Laptop"), Limit);
            app.Click(Visible<Node>("pane-menu-0").Single());
            app.Click(app.FindByRole(SemanticRole.MenuItem, "Restore panes"));
            app.RunUntil(() => HasHeader("Studio") && HasHeader("Laptop"), Limit);
            app.Click(Visible<Node>("pane-menu-0")[0]);
            app.Click(app.FindByRole(SemanticRole.MenuItem, "Close pane"));
            app.RunUntil(() => HasHeader("Laptop") && !HasHeader("Studio"), Limit);
            Assert.AreEqual("Seat 39", Visible<TextEditorNode>(input).Single().Text);
        }
        finally { app.Await(machines.ConfirmQuit(), Limit); }
        for (int i = 0; i < hosts.Length; i++)
        {
            var host = hosts[i];
            var saved = app.Await(host.OnHostAsync(() => (string?)host.Session("review").Meta["follow_up"]?["note"]), Limit);
            Assert.AreEqual(i == 0 ? "Tickets" : "Seat 39", saved);
        }
    });
}
