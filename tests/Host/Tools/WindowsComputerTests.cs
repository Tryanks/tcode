using System.Diagnostics;
using System.Text.Json.Nodes;
using Microsoft.VisualStudio.TestTools.UnitTesting;
using Tcode.Host.Computer;

namespace Tcode.Host.Tests;

[TestClass, DoNotParallelize, OSCondition(OperatingSystems.Windows)]
public sealed class WindowsComputerTests
{
    [TestMethod]
    public async Task BackgroundActionsAffectOnlyTheObservedWindowAndRejectReplacedControls()
    {
        using var timeout = new CancellationTokenSource(TimeSpan.FromMinutes(1));
        var token = timeout.Token;
        using var fixture = Process.Start(new ProcessStartInfo(Path.Join(AppContext.BaseDirectory, "Tcode.HarnessFixture.exe"))
        {
            ArgumentList = { "--test-windows" },
            UseShellExecute = false, RedirectStandardInput = true, RedirectStandardOutput = true, CreateNoWindow = true
        })!;
        try
        {
            Assert.AreEqual("ready", await fixture.StandardOutput.ReadLineAsync(token));
            var client = new ComputerSession();
            var options = new ComputerSettings(true, true, false, "never");
            string Run(string tool, JsonObject args)
            {
                var reply = client.Run(tool, args, options, token);
                var text = reply.Content[0]!.AsObject().Required("text");
                Assert.IsFalse(reply.IsError, text);
                return text;
            }
            static JsonObject Header(string text) => JsonNode.Parse(text.Split('\n')[0])!.AsObject();
            string Windows(string filter) => Run("find_roots", new() { ["pid"] = fixture.Id, ["text"] = filter });
            var both = Windows("notes");
            Assert.Contains("Orchard notes", both);
            Assert.Contains("Harbor notes", both);
            string Root(string name) => Windows(name).Split('\n').Single(line => line.Contains(name, StringComparison.Ordinal)).Split(' ')[0];
            string form = Root("Orchard notes");
            string desk = Root("Harbor notes");
            Assert.AreNotEqual(form, desk);

            string Observe(string root)
            {
                var view = Run("observe_ui", new() { ["root"] = root });
                Assert.StartsWith("state_id: ", view);
                return view.Split('\n')[0]["state_id: ".Length..];
            }
            string state = Observe(form);
            string Search(string role)
            {
                string matches = Run("search_ui", new() { ["state_id"] = state, ["role"] = role });
                Assert.Contains("matches: 1 ", matches);
                return matches.Split('\n')[2].Split(' ')[1];
            }
            string field = Search("text_field");
            string ticket = Search("checkbox");
            string Value(string snapshot) => Run("read_text", new() { ["state_id"] = snapshot, ["ref"] = field });
            Assert.Contains("Orchard", Value(state));
            var inspect = Header(Run("inspect_ui", new() { ["state_id"] = state, ["ref"] = ticket }));
            Assert.AreEqual("Ticket", inspect.Required("title"));
            Assert.Contains("Ticket", Run("expand_ui", new() { ["state_id"] = state, ["ref"] = ticket }));

            JsonObject Act(JsonArray actions, JsonObject? expect = null) => Header(Run("act_ui", new()
            {
                ["state_id"] = state, ["actions"] = actions, ["immediate"] = true, ["expect"] = expect
            }));
            var longText = new string('界', 6000) + "終点";
            var longEntry = Act([new JsonObject { ["action"] = "set_text", ["ref"] = field, ["text"] = longText }],
                new() { ["value"] = "終点" });
            string page = Value(longEntry.Required("state_id"));
            Assert.Contains("eof: false", page);
            Assert.DoesNotContain("�", page);
            string next = page.Split("continue with ref ")[1].Split(' ')[0];
            Assert.AreEqual("wrong_state", Assert.ThrowsExactly<ProtocolException>(() =>
                Run("read_text", new() { ["ref"] = next, ["state_id"] = state })).Code);
            int offset = int.Parse(page.Split("next_offset: ")[1].Split('\n')[0], System.Globalization.CultureInfo.InvariantCulture);
            var rest = Run("read_text", new() { ["ref"] = next, ["offset"] = offset });
            Assert.Contains("終点", rest);
            Assert.DoesNotContain("�", rest);
            Assert.StartsWith(longText, page.Split("\n---\n")[1] + rest.Split("\n---\n")[1]);
            Assert.Contains("Orchard", Value(state));
            state = longEntry.Required("state_id");
            var set = Act([new JsonObject { ["action"] = "set_text", ["ref"] = field, ["text"] = "海岸線" }],
                new() { ["ref"] = field, ["value"] = "海岸線" });
            Assert.AreEqual("verified", set.Required("expect"), set.ToJsonString());
            Assert.Contains("eof: false", Value(state));
            state = set.Required("state_id");
            Assert.Contains("海岸線", Value(state));
            var typed = Act([
                new JsonObject { ["action"] = "keypress", ["keys"] = new JsonArray("end"), ["ref"] = field },
                new JsonObject { ["action"] = "type_text", ["ref"] = field, ["text"] = "West" },
                new JsonObject { ["action"] = "press", ["ref"] = ticket }
            ], new() { ["value"] = "West" });
            Assert.AreEqual("verified", typed.Required("expect"), typed.ToJsonString());
            Assert.AreEqual("background", typed.Required("activation"));
            state = typed.Required("state_id");
            JsonObject Wait(string text, int limit = 3000) => Header(Run("wait_for",
                new() { ["state_id"] = state, ["text"] = text, ["timeout_ms"] = limit }));
            Assert.AreEqual("timeout", Wait("Season ticket", limit: 0).Required("status"));
            using (var pending = CancellationTokenSource.CreateLinkedTokenSource(token))
            {
                pending.CancelAfter(125);
                Assert.Throws<OperationCanceledException>(() => client.Run("wait_for", new()
                    { ["state_id"] = state, ["text"] = "Season ticket", ["timeout_ms"] = 10000 }, options, pending.Token));
            }
            var root = new WindowsDesktop().Windows(token).Single(item => item.Pid == fixture.Id && item.Title == "Orchard notes");
            var x = root.Frame.X + 150;
            var y = root.Frame.Y + 195;
            options = options with { Cursor = true };
            var mouse = Act([
                new JsonObject { ["action"] = "move_mouse", ["x"] = x, ["y"] = y },
                new JsonObject { ["action"] = "click", ["x"] = x, ["y"] = y },
                new JsonObject { ["action"] = "drag", ["path"] = new JsonArray(new JsonArray(x, y), new JsonArray(x + 20, y)) },
                new JsonObject { ["action"] = "scroll", ["x"] = x, ["y"] = y, ["scroll_y"] = 120 }
            ]);
            Assert.IsNull(mouse["stopped_at"], mouse.ToJsonString());
            state = mouse.Required("state_id");
            await fixture.StandardInput.WriteLineAsync("status");
            var status = Header((await fixture.StandardOutput.ReadLineAsync(token))!);
            Assert.AreEqual(false, (bool?)status["active"]);
            CollectionAssert.IsSubsetOf(new[] { 0x100, 0x102, 0x200, 0x201, 0x202, 0x20a },
                status["delivered"]!.AsArray().Select(value => (int)value!).ToArray());

            options = options with { Input = false, Cursor = false };
            var denied = Assert.ThrowsExactly<ProtocolException>(() => Act([new JsonObject { ["action"] = "press", ["ref"] = ticket }]));
            Assert.AreEqual("permission_denied", denied.Code);
            options = options with { Input = true };
            await fixture.StandardInput.WriteLineAsync("rename");
            Assert.AreEqual("matched", Wait("Season ticket").Required("status"));
            var absent = Header(Run("wait_for", new() { ["state_id"] = state, ["ref"] = ticket, ["until"] = "absent" }));
            Assert.AreEqual("matched", absent.Required("status"));
            var stale = Act([
                new JsonObject { ["action"] = "press", ["ref"] = ticket },
                new JsonObject { ["action"] = "set_text", ["ref"] = field, ["text"] = "replaced" }
            ]);
            Assert.AreEqual(1, (int?)stale["stopped_at"], stale.ToJsonString());
            Assert.HasCount(1, stale["steps"]!.AsArray());
            Assert.Contains("West", Value(stale.Required("state_id")));
            string harbor = Run("observe_ui", new() { ["root"] = desk });
            Assert.Contains("Harbor notes", harbor);
            Assert.DoesNotContain("West", harbor);
            var visualOnly = client.Run("observe_ui", new() { ["root"] = desk, ["mode"] = "visual" }, options, token);
            Assert.HasCount(1, visualOnly.Content);
            foreach (string mode in new[] { "visual", "fused" })
            {
                var response = client.Run("observe_ui", new() { ["root"] = desk, ["mode"] = mode },
                    options with { Images = "auto" }, token);
                Assert.HasCount(2, response.Content);
                string png = response.Content[1]!.AsObject().Required("data");
                CollectionAssert.AreEqual(new byte[] { 137, 80, 78, 71, 13, 10, 26, 10 }, Convert.FromBase64String(png)[..8]);
            }
            var always = client.Run("observe_ui", new() { ["root"] = desk }, options with { Images = "always" }, token);
            Assert.HasCount(2, always.Content);
            Assert.AreEqual("state_evicted", Assert.ThrowsExactly<ProtocolException>(() => Value(longEntry.Required("state_id"))).Code);
        }
        finally
        {
            fixture.StandardInput.Close();
            if (!fixture.WaitForExit(5000)) fixture.Kill(true);
        }
    }
}
