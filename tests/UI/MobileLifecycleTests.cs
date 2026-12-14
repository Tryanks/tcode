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
    public async Task TwoPairedHostsResumeTheirOwnThreadAndReplayEachPendingWriteOnce()
    {
        var root = Directory.CreateTempSubdirectory("tcode-phone-");
        var previous = Environment.GetEnvironmentVariable("TCODE_DATA_DIR");
        try
        {
            string profile = root.CreateSubdirectory("client").FullName;
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", profile);
            File.WriteAllText(Path.Join(profile, "mobile.json"), """{"language":"en"}""");
            await using var studio = await Open(root, "Studio");
            await using var laptop = await Open(root, "Laptop");
            var ids = new[] { await Pair(studio), await Pair(laptop) };
            Assert.AreNotEqual(ids[0], ids[1]);
            Exercise([studio, laptop], ids);
        }
        finally
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", previous);
            root.Delete(true);
        }
    }

    private static async Task<HostRuntime> Open(DirectoryInfo root, string name)
    {
        string path = root.CreateSubdirectory(name).FullName;
        File.WriteAllText(Path.Combine(path, "sessions.json"), new JsonObject
        {
            ["projects"] = new JsonArray(),
            ["sessions"] = new JsonArray(new JsonObject
            {
                ["id"] = "review", ["provider"] = "codex", ["title"] = name,
                ["cwd"] = path, ["created_at"] = 100, ["updated_at"] = 101
            })
        }.ToJsonString());
        return await ApplicationHost.OpenAsync(path, options: new(Port: 0, RemoteEnabled: true,
            Advertise: false, Name: name, Traverse: []));
    }

    private static async Task<string> Pair(HostRuntime host)
    {
        var answer = await host.InvokeAsync(HostPeer.Local, "query", "hosting",
            new JsonObject { ["action"] = Wire.Tag("new_invitation") });
        return await Connection.PairAsync(answer["content"]!["invite"]!.GetValue<string>(), "127.0.0.1");
    }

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
