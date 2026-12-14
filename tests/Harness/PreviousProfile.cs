using System.Text.Json.Nodes;

internal static class PreviousProfile
{
    private const string Session = "review";
    internal static void Create(string path)
    {
        var root = Directory.CreateDirectory(path);
        if (root.EnumerateFileSystemInfos().Any()) throw new IOException("The test profile must be empty.");
        var project = root.CreateSubdirectory("Orchard").FullName;
        long now = DateTimeOffset.UtcNow.ToUnixTimeSeconds();
        var index = new JsonObject
        {
            ["projects"] = new JsonArray(new JsonObject
            {
                ["id"] = "orchard", ["name"] = "Orchard", ["root"] = project, ["created_at"] = now - 1800
            }),
            ["sessions"] = new JsonArray(new JsonObject
            {
                ["id"] = Session, ["project_id"] = "orchard", ["cwd"] = project, ["provider"] = "codex",
                ["title"] = "Review the release notes", ["created_at"] = now - 100, ["updated_at"] = now - 90
            })
        };
        string[] events =
        [
            """{"type":"item_completed","id":"prompt","content":{"kind":"user_message","text":"What should we check before shipping?","attachments":[]}}""",
            """{"type":"turn_started","turn_id":"one"}""",
            """{"type":"item_started","id":"answer","content":{"kind":"assistant_message","text":""}}""",
            """{"type":"item_completed","id":"answer","content":{"kind":"assistant_message","text":"**Upgrade checklist**\n\n1. Open a saved conversation.\n2. Reconnect a paired phone.\n3. Compare the original messages.\n\nKeep a backup of the whole profile."}}""",
            """{"type":"turn_completed","turn_id":"one","status":"completed"}"""
        ];
        File.WriteAllText(Path.Combine(path, "sessions.json"), index.ToJsonString());
        File.WriteAllLines(Path.Combine(path, Session + ".jsonl"), events.Select((line, n) =>
            new JsonObject { ["ts"] = (now - 100) * 1000 + n * 300, ["event"] = JsonNode.Parse(line) }.ToJsonString()));
    }

    internal static void RestoreLocation(string preferences)
    {
        var root = JsonNode.Parse(File.ReadAllText(preferences))!.AsObject();
        if ((string?)root["workspace"]?["scope"]?["host_id"] is not { Length: 64 } host)
            throw new InvalidDataException("The device did not save the connected host.");
        // Old clients stored the host and session next to the navigation history.
        root["navigation"] = new JsonObject
        {
            ["host_id"] = host, ["session_id"] = Session, ["history"] = new JsonArray("threads", "thread")
        };
        File.WriteAllText(preferences, root.ToJsonString());
    }
}
