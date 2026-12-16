using System.Text.Json.Nodes;
using Fuju;
using Fuju.Testing;
using Tcode.Host;

namespace Tcode.Tests;

[TestClass]
[DoNotParallelize]
public sealed class HostingFormsTests
{
    [TestMethod]
    public async Task ADeviceArrivalDuringAnInvitationPressLeavesPairingUsable()
    {
        var directory = Directory.CreateTempSubdirectory("tcode-pairing-press-");
        string? previous = Environment.GetEnvironmentVariable("TCODE_DATA_DIR");
        try
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", directory.FullName);
            File.WriteAllText(Path.Combine(directory.FullName, "mobile.json"), """{"language":"en"}""");
            File.WriteAllText(Path.Combine(directory.FullName, "settings.json"),
                """{"remote_hosting_enabled":true,"traverse":{"mode":"off"}}""");
            await using var host = await ApplicationHost.OpenAsync(directory.FullName, options: new(Port: 0, Advertise: false));
            await using var endpoint = new LocalEndpoint(host);
            using var app = UITest.Mount(() => new Machines(), new Size(1240, 960));
            var workspace = app.Find<Workspace>();
            void WaitFor(Func<bool> ready) => app.RunUntil(ready, TimeSpan.FromSeconds(20));
            bool Shows(string text) => app.FindAllContainingText(text).Any(node => node.Content.Contains(text, StringComparison.Ordinal));
            void Click(string label) => app.Click(app.FindByLabel(label));
            try
            {
                WaitFor(() => workspace.Online);
                Click("Settings");
                WaitFor(() => Shows("Remote"));
                Click("Remote");
                WaitFor(() => Shows("New invitation"));
                var limit = TimeSpan.FromSeconds(20);
                var state = app.Await(host.InvokeAsync(HostPeer.Local, "query", "hosting",
                    new JsonObject { ["action"] = Wire.Tag("state") }), limit)["content"]!.AsObject();
                state["devices"] = new JsonArray(new JsonObject { ["id"] = "phone", ["name"] = "Station phone" });
                var button = app.FindByLabel("New invitation").BoundsInWindow;
                var point = new Point(button.X + button.Width / 2, button.Y + button.Height / 2);
                app.Window.Move(point);
                app.Window.Down(point);
                app.RunUntilIdle();
                app.Await(host.OnHostAsync(() => host.Publish("hosting", Wire.Tag("hosting_replaced", state.DeepClone()))), limit);
                WaitFor(() => Shows("Station phone"));
                app.Window.Up(point);
                app.RunUntilIdle();
                WaitFor(() => Shows("Expires in "));
                StringAssert.Contains(((TextEditorNode)app.FindByLabel("INVITATION")).Text, "traverse=off");
            }
            finally { app.Await(workspace.ShutDownForQuit(), TimeSpan.FromSeconds(30)); }
        }
        finally
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", previous);
            directory.Delete(recursive: true);
        }
    }

    [TestMethod]
    public async Task GroupAndSpaceFormsPreserveEditsAndReflectTheHostResult()
    {
        var directory = Directory.CreateTempSubdirectory("tcode-hosting-forms-");
        string? previous = Environment.GetEnvironmentVariable("TCODE_DATA_DIR");
        try
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", directory.FullName);
            File.WriteAllText(Path.Combine(directory.FullName, "mobile.json"), """{"language":"en"}""");
            File.WriteAllText(Path.Combine(directory.FullName, "settings.json"),
                """{"remote_hosting_enabled":true,"remote_host_name":"Field Notes","traverse":{"sources":[{"kind":"official","enabled":false}]}}""");
            await using var host = await ApplicationHost.OpenAsync(directory.FullName, options: new(Port: 0, Advertise: false));
            await using var endpoint = new LocalEndpoint(host);
            using var app = UITest.Mount(() => new Machines(), new Size(1200, 844));
            var workspace = app.Find<Workspace>();
            void WaitFor(Func<bool> ready) => app.RunUntil(ready, TimeSpan.FromSeconds(20));
            bool Shows(string text) => app.FindAllContainingText(text).Any(node => node.Content.Contains(text, StringComparison.Ordinal));
            void Click(string label) => app.Click(app.FindByLabel(label));
            try
            {
                WaitFor(() => workspace.Online);
                Click("Settings");
                WaitFor(() => Shows("Machine group"));
                Click("Machine group");
                WaitFor(() => Shows("Join group"));
                Click("Create group");
                WaitFor(() => Shows("No devices are paired"));
                Assert.IsTrue(Shows("The Tcode client on this machine will join the group."));
                app.Press(Key.Enter);
                Assert.IsTrue(Shows("Create a machine group"));
                app.Press(Key.Escape);

                Click("Join group");
                WaitFor(() => Shows("Machine's IP address"));
                app.Type("invalid-disposable-invitation");
                app.Press(Key.Enter);
                WaitFor(() => Shows("That is not the invitation of a machine in a group."));
                Assert.IsTrue(Shows("Join a machine group"));
                app.Press(Key.Escape);

                Click("Shared spaces");
                WaitFor(() => Shows("New space"));
                var openSpace = app.FindByLabel("New space");
                app.Click(openSpace);
                WaitFor(() => app.FindByLabel("Space name").IsFocused && Shows("Members run commands with Field Notes"));
                app.Type("Notebook Space");
                var updated = app.Await(workspace.SendCommand("patch_settings", new()
                {
                    ["patch"] = new System.Text.Json.Nodes.JsonObject { ["type"] = "remote_host_name", ["content"] = "Renamed notebook" }
                }));
                Assert.AreEqual("unit", updated?["type"]?.ToString());
                WaitFor(() => !openSpace.IsMounted);
                Assert.AreEqual("Notebook Space", ((TextEditorNode)app.FindByLabel("Space name")).Text);
                app.Press(Key.Enter);
                WaitFor(() => Shows("Delete space") && Shows("Notebook Space"));
                Click("Done");
                WaitFor(() => !Shows("Delete space") && Shows("0 projects"));
                Click("Notebook Space");
                WaitFor(() => Shows("Delete space"));
                Click("Done");

                Click("Machine group");
                WaitFor(() => Shows("Create group"));
                Click("Create group");
                WaitFor(() => Shows("No devices are paired"));
                app.Type("Notebook Team");
                app.Press(Key.Enter);
                WaitFor(() => Shows("Notebook Team") && Shows("Leave group"));
                Assert.IsTrue(Shows("1 machine"));
                Click("Leave group");
                WaitFor(() => Shows("Leave «Notebook Team»?"));
                app.Press(Key.Escape);
                WaitFor(() => !Shows("Leave «Notebook Team»?") && Shows("Notebook Team"));
                Click("Remote");
                WaitFor(() => Shows("New invitation"));
                Click("New invitation");
                WaitFor(() => Shows("Expires in ") && Shows("joins «Notebook Team»"));
                string Invite() => ((TextEditorNode)app.FindByLabel("INVITATION")).Text;
                var first = Invite();
                StringAssert.StartsWith(first, "tcode://");
                Assert.IsTrue(Shows("Copy invitation link"));
                Click("New invitation");
                WaitFor(() => Invite() != first);
                StringAssert.StartsWith(Invite(), "tcode://");
            }
            finally { app.Await(workspace.ShutDownForQuit(), TimeSpan.FromSeconds(30)); }
        }
        finally
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", previous);
            directory.Delete(recursive: true);
        }
    }
}
