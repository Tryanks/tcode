using System.Text.Json.Nodes;
using Fuju;
using Fuju.Accessibility;
using Fuju.Testing;
using Tcode.Host;

namespace Tcode.Tests;

[TestClass, DoNotParallelize]
public sealed class SharedProjectVisibilityTests
{
    [TestMethod]
    public async Task HiddenSpacesRemoveThreadsFromTheCombinedListButKeepBothProjectShelvesAndMembership()
    {
        var root = Directory.CreateTempSubdirectory("tcode-shared-projects-");
        var previous = Environment.GetEnvironmentVariable("TCODE_DATA_DIR");
        try
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", root.FullName);
            File.WriteAllText(Path.Join(root.FullName, "mobile.json"), """{"language":"en","sidebar_layout":"flat"}""");
            File.WriteAllText(Path.Join(root.FullName, "settings.json"),
                """{"remote_hosting_enabled":true,"remote_host_name":"Notebook","traverse":{"mode":"off"}}""");
            var notes = root.CreateSubdirectory("notes").FullName;
            JsonObject Row(string id, string title) => new()
            {
                ["id"] = id, ["title"] = title, ["project_id"] = "notes", ["provider"] = "codex",
                ["cwd"] = notes, ["created_at"] = 100, ["updated_at"] = 101
            };
            var held = Row("saved", "Binding review");
            held["settled_override"] = "settled";
            held["settled_at"] = 102;
            var pinned = Row("pin", "Book list");
            pinned["pinned_at"] = 103;
            var original = new JsonObject
            {
                ["projects"] = new JsonArray(new JsonObject
                {
                    ["id"] = "notes", ["name"] = "Notes", ["root"] = notes, ["created_at"] = 100
                }),
                ["sessions"] = new JsonArray(held, pinned, Row("now", "Page layout"))
            };
            File.WriteAllText(Path.Join(root.FullName, "sessions.json"), original.ToJsonString());
            await using var host = await ApplicationHost.OpenAsync(root.FullName,
                options: new(Port: 0, RemoteEnabled: true, Advertise: false, Traverse: []));
            await using var endpoint = new LocalEndpoint(host);
            await using var reader = new Remote.RemoteClient(root.CreateSubdirectory("reader").FullName);
            using var app = UITest.Mount(() => new Machines(), new Size(1200, 800));
            var workspace = app.Find<Workspace>();
            TimeSpan limit = TimeSpan.FromSeconds(20);
            void Wait(Func<bool> ready) => app.RunUntil(ready, limit);
            bool Has(string key) => app.TryFind(n => n.TestIdentifier == key) != null;
            bool Settled() => app.FindAllAccessible(SemanticRole.Button).Any(node => node.Name == "Settled 1");
            JsonNode Change(string command, JsonObject body)
            {
                var action = Wire.Tag("spaces", Wire.Tag(command, body));
                return app.Await(host.InvokeAsync(HostPeer.Local, "query", "hosting", new() { ["action"] = action }), limit)["content"]!;
            }
            void ProjectAction(string label)
            {
                app.RightClick(app.FindByLabel("Project Notes"));
                Wait(() => app.TryFind(n => n is TextNode text && text.Content == label && n.IsMounted &&
                    n.IsVisible && n.BoundsInWindow.Width > 0) != null);
                if (label == "New space and share…")
                {
                    var reply = app.Await(workspace.SendCommand("rename_session", new()
                        { ["session_id"] = "now", ["title"] = "New layout" }), limit);
                    Assert.AreEqual("unit", (string?)reply?["type"]);
                    Wait(() => workspace.GroupThreads("New layout").Any());
                }
                app.Click(app.FindByText(label));
            }
            try
            {
                Wait(() => Has("thread-now") && Has("thread-pin") && Settled());
                DevicePreferences.Save(JsonValue.Create("grouped"), "sidebar_layout");
                Wait(() => workspace.CanManageHosting && Has("new-in-project-notes"));
                ProjectAction("New space and share…");
                Wait(() => app.FindAllContainingText("Members run commands with Notebook").Any() &&
                    app.FindByLabel("Space name").IsFocused);
                app.Type("Readers");
                app.Press(Key.Enter);
                Wait(() => Has("invitation-qr") && app.FindAllContainingText("they will see «Notes»").Any());
                app.Click(app.FindByLabel("Copy link"));
                Wait(() => app.Platform.TestClipboard.Text?.StartsWith("tcode://", StringComparison.Ordinal) == true);
                var firstLink = app.Platform.TestClipboard.Text!;
                Assert.IsTrue(PairLinks.CanPair(firstLink));
                var first = System.Web.HttpUtility.ParseQueryString(new Uri(firstLink).Query)["space"]!;
                var qr = app.FindByTestId("invitation-qr");
                app.Click(app.FindByLabel("Regenerate link"));
                Wait(() => !qr.IsMounted && Has("invitation-qr"));
                app.Click(app.FindByLabel("Copy link"));
                Wait(() => app.Platform.TestClipboard.Text != firstLink);
                Assert.AreEqual(first, (string?)app.Await(reader.PairAsync(app.Platform.TestClipboard.Text!, "127.0.0.1"), limit)["space_id"]);
                app.Click(app.FindByLabel("Done"));
                Wait(() => !Has("invitation-qr") && Has("project-shared-notes"));
                var oldBadge = app.FindByTestId("project-shared-notes");
                var second = (string)Change("create", new() { ["name"] = "Writers" })["created_space_id"]!;
                Wait(() => !oldBadge.IsMounted && Has("project-shared-notes"));
                ProjectAction("Share to «Writers»");
                Wait(() => app.FindAllAccessible(SemanticRole.Button).Any(n => n.Description == "Shared in Readers, Writers"));
                DevicePreferences.Save(JsonValue.Create("flat"), "sidebar_layout");
                Wait(() => !Has("project-shared-notes") && Has("thread-now"));
                Change("set_hidden_from_threads", new() { ["id"] = first, ["hidden"] = true });
                Wait(() => !Has("thread-now") && !Has("thread-pin") && !Settled());
                Assert.IsNotEmpty(app.FindAllContainingText("Threads of projects a space hides are listed by project."));
                var member = app.Await(host.InvokeAsync(HostPeer.Local, "subscribe", "space_index",
                    new() { ["space_id"] = first }), limit);
                StringAssert.Contains(member.ToJsonString(), "New layout");
                DevicePreferences.Save(JsonValue.Create("grouped"), "sidebar_layout");
                Wait(() => Has("thread-now") && Has("thread-pin") && Settled() && Has("project-shared-notes"));
                app.Click(app.FindByLabel("Settled 1"));
                Wait(() => Has("thread-saved"));
                Change("rename", new() { ["id"] = second, ["name"] = "Editors" });
                Wait(() => app.FindAllAccessible(SemanticRole.Button).Any(n => n.Description == "Shared in Readers, Editors"));
                Assert.IsTrue(Has("thread-saved"));
                ProjectAction("Share to «Readers»");
                Wait(() => app.FindAllAccessible(SemanticRole.Button).Any(n => n.Description == "Shared in Editors"));
                Assert.IsTrue(Has("thread-saved"));
                DevicePreferences.Save(JsonValue.Create("flat"), "sidebar_layout");
                Wait(() => !Has("project-shared-notes") && Has("thread-pin") && Settled());
                Change("delete", new() { ["id"] = first });
                Change("set_hidden_from_threads", new() { ["id"] = second, ["hidden"] = true });
                Wait(() => !Has("thread-now") && !Has("thread-pin") && !Settled());
                Change("delete", new() { ["id"] = second });
                Wait(() => Has("thread-now") && Has("thread-pin") && Settled());
                Assert.IsEmpty(workspace.Error, workspace.Error);
            }
            finally { app.Await(workspace.ShutDownForQuit(), limit); }
        }
        finally
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", previous);
            root.Delete(true);
        }
    }
}
