using System.Text.Json;
using System.Text.Json.Nodes;
using Fuju;
using Fuju.Platform;
using Fuju.Testing;

namespace Tcode.Tests;

internal sealed class ThreadSidebar : IDisposable
{
    private readonly string? previous = Environment.GetEnvironmentVariable("TCODE_DATA_DIR");
    internal Workspace Shell { get; }
    private bool stopped;
    private static readonly TimeSpan Limit = TimeSpan.FromSeconds(25);
    internal DirectoryInfo Profile { get; } = Directory.CreateTempSubdirectory("tcode-thread-undo-");
    internal UITest App { get; }

    internal ThreadSidebar(Size? size = null, JsonArray? activity = null)
    {
        Environment.SetEnvironmentVariable("TCODE_DATA_DIR", Profile.FullName);
        string notes = Profile.CreateSubdirectory("notes").FullName;
        string other = Profile.CreateSubdirectory("other").FullName;
        long now = DateTimeOffset.UtcNow.ToUnixTimeSeconds();
        JsonObject Thread(string id, string title, string? rank, bool hidden = false) => new()
        {
            ["id"] = id, ["title"] = title, ["cwd"] = hidden ? other : notes, ["project_id"] = hidden ? "other" : "notes",
            ["provider"] = "codex", ["created_at"] = now, ["updated_at"] = now,
            ["pinned_at"] = rank == null ? null : now, ["pin_order"] = rank,
            ["draft_text"] = id == "draft" ? "到着時刻" : null
        };
        File.WriteAllText(Path.Combine(Profile.FullName, "mobile.json"), """{"language":"en","sidebar_layout":"grouped"}""");
        File.WriteAllText(Path.Combine(Profile.FullName, "settings.json"),
            """{"skip_delete_confirmation":true,"collapsed_projects":["other"]}""");
        File.WriteAllText(Path.Combine(Profile.FullName, "sessions.json"), JsonSerializer.Serialize(new
        {
            projects = new[] { new { id = "notes", name = "Notes", root = notes, created_at = now },
                new { id = "other", name = "Other", root = other, created_at = now } },
            sessions = new[] { Thread("b", "South", "n"), Thread("a", "North", "h"),
                Thread("draft", "Draft", null), Thread("hidden", "Closed project", "b", true) }
        }));
        if (activity != null)
            File.WriteAllText(Path.Combine(Profile.FullName, "control_activity.json"), activity.ToJsonString());
        App = UITest.Mount(() => new Workspace("", () => { }), size ?? new Size(1200, 1000));
        Shell = App.Find<Workspace>();
    }

    internal void Ready() => Wait(() => Shell.Online && Ordered() && Has("thread-draft"));

    internal bool Has(string id) => App.TryFind(n => n.TestIdentifier == id && n.BoundsInWindow.Width > 0) != null;
    internal bool Title(string label) => App.TryFind(n => n is TextNode text && text.TestIdentifier == "header-thread-title" && text.Content == label) != null;
    internal bool Text(string label) => App.FindAll<TextNode>().Any(t => t.Content == label);
    internal bool TextStarts(string label) => App.FindAll<TextNode>().Any(t => t.Content.StartsWith(label, StringComparison.Ordinal));
    internal bool Ordered() => Has("thread-pin-a") && Has("thread-pin-b") &&
        App.FindByTestId("thread-a").BoundsInWindow.Y < App.FindByTestId("thread-b").BoundsInWindow.Y;
    internal void Wait(Func<bool> ready)
    {
        App.RunUntil(() => ready() || Shell.Error.Length > 0, Limit);
        Assert.IsEmpty(Shell.Error, Shell.Error);
    }
    private void Press(Node node, PointerButton button = PointerButton.Primary)
    {
        var box = node.BoundsInWindow;
        var point = new Point(box.X + box.Width / 2, box.Y + box.Height / 2);
        App.Window.Move(point);
        App.Window.Down(point, button);
        App.Window.Up(point, button);
        App.RunUntilIdle();
    }
    internal void Open(string id, string title)
    {
        Press(App.FindByTestId("thread-" + id));
        Wait(() => Title(title));
    }
    internal void Action(string id, string label)
    {
        Press(App.FindByTestId("thread-" + id), PointerButton.Secondary);
        Wait(() => Text(label));
        Press(App.FindByText(label));
    }
    internal void Undo()
    {
        Press(App.FindByText("Undo"));
        Wait(() => !Text("Undo"));
    }
    internal void Stop()
    {
        if (stopped) return;
        stopped = true;
        App.Await(Shell.ShutDownForQuit(), Limit);
    }
    public void Dispose()
    {
        try { Stop(); }
        finally
        {
            App.Dispose();
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", previous);
            ProfileReadback.RemoveCheckout(Profile);
        }
    }
}
