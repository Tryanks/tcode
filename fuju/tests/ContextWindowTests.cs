using System.Text.Json.Nodes;
using Fuju;
using Fuju.Testing;

namespace Tcode.Tests;

[TestClass]
[DoNotParallelize]
public sealed class ContextWindowTests
{
    [TestMethod]
    public void CustomTokenCountsUseTheProvidersUnitsAndRejectOverflow()
    {
        foreach (var text in new[] { "200", "200k", " 200K ", "200000" })
            Assert.AreEqual((ulong?)200_000, Workspace.ParseContextTokens(JsonValue.Create(text)));
        Assert.AreEqual((ulong?)200, Workspace.ParseContextTokens(JsonValue.Create(200)));
        Assert.AreEqual((ulong?)1_000_000, Workspace.ParseContextTokens(JsonValue.Create("1M")));
        foreach (var text in new[] { "", "-1", "2.3k", "9999999999999999999m" })
            Assert.IsNull(Workspace.ParseContextTokens(JsonValue.Create(text)));
    }

    [TestMethod]
    public void ContextUsageHidesUnobservedTokensAndUsesTheSessionCapacity()
    {
        var status = JsonNode.Parse("""{"context_window":100000,"usage":{"freshness":"current","used_tokens":2345,"context_window":200000}}""")!;
        Assert.AreEqual((2345UL, 100000UL, 2.345), Workspace.ContextUsage(status));
        status["usage"]!["freshness"] = "awaiting_observation";
        var unknown = Workspace.ContextUsage(status);
        Assert.IsNull(unknown.Used);
        Assert.IsNull(unknown.Percent);
        Assert.AreEqual((ulong?)100000, unknown.Capacity);
        status["usage"]!["freshness"] = "last_known";
        status["usage"]!["used_tokens"] = 245000;
        Assert.AreEqual((double?)100, Workspace.ContextUsage(status).Percent);
        status["context_window"] = 0;
        Assert.IsNull(Workspace.ContextUsage(status).Percent);
    }
    [TestMethod]
    public void SelectingAContextPresetOrCustomValueUsesTheAttachedSession()
    {
        var profile = Directory.CreateTempSubdirectory("tcode-context-options-");
        string? previous = Environment.GetEnvironmentVariable("TCODE_DATA_DIR");
        try
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", profile.FullName);
            string project = profile.CreateSubdirectory("notes").FullName;
            File.WriteAllText(Path.Combine(profile.FullName, "sessions.json"), new JsonObject
            {
                ["projects"] = new JsonArray(new JsonObject { ["id"] = "notes", ["name"] = "Notes", ["root"] = project, ["created_at"] = 100 }),
                ["sessions"] = new JsonArray(new JsonObject { ["id"] = "original", ["title"] = "Context test", ["provider"] = "claude_code",
                    ["model"] = "claude-opus-5-5", ["cwd"] = project, ["project_id"] = "notes", ["created_at"] = 100, ["updated_at"] = 101 })
            }.ToJsonString());
            using var app = UITest.Mount(() => new Workspace("", () => { }), new Size(1200, 800));
            var workspace = app.Find<Workspace>();
            try
            {
                workspace.RequestThread("original", null);
                app.RunUntil(() => app.TryFind(n => n.TestIdentifier == "composer-context-meter") != null, TimeSpan.FromSeconds(30));
                void Edit()
                {
                    app.Click("composer-context-meter");
                    app.RunUntil(() => app.TryFind(n => n.TestIdentifier == "context-edit") != null, TimeSpan.FromSeconds(12));
                    // The live provider snapshot can replace the caption between hit testing and dispatch.
                    var edit = app.FindByTestId("context-edit").BoundsInWindow;
                    var point = new Point(edit.X + edit.Width / 2, edit.Y + edit.Height / 2);
                    app.Window.Down(point);
                    app.Window.Up(point);
                    app.RunUntilIdle();
                    app.ExpectText("Auto (default)").IsVisible();
                }
                Edit();
                app.Click("context-custom-input");
                app.Type("2k");
                app.Press(Key.Enter);
                app.ExpectText("Enter 100k–1M tokens").IsVisible();
                app.Press('a', KeyModifiers.Control);
                app.Type("400k");
                app.Press(Key.Enter);
                app.Expect("context-custom-input").IsAbsent();
                Edit();
                app.RunUntil(() => app.FindAll<TextNode>().Any(n => n.Content.Contains("400k")), TimeSpan.FromSeconds(12));
                app.Click(app.FindByText("1M"));
                app.Expect("context-custom-input").IsAbsent();
            }
            finally { app.Await(workspace.ShutDownForQuit()); }
        }
        finally
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", previous);
            profile.Delete(recursive: true);
        }
    }

}
