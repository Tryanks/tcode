using System.Text.Json;
using System.Text.Json.Nodes;

internal static class PiRpc
{
    public static async Task RunAsync()
    {
        static void Send(object message) => Console.WriteLine(JsonSerializer.Serialize(message));
        var entries = new JsonArray();
        string session = "agenda", level = "medium";
        while (await Console.In.ReadLineAsync() is { } line)
        {
            var input = JsonNode.Parse(line)!;
            string command = input["type"]!.ToString();
            object? data = null;
            switch (command)
            {
                case "set_thinking_level":
                    level = input["level"]!.ToString();
                    break;
                case "get_state":
                    data = new
                    {
                        sessionId = session, sessionFile = session + ".jsonl", thinkingLevel = level,
                        model = new { provider = "test", id = "notes", reasoning = true }
                    };
                    break;
                case "get_entries":
                    if (entries.Count == 3 && input["since"] != null)
                    {
                        Send(new { id = input["id"], command, type = "response", success = false, error = "Entries unavailable" });
                        continue;
                    }
                    var since = input["since"]?.ToString();
                    var start = since == null ? 0 : entries.Select(e => e!["id"]!.ToString()).ToList().IndexOf(since) + 1;
                    data = new { entries = entries.Skip(start) };
                    break;
                case "fork":
                case "switch_session":
                    session = command == "fork" ? "branch" : "agenda";
                    level = "medium";
                    break;
                case "prompt":
                    entries.Add(new JsonObject
                    {
                        ["type"] = "message", ["id"] = $"note-{entries.Count + 1}",
                        ["message"] = new JsonObject { ["role"] = "user" }
                    });
                    break;
            }
            Send(new { id = input["id"], command, type = "response", success = true, data });
            if (command != "prompt") continue;
            Send(new { type = "agent_start" });
            Send(new { type = "agent_end" });
            Send(new { type = "agent_settled" });
        }
    }
}
