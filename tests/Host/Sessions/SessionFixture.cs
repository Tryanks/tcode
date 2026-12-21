using System.Text.Json.Nodes;

namespace Tcode.Host.Tests;

internal sealed class SessionFixture : IAsyncDisposable
{
    private readonly DirectoryInfo root = Directory.CreateTempSubdirectory("tcode-sessions-");
    internal HostRuntime Host { get; }
    internal SessionModule Sessions { get; }
    internal string Project { get; }
    internal string Scratch { get; }
    internal string ProjectId => "project-a";

    internal SessionFixture()
    {
        Project = root.CreateSubdirectory("project").FullName;
        Scratch = Path.Combine(root.FullName, "scratch");
        Sessions = new SessionModule(Scratch);
        Host = new HostRuntime(Path.Combine(root.FullName, "data")).Register(Sessions);
        Host.Projects.Add(ProjectId, new JsonObject
        {
            ["id"] = ProjectId, ["name"] = "Test", ["root"] = Project, ["created_at"] = Wire.Now / 1000
        });
    }

    internal static JsonObject Data(string json) => JsonNode.Parse(json)!.AsObject();
    internal SessionState Add(string id, string provider = "codex")
    {
        var session = new SessionState(id);
        var m = session.Meta;
        m["title"] = "Review " + id;
        m["provider"] = provider;
        m["cwd"] = Project;
        m["project_id"] = ProjectId;
        m["created_at"] = Wire.Now / 1000;
        m["updated_at"] = Wire.Now / 1000;
        Host.Sessions.Add(id, session);
        return session;
    }

    internal static void AddTurn(SessionState session, int number, string? message = null)
    {
        long now = Wire.Now;
        void Add(JsonObject e) => session.Records.Add(new() { ["ts"] = now, ["event"] = e });
        Add(new()
        {
            ["type"] = "item_completed", ["id"] = $"user-{number}",
            ["content"] = new JsonObject { ["kind"] = "user_message", ["text"] = message ?? $"Prompt {number}", ["attachments"] = new JsonArray() }
        });
        Add(new() { ["type"] = "turn_started", ["turn_id"] = $"t{number}" });
        Add(new()
        {
            ["type"] = "item_completed", ["id"] = $"assistant-{number}",
            ["content"] = new JsonObject { ["kind"] = "assistant_message", ["text"] = $"Result {number}" }
        });
        Add(new() { ["type"] = "turn_checkpoint", ["turn_id"] = $"t{number}", ["checkpoint_id"] = $"c{number}" });
        Add(new() { ["type"] = "turn_completed", ["turn_id"] = $"t{number}", ["status"] = "completed", ["usage"] = null });
    }

    internal Task<JsonObject> Command(string type, JsonObject args, HostPeer? peer = null, string? key = null)
        => Host.InvokeAsync(peer ?? HostPeer.Local, "command", type, args, key: key);
    internal Task<JsonObject> Command(string type, string session, string json = "{}")
    {
        var fields = Data(json);
        fields["session_id"] = session;
        return Command(type, fields);
    }
    internal async Task<JsonObject> Query(string type, string json = "{}")
        => (await Host.InvokeAsync(HostPeer.Local, "query", type, Data(json)))["content"]!.AsObject();
    internal async Task<JsonObject> Topic(string type, string? id = null, HostPeer? peer = null)
    {
        var args = new JsonObject();
        if (id != null) args["session_id"] = id;
        return (await Host.InvokeAsync(peer ?? HostPeer.Local, "subscribe", type, args))["content"]!.AsObject();
    }
    internal async Task<string> Draft(HostPeer? peer = null)
        => (await Command("start_draft", new JsonObject { ["project_id"] = ProjectId, ["cwd"] = Project }, peer)).Required("content");
    internal async ValueTask WaitUntil(Func<bool> condition)
    {
        using var timeout = new CancellationTokenSource(TimeSpan.FromSeconds(10));
        while (!await Host.OnHostAsync(condition)) await Task.Delay(20, timeout.Token);
    }

    public async ValueTask DisposeAsync()
    {
        await Host.DisposeAsync();
        root.Delete(true);
    }
}
