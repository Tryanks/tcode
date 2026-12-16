#if TCODE_VISUAL_PHONE
using System.Text.Json.Nodes;
using Fuju;
using Fuju.Testing;
using Fuju.Platform;

namespace Tcode.Tests;

[TestClass, DoNotParallelize]
public sealed class CompactComposerLayoutTests
{
    [TestMethod]
    public void RotatingWithTheKeyboardOpenKeepsTheQuestionFieldVisibleAndSendsItsAnswer()
    {
        using var fixture = TimelineFixture.TrainBooking();
        var app = fixture.App;
        app.Window.Resize(new Size(390, 844), 1);
        app.Window.SetSafeAreaInsets(new Edges(0, 49, 0, 34));
        app.RunUntilIdle();
        app.Click("message-input");
        app.Type("Choose a train");
        app.Click("send-message");
        app.RunUntil(() => app.FindAll<TextNode>().Any(t => t.Content == "By the window"), TimeSpan.FromSeconds(20));
        fixture.ClickText("Window");
        const string question = "How many passengers?";
        app.RunUntil(() => app.FindAll<TextNode>().Any(t => t.Content == question));
        var field = (TextEditorNode)app.FindByLabel(question);
        app.Fill(field, "2");
        field.Select(1, 0);
        void Rotate(int width, int height, int keyboard)
        {
            app.Window.Resize(new Size(width, height), 1);
            app.Window.SetSafeAreaInsets(width > height ? new Edges(45, 0, 45, 21) : new Edges(0, 49, 0, 34));
            app.Window.SetKeyboardInsets(new Edges(0, 0, 0, keyboard));
            app.RunUntilIdle();
            var current = (TextEditorNode)app.FindByLabel(question);
            Assert.AreSame(current, app.FocusedNode);
            Assert.AreEqual("2", current.Text);
            Assert.AreEqual((1, 0), current.Selection);
            var bounds = current.BoundsInWindow;
            Assert.IsTrue(bounds.Height > 0 && bounds.Y >= 52 && bounds.Bottom <= height - keyboard);
        }
        Rotate(390, 844, 330);
        Rotate(844, 390, 199);
        Rotate(740, 340, 178);
        Rotate(390, 844, 319);
        Assert.AreSame(field, app.FocusedNode);
        Rotate(834, 1194, 330);
        Rotate(1194, 834, 385);
        Rotate(834, 1194, 319);
        app.Press(Key.Enter);
        string file = Path.Combine(fixture.Root, "booking.json");
        app.RunUntil(() => File.Exists(file) && !app.FindAll<TextNode>().Any(t => t.Content == question), TimeSpan.FromSeconds(20));
        Assert.IsTrue(JsonNode.DeepEquals(JsonNode.Parse("""{"action":"accept","content":{"seat":"W","count":2}}"""),
            JsonNode.Parse(File.ReadAllText(file))));
    }

    [TestMethod]
    [DataRow(false)]
    [DataRow(true)]
    public void CompactComposerSeparatesLivePermissionAndUsageControlsFromSending(bool mirror) => WithChat(app =>
    {
        var permission = app.FindByTestId("composer-permissions").BoundsInWindow;
        var model = app.FindByTestId("composer-model").BoundsInWindow;
        var ring = app.FindByTestId("composer-context-meter").BoundsInWindow;
        var send = app.FindByTestId("send-message").BoundsInWindow;
        Assert.IsTrue(ring.Y >= send.Bottom && permission.Y >= model.Bottom);
        Assert.IsTrue(model.Right <= send.X);
        Assert.AreEqual(44, send.Width, 1);
        Assert.AreEqual(44, ring.Width, 1);
        ClickControl(app, "composer-context-meter");
        app.ExpectText("Waiting for context observation").IsVisible();
        var sheet = app.FindByTestId("context-usage").BoundsInWindow;
        var caption = app.FindByText("Waiting for context observation").BoundsInWindow;
        Assert.AreEqual(844, sheet.Bottom, 1);
        Assert.AreEqual(16, caption.X - sheet.X, 1);
        Assert.IsTrue(caption.Y >= sheet.Y + 64 + 16);
        app.Window.Down(new Point(12, 20), PointerButton.Primary);
        app.Window.Up(new Point(12, 20), PointerButton.Primary);
        app.RunUntil(() => app.TryFind(n => n.TestIdentifier == "context-usage") == null);
        ClickControl(app, "composer-context-meter");
        app.Press(Key.Escape);
        ClickControl(app, "composer-permissions");
        if (mirror) app.Expect("permission-options").IsAbsent();
        else
        {
            app.Expect("permission-options").IsVisible();
            app.Press(Key.Escape);
        }
    }, mirror: mirror);

    [TestMethod]
    public void ModelSheetCanBeDraggedOffScreenAndResizePreservesTheDraft() => WithChat(app =>
    {
        bool Has(string id) => app.TryFind(n => n.TestIdentifier == id) != null;
        app.Fill(app.FindByTestId("message-input"), "Leave this draft alone");
        ClickControl(app, "composer-model");
        app.RunUntil(() => Has("model-handle"));
        var sheet = app.FindByTestId("model-picker").BoundsInWindow;
        Assert.AreEqual(844, sheet.Bottom, 1);
        Assert.AreEqual(390, sheet.Width, 1);
        app.Drag(app.FindByTestId("model-handle"), new Point(190, sheet.Y + 96));
        app.RunUntil(() => !Has("model-picker"));
        ClickControl(app, "composer-model");
        app.RunUntil(() => Has("model-picker"));
        app.Window.Resize(new Size(1024, 768), 1);
        app.RunUntil(() => Has("sidebar-search") && !Has("model-picker"));
        Assert.AreEqual("Leave this draft alone", ((TextEditorNode)app.FindByTestId("message-input")).Text);
        app.Window.Resize(new Size(390, 844), 1);
        app.RunUntil(() => !Has("sidebar-search") && Has("composer-model"));
        Assert.AreEqual("Leave this draft alone", ((TextEditorNode)app.FindByTestId("message-input")).Text);
    });

    [TestMethod]
    public void SettingsOpenedFromThreadsExposeDevicePreferencesAndReturnToTheRoster() => WithChat(app =>
    {
        bool Has(string id) => app.TryFind(n => n.TestIdentifier == id) != null;
        void ClickLabel(string label)
        {
            var bounds = app.FindByLabel(label).BoundsInWindow;
            app.Window.Click(new Point(bounds.X + bounds.Width / 2, bounds.Y + bounds.Height / 2));
        }
        ClickLabel("Threads");
        app.RunUntil(() => Has("sidebar-search"));
        ClickLabel("Settings");
        app.RunUntil(() => Has("settings-nav-general"));
        app.Click("settings-nav-general");
        app.RunUntil(() => Has("settings-content"));
        app.ExpectText("Language").IsVisible();
        app.ExpectText("Theme").IsVisible();
        app.Press(Key.Escape);
        app.RunUntil(() => Has("settings-nav-general"));
        app.Press(Key.Escape);
        app.RunUntil(() => Has("sidebar-search"));
    });

    [TestMethod]
    [DataRow("original", 390)]
    [DataRow("original", 1200)]
    [DataRow("settled", 390)]
    [DataRow("settled", 1200)]
    [DataRow("missing", 390)]
    public void ColdLaunchRestoresTheSavedPanelOrDropsADeletedThread(string id, int width) => WithChat(app =>
    {
        var workspace = app.Find<Workspace>();
        if (id != "missing")
        {
            app.RunUntil(() => workspace.IsToolOpen("plan"), TimeSpan.FromSeconds(25));
            Assert.AreEqual("panel", (string?)DevicePreferences.Read("navigation", "history")?[2]);
            Assert.AreEqual("plan", (string?)DevicePreferences.Read("navigation", "panel"));
            Assert.AreEqual(id, (string?)DevicePreferences.Read("navigation", "thread", "session_id"));
            Assert.IsEmpty(workspace.Error);
            if (width >= 900) return;
            app.Click(app.FindByLabel("Thread"));
            app.RunUntil(() => workspace.Page == "chat");
            Assert.AreEqual("thread", (string?)DevicePreferences.Read("navigation", "history")?[1]);
        }
        else
        {
            app.RunUntil(() => workspace.Online && DevicePreferences.Read("navigation", "thread") == null,
                TimeSpan.FromSeconds(25));
            Assert.AreEqual("threads", workspace.Page);
            Assert.AreEqual(1, DevicePreferences.Read("navigation", "history")?.AsArray().Count);
        }
    }, id, width);

    [TestMethod]
    [DataRow("malformed")]
    [DataRow("foreign")]
    public void UnreadableOrForeignRouteDoesNotOpenTheMatchingLocalThread(string id) => WithChat(app =>
    {
        var workspace = app.Find<Workspace>();
        app.RunUntil(() => workspace.Online && app.FindAll<TextNode>().Any(n => n.Content == "Compact composer"),
            TimeSpan.FromSeconds(25));
        Assert.AreEqual("threads", workspace.Page);
        Assert.IsEmpty(workspace.Error);
    }, id);

    private static void ClickControl(UITest app, string id)
    {
        var bounds = app.FindByTestId(id).BoundsInWindow;
        Assert.IsTrue(bounds.Width > 0 && bounds.Height > 0, id);
        app.Window.Click(new Point(bounds.X + bounds.Width / 2, bounds.Y + bounds.Height / 2));
        app.RunUntilIdle();
    }

    private static void WithChat(Action<UITest> verify, string? restore = null, int width = 390, bool mirror = false)
    {
        var directory = Directory.CreateTempSubdirectory("tcode-touch-composer-");
        string? previous = Environment.GetEnvironmentVariable("TCODE_DATA_DIR");
        try
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", directory.FullName);
            var preferences = new JsonObject { ["language"] = "en" };
            if (restore != null)
                preferences["navigation"] = new JsonObject
                {
                    ["thread"] = new JsonObject { ["host"] = restore == "foreign" ? "other" : "local",
                        ["session_id"] = restore switch { "malformed" => new JsonObject(), "foreign" => "original", _ => restore } },
                    ["history"] = new JsonArray("hosts", "threads", "thread", "panel", "settings", "settings_section"),
                    ["panel"] = "plan"
                };
            File.WriteAllText(Path.Combine(directory.FullName, "mobile.json"), preferences.ToJsonString());
            string project = directory.CreateSubdirectory("notes").FullName;
            File.WriteAllText(Path.Combine(directory.FullName, "sessions.json"), new JsonObject
            {
                ["projects"] = new JsonArray(new JsonObject { ["id"] = "notes", ["name"] = "Notes", ["root"] = project, ["created_at"] = 100 }),
                ["sessions"] = new JsonArray(new JsonObject { ["id"] = restore == "settled" ? "settled" : "original", ["title"] = "Compact composer",
                    ["settled_at"] = restore == "settled" ? 102 : null, ["settled_override"] = restore == "settled" ? "settled" : null,
                    ["native_subagent"] = mirror ? "research" : null, ["provider"] = "codex", ["cwd"] = project, ["project_id"] = "notes", ["created_at"] = 100, ["updated_at"] = 101 })
            }.ToJsonString());
            var ws = new Workspace("", () => {});
            using var app = UITest.Mount(() => ws, new Size(width, 844));
            try
            {
                if (restore == null)
                {
                    ws.RequestThread("original", null);
                    app.RunUntil(() => app.TryFind(n => n.TestIdentifier == "composer-permissions") != null, TimeSpan.FromSeconds(25));
                }
                verify(app);
            }
            finally { app.Await(ws.ShutDownForQuit()); }
        }
        finally
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", previous);
            directory.Delete(recursive: true);
        }
    }
}
#endif
