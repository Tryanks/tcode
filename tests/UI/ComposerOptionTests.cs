using System.Text.Json.Nodes;
using Fuju;
using Fuju.Testing;

namespace Tcode.Tests;

[TestClass, DoNotParallelize]
public sealed class ComposerOptionTests
{
    private const string Speed = """
        {"role":"speed","id":"serviceTier","label":"Service Tier","kind":"select","default_value":"standard",
         "options":[{"label":"Credit saver","value":"saver"},{"label":"Standard","value":"standard"},
                    {"label":"Fast","value":"priority","speed":"fast"},{"label":"Ultrafast","value":"ultra","speed":"ultrafast"}]}
        """;

    [TestMethod]
    public void PendingAndUnconfirmedOptionsAreIndependentOfTheRunningValue()
    {
        var status = JsonNode.Parse("""
            {"provider_option_selections":[{"id":"effort","value":"low"},{"id":"speed","value":true}],
             "provider_option_requested_selections":[{"id":"effort","value":"high"},{"id":"speed","value":true}],
             "provider_option_unconfirmed":["effort","temperature"]}
            """);
        var effort = Workspace.OptionState.From(status, "effort");
        Assert.AreEqual("low", effort.Running?.ToString());
        Assert.AreEqual("high", effort.Shown?.ToString());
        Assert.IsTrue(effort.Unconfirmed);
        var speed = Workspace.OptionState.From(status, "speed");
        Assert.IsNull(speed.Pending);
        Assert.AreEqual(true, (bool?)speed.Shown);
        Assert.IsFalse(speed.Unconfirmed);
        var missing = Workspace.OptionState.From(status, "temperature");
        Assert.IsNull(missing.Shown);
        Assert.IsTrue(missing.Unconfirmed);
    }

    [TestMethod]
    public void SpeedCyclesOnlyThroughAdvertisedTiersAndRestoresTheProvidersDefault()
    {
        var descriptor = JsonNode.Parse(Speed)!;
        var mode = Workspace.FastMode.From(descriptor)!;
        Assert.AreEqual("priority", mode.Next(null).ToString());
        Assert.AreEqual("ultra", mode.Next(mode.Fast).ToString());
        Assert.AreEqual("standard", mode.Next(mode.Ultra).ToString());
        descriptor["options"]!.AsArray().RemoveAt(3);
        mode = Workspace.FastMode.From(descriptor)!;
        Assert.AreEqual("standard", mode.Next(mode.Fast).ToString());
        descriptor["options"]!.AsArray().RemoveAt(2);
        Assert.IsNull(Workspace.FastMode.From(descriptor));
        var toggle = Workspace.FastMode.From(JsonNode.Parse("""{"id":"fastMode","role":"speed","kind":"boolean","default_value":true}""")!)!;
        Assert.IsFalse((bool)toggle.Next(null));
        Assert.IsTrue((bool)toggle.Next(toggle.Off));
    }

    [TestMethod]
    public void UnknownOrUnavailablePermissionsCannotBypassTheSharedSpacePolicy()
    {
        var descriptor = JsonNode.Parse("""
            {"id":"mode","role":"permission","kind":"select","options":[
              {"value":"safe","approval":"reviewed"},{"value":"manual","approval":"manual"},
              {"value":"hidden","approval":"reviewed","unavailable":"Not installed"},
              {"value":"other"},{"value":"unsafe","approval":"unrestricted"}]}
            """)!;
        var scope = JsonNode.Parse("""{"type":"space","content":{"policy":{"approval":"no_unrestricted"}}}""")!;
        bool Can(string value) => Workspace.CanSelectOption(scope, descriptor, JsonValue.Create(value));
        Assert.IsTrue(Can("safe") && Can("manual"));
        foreach (var value in new[] { "hidden", "other", "unsafe", "gone" }) Assert.IsFalse(Can(value), value);
        scope["content"]!["policy"]!["approval"] = "reviewed_only";
        Assert.IsTrue(Can("safe"));
        Assert.IsFalse(Can("manual"));
        Assert.IsTrue(Workspace.CanSelectOption(scope, JsonNode.Parse(Speed)!, JsonValue.Create("standard")));
    }

    [TestMethod]
    public void LivePickerAppliesEffortAndSpeedAndShowsThemAgainOnReopen()
    {
        var directory = Directory.CreateTempSubdirectory("tcode-traits-");
        string? previous = Environment.GetEnvironmentVariable("TCODE_DATA_DIR");
        try
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", directory.FullName);
            var cwd = directory.CreateSubdirectory("notes").FullName;
            void Write(string name, string text) => File.WriteAllText(Path.Combine(directory.FullName, name), text);
            Write("settings.json", """{"providers":{"codex":{"binary_path":"/not-installed-here/codex"}}}""");
            Write("models-codex.json", $$"""
                [{"id":"review","display_name":"Review","is_default":true,"options":[
                    {"id":"reasoningEffort","role":"effort","kind":"select","label":"Reasoning","default_value":"low",
                    "options":[{"value":"low","label":"Low"},{"value":"medium","label":"Medium"},{"value":"high","label":"High"}]},
                    {{Speed}}]}]
                """);
            Write("sessions.json", new JsonObject
            {
                ["projects"] = new JsonArray(new JsonObject { ["id"] = "p", ["name"] = "Notes", ["root"] = cwd, ["created_at"] = 100 }),
                ["sessions"] = new JsonArray(new JsonObject { ["id"] = "t", ["title"] = "Traits", ["provider"] = "codex",
                    ["model"] = "review", ["cwd"] = cwd, ["project_id"] = "p", ["created_at"] = 100, ["updated_at"] = 101 })
            }.ToJsonString());
            var workspace = new Workspace("", () => {});
            using var app = UITest.Mount(() => workspace, new Size(1250, 820));
            try
            {
                void Click(string id, float fraction = .5f)
                {
                    app.RunUntil(() => app.TryFind(n => n.TestIdentifier == id && n.BoundsInWindow.Width > 0) != null, TimeSpan.FromSeconds(20));
                    var bounds = app.FindByTestId(id).BoundsInWindow;
                    app.Window.Click(new Point(bounds.X + bounds.Width * fraction, bounds.Y + bounds.Height / 2));
                }
                void Expect(string label) => app.RunUntil(() => app.Within("composer-traits-panel")
                    .FindAll<TextNode>().Any(n => n.Content == label));
                workspace.RequestThread("t", null);
                Click("composer-traits");
                Expect("Low");
                Click("traits-effort", .95f);
                Expect("High");
                Click("traits-fast-mode");
                Expect("Fast");
                Click("traits-fast-mode");
                Expect("Ultrafast");
                app.Press(Key.Escape);
                Click("composer-traits");
                Expect("High");
                Expect("Ultrafast");
                Click("traits-fast-mode");
                Expect("Standard");
                Assert.IsEmpty(workspace.Error, workspace.Error);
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
