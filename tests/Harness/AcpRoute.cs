using System.Text.Json;
using System.Text.Json.Nodes;

internal static class AcpRoute
{
    private static void Send(object value) => Console.WriteLine(JsonSerializer.Serialize(value));

    internal static async Task RunAsync(string route)
    {
        var model = route + "-model";
        string sessionId = "schedule-" + route;
        while (await Console.In.ReadLineAsync() is { } line)
        {
            var request = JsonNode.Parse(line)!;
            if (request["id"] is not { } id) continue;
            object result = new { };
            switch (request["method"]?.ToString())
            {
                case "initialize":
                    result = new { protocolVersion = 1, agentCapabilities = new { loadSession = true } };
                    break;
                case "session/new":
                case "session/load":
                    result = new
                    {
                        sessionId,
                        models = new { currentModelId = model, availableModels = new[] { new { modelId = model, name = model } } },
                        modes = new
                        {
                            currentModeId = "ask",
                            availableModes = new[] { "ask", "plan", "code" }.Select(mode => new { id = mode, name = mode })
                        }
                    };
                    break;
                case "session/set_mode":
                    File.AppendAllText(route + ".modes", request["params"]!["modeId"] + "\n");
                    break;
                case "session/prompt":
                    var commands = new { sessionUpdate = "available_commands_update", availableCommands = new[] { new { name = route } } };
                    Send(new { jsonrpc = "2.0", method = "session/update", @params = new { sessionId, update = commands } });
                    var text = new { sessionUpdate = "agent_message_chunk", content = new { type = "text", text = "Via " + route } };
                    Send(new { jsonrpc = "2.0", method = "session/update", @params = new { sessionId, update = text } });
                    result = new { stopReason = "end_turn" };
                    break;
            }
            Send(new { jsonrpc = "2.0", id, result });
        }
    }
}
