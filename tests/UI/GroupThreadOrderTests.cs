using Fuju;
using Fuju.Platform;
using Fuju.Testing;
using Tcode.Host;
using static Fuju.UI;

namespace Tcode.Tests;

[TestClass, DoNotParallelize]
public sealed class GroupThreadOrderTests
{
    [TestMethod]
    public Task MovingIdenticallyNamedPinsAcrossPairedHostsKeepsBothOwners() =>
        PairedHosts.RunAsync(async (hosts, ids) =>
        {
            for (var i = 0; i < hosts.Length; i++)
            {
                await hosts[i].InvokeAsync(HostPeer.Local, "command", "rename_session",
                    new() { ["session_id"] = "review", ["title"] = "Day trip" });
                await hosts[i].InvokeAsync(HostPeer.Local, "command", "pin_session",
                    new() { ["session_id"] = "review", ["order_key"] = i == 0 ? "b" : "n" });
            }
            Exercise(hosts, ids);
        }, async paths =>
        {
            var offline = new HostOptions(WebEnabled: false, RemoteEnabled: false, StartChecks: false);
            await using var studio = await ApplicationHost.OpenAsync(paths[0], options: offline);
            await using var laptop = await ApplicationHost.OpenAsync(paths[1], options: offline);
            var first = studio.Session("review").Meta;
            var second = laptop.Session("review").Meta;
            Assert.IsTrue(string.CompareOrdinal((string?)first["pin_order"], "n") > 0);
            Assert.AreEqual("n", (string?)second["pin_order"]);
            await studio.InvokeAsync(HostPeer.Local, "command", "settle_session", new() { ["session_id"] = "review" });
            await laptop.InvokeAsync(HostPeer.Local, "command", "unpin_session", new() { ["session_id"] = "review" });
            Assert.IsNotNull(first["settled_at"]);
            Assert.IsNull(second["settled_at"]);
            Assert.IsNull(first["pinned_at"]);
            Assert.IsNull(second["pinned_at"]);
        });

    private static void Exercise(HostRuntime[] hosts, string[] ids)
    {
        var limit = TimeSpan.FromSeconds(30);
        var views = new Workspace[2];
        for (int i = 0; i < hosts.Length; i++)
        {
            int index = i;
            views[i] = new Workspace(ids[i], () => { }, () => index == 0, () => true)
            {
                ProjectPickerHosts = () => views,
                HostLabel = () => index == 0 ? "Studio" : "Laptop"
            };
        }
        using var app = UITest.Mount(() => Row(
            Column(For(() => Workspace.OrderedGroupThreads(views, ""), row => row.Host + "/" + row.Id, row =>
            {
                int index = Array.IndexOf(ids, row.Host);
                return views[index].GroupThreadRow(row.Id, views[index].HostLabel!(), () => { }).TestId("peer-" + index);
            })).Width(280).AlignItems(Align.Stretch), Stack(views[0], views[1].Visible(() => false))
                .AlignItems(Align.Stretch).Grow()).AlignItems(Align.Stretch), new Size(1200, 800));
        try
        {
            string? Pin(int index) => (string?)views[index].GroupThreads("Day trip").FirstOrDefault()?["pin_order"];
            Node RowAt(int index) => app.FindByTestId("peer-" + index);
            app.RunUntil(() => Pin(0) == "b" && Pin(1) == "n", limit);
            app.RunUntilIdle();
            Assert.IsTrue(RowAt(0).BoundsInWindow.Y < RowAt(1).BoundsInWindow.Y);
            Assert.AreEqual(DragEffects.Move, app.DragAndDrop(RowAt(0), RowAt(1)));
            app.RunUntil(() => string.CompareOrdinal(Pin(0), "n") > 0, limit);
            app.RunUntilIdle();
            Assert.AreEqual("n", Pin(1));
            Assert.IsTrue(RowAt(0).BoundsInWindow.Y > RowAt(1).BoundsInWindow.Y);
            for (int i = 0; i < hosts.Length; i++)
            {
                int index = i;
                string? key = app.Await(hosts[i].OnHostAsync(() => (string?)hosts[index].Session("review").Meta["pin_order"]), limit);
                Assert.AreEqual(Pin(i), key);
            }
        }
        finally
        {
            app.Await(Task.WhenAll(views.Select(view => view.ShutDownForQuit())), limit);
        }
    }
}
