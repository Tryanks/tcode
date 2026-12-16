using System.Text.Json;
using System.Text.Json.Nodes;

internal static class AcpForms
{
    private static void Send(object message) => Console.WriteLine(JsonSerializer.Serialize(message));

    internal static async Task RunAsync()
    {
        JsonNode? prompt = null;
        while (await Console.In.ReadLineAsync() is { } line)
        {
            var request = JsonNode.Parse(line)!;
            var id = request["id"];
            switch (request["method"]?.ToString())
            {
                case "initialize":
                    var capabilities = request["params"]!["clientCapabilities"]!;
                    File.WriteAllText("capabilities.json", capabilities.ToJsonString());
                    Send(new { jsonrpc = "2.0", id, result = new { protocolVersion = 1, agentCapabilities = new { } } });
                    break;
                case "session/new":
                    Send(new { jsonrpc = "2.0", id, result = new { sessionId = "travel" } });
                    break;
                case "session/prompt":
                    prompt = id;
                    var schema = JsonNode.Parse("""
                        {"type":"object","required":["seat","passengers"],"properties":{
                            "seat":{"type":"string","oneOf":[{"const":"W","title":"Window"},{"const":"A","title":"Aisle"}]},
                            "passengers":{"type":"integer","minimum":1,"maximum":3,"default":1},
                            "stops":{"type":"array","items":{"anyOf":[{"const":"ZRH","title":"Zürich"},{"const":"LON","title":"London"}]},"maxItems":2},
                            "return":{"type":"boolean"}}}
                        """);
                    void Ask(string key, string session = "travel", bool replay = false) =>
                        Send(new { jsonrpc = "2.0", id = key, method = "elicitation/create",
                            @params = new { sessionId = session, mode = "form", toolCallId = "train",
                                message = "Choose a seat", requestedSchema = schema, _meta = new { isReplay = replay } } });
                    Ask("other", "stale");
                    Ask("history", replay: true);
                    Ask("withdraw");
                    Send(new { jsonrpc = "2.0", method = "$/cancel_request", @params = new { requestId = "withdraw" } });
                    Ask("travel-form");
                    break;
                case null when request["result"] is { } result:
                    File.WriteAllText(id + ".json", result.ToJsonString());
                    if (id!.ToString() == "travel-form")
                        Send(new { jsonrpc = "2.0", id = prompt, result = new { stopReason = "end_turn" } });
                    break;
                default:
                    if (id != null) Send(new { jsonrpc = "2.0", id, result = new { } });
                    break;
            }
        }
    }
}
