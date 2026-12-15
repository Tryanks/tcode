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
            string Share(string label)
            {
                string id = (string)Change("create", new() { ["name"] = label })["created_space_id"]!;
                Change("set_projects", new() { ["id"] = id, ["project_ids"] = new JsonArray("notes") });
                return id;
            }
            try
            {
                Wait(() => Has("thread-now") && Has("thread-pin") && Settled());
                var first = Share("Readers");
                var second = Share("Writers");
                Change("set_hidden_from_threads", new() { ["id"] = first, ["hidden"] = true });
                Wait(() => !Has("thread-now") && !Has("thread-pin") && !Settled());
                Assert.IsNotEmpty(app.FindAllContainingText("Threads of projects a space hides are listed by project."));
                var member = app.Await(host.InvokeAsync(HostPeer.Local, "subscribe", "space_index",
                    new() { ["space_id"] = first }), limit);
                StringAssert.Contains(member.ToJsonString(), "Page layout");
                DevicePreferences.Save(JsonValue.Create("grouped"), "sidebar_layout");
                Wait(() => Has("thread-now") && Has("thread-pin") && Settled() && Has("project-shared-notes"));
                app.Click(app.FindByLabel("Settled 1"));
                Wait(() => Has("thread-saved"));
                Change("rename", new() { ["id"] = second, ["name"] = "Editors" });
                Wait(() => app.FindAllAccessible(SemanticRole.Button).Any(n => n.Description == "Shared in Readers, Editors"));
                Change("set_projects", new() { ["id"] = first, ["project_ids"] = new JsonArray() });
                Wait(() => app.FindAllAccessible(SemanticRole.Button).Any(n => n.Description == "Shared in Editors"));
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
