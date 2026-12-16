using System.Text.Json.Nodes;
using Fuju;
using Fuju.Testing;

namespace Tcode.Tests;

internal sealed class TimelineFixture : IDisposable
{
    private readonly string? previous = Environment.GetEnvironmentVariable("TCODE_DATA_DIR");
    private readonly DirectoryInfo profile = Directory.CreateTempSubdirectory("tcode-timeline-");
    internal string Root { get; }
    internal UITest App { get; }
    internal Workspace Shell { get; }

    internal TimelineFixture(params (string Thread, string[] Events)[] threads) : this(null, threads) { }

    internal TimelineFixture(Action<string, JsonObject>? prepare, params (string Thread, string[] Events)[] threads)
        : this(prepare, null, threads) { }

    internal TimelineFixture(Action<string, JsonObject>? prepare, TestOptions? options,
        params (string Thread, string[] Events)[] threads)
    {
        Environment.SetEnvironmentVariable("TCODE_DATA_DIR", profile.FullName);
        try
        {
            Root = profile.CreateSubdirectory("journal").FullName;
            var sessions = new JsonArray();
            foreach (var (id, events) in threads)
            {
                sessions.Add(new JsonObject
                {
                    ["id"] = id, ["title"] = $"Thread • {id}", ["provider"] = "codex", ["cwd"] = Root,
                    ["project_id"] = "journal", ["created_at"] = 100, ["updated_at"] = 101
                });
                File.WriteAllLines(Path.Combine(profile.FullName, id + ".jsonl"), events.Select((line, index) =>
                    new JsonObject { ["ts"] = 101000 + index * 100, ["event"] = JsonNode.Parse(line) }.ToJsonString()));
            }
            File.WriteAllText(Path.Combine(profile.FullName, "sessions.json"), new JsonObject
            {
                ["projects"] = new JsonArray(new JsonObject
                    { ["id"] = "journal", ["name"] = "Journal", ["root"] = Root, ["created_at"] = 100 }),
                ["sessions"] = sessions
            }.ToJsonString());
            var settings = new JsonObject { ["language"] = "en" };
            prepare?.Invoke(Root, settings);
            File.WriteAllText(Path.Combine(profile.FullName, "settings.json"), settings.ToJsonString());
            App = UITest.Mount(() => new Workspace("", () => { }), new Size(1200, 800), options);
            Shell = App.Find<Workspace>();
            Shell.RequestThread(threads[0].Thread, null);
            App.RunUntil(() => App.FindAll<ListNode>().Any(l => l.TestIdentifier == "conversation-timeline" && l.Count > 0),
                TimeSpan.FromSeconds(30));
        }
        catch { Dispose(); throw; }
    }

    internal static TimelineFixture TrainBooking() => new((root, settings) =>
    {
        settings["providers"] = new JsonObject
        {
            ["codex"] = new JsonObject
            {
                ["binary_path"] = Path.Combine(AppContext.BaseDirectory, "Tcode.HarnessFixture" + (OperatingSystem.IsWindows() ? ".exe" : "")),
                ["home_path"] = Directory.CreateDirectory(Path.Combine(root, "home")).FullName
            }
        };
    }, ("train", ["""{"type":"item_completed","id":"plan","content":{"kind":"assistant_message","text":"Plan a trip"}}"""]));

    internal void ClickText(string text)
    {
        App.RunUntil(() => App.FindAll<TextNode>().Any(t => t.Content == text));
        var bounds = App.FindByText(text).BoundsInWindow;
        App.Window.Click(new Point(bounds.X + 6, bounds.Y + bounds.Height / 2));
        App.RunUntilIdle();
    }

    public void Dispose()
    {
        try
        {
            if (Shell != null) App.Await(Shell.ShutDownForQuit());
            App?.Dispose();
        }
        finally
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", previous);
            ProfileReadback.RemoveCheckout(profile);
        }
    }
}
