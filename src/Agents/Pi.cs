using System.Runtime.CompilerServices;
using System.Text.Json.Nodes;

namespace Tcode;

internal sealed partial class NativeTurn
{
    private async IAsyncEnumerable<AgentEvent> Pi([EnumeratorCancellation] CancellationToken token)
    {
        await Send(new() { ["type"] = "get_state", ["id"] = "state" }, token);
        bool streamed = false;
        string? failure = null;
        await foreach (var frame in Read(token))
        {
            switch (Field(frame, "type"))
            {
                case "response":
                    if (frame["success"]?.GetValue<bool>() == false)
                    {
                        yield return Fail(Field(frame, "error") ?? "pi rejected the request.");
                        yield break;
                    }
                    if (Field(frame, "id") == "state")
                    {
                        var session = Field(frame["data"], "sessionFile") ?? Field(frame["data"], "sessionId")
                            ?? throw new InvalidDataException("pi omitted its session ID.");
                        yield return new(EventKind.Session, session);
                        var prompt = new JsonObject { ["type"] = "prompt", ["id"] = "turn", ["message"] = request.Prompt };
                        if (request.Images is { Length: > 0 }) prompt["images"] = AgentContent.Blocks(request);
                        await Send(prompt, token);
                    }
                    break;
                case "message_start":
                    streamed = false;
                    break;
                case "message_update":
                    var change = frame["assistantMessageEvent"];
                    if (Field(change, "delta") is not { Length: > 0 } delta) continue;
                    if (Field(change, "type") == "text_delta")
                    {
                        streamed = true;
                        yield return new(EventKind.Text, delta);
                    }
                    else if (Field(change, "type") == "thinking_delta")
                        yield return new(EventKind.Thinking, delta);
                    break;
                case "message_end":
                    var message = frame["message"];
                    if (Field(message, "role") != "assistant") continue;
                    if (!streamed && message?["content"] is JsonArray blocks)
                        foreach (var block in blocks)
                            if (Field(block, "text") is { Length: > 0 } text)
                                yield return new(EventKind.Text, text);
                    if (message?["usage"] is { } usage)
                        yield return Usage(usage, "input", "output");
                    failure = Field(message, "stopReason") is "error" or "aborted"
                        ? Field(message, "errorMessage") ?? "pi stopped." : null;
                    break;
                case "tool_execution_start":
                    yield return Tool(Field(frame, "toolName") ?? "Tool", frame["args"]);
                    break;
                case "tool_execution_end":
                    string status = frame["isError"]?.GetValue<bool>() == true ? "failed" : "completed";
                    yield return Tool($"{Field(frame, "toolName")} · {status}", (frame["result"] as JsonObject)?["content"]);
                    break;
                case "extension_ui_request":
                    if (Field(frame, "method") == "notify" && Field(frame, "message") is { } notice)
                        yield return new(EventKind.Status, notice);
                    else if (Field(frame, "method") is "confirm" or "select" or "input" or "editor")
                    {
                        var reply = new JsonObject { ["type"] = "extension_ui_response", ["id"] = frame["id"]?.DeepClone() };
                        if (Field(frame, "method") == "confirm")
                            reply["confirmed"] = await approve($"{Field(frame, "title")}\n{Field(frame, "message")}", token);
                        else
                            reply["cancelled"] = true;
                        await Send(reply, token);
                    }
                    break;
                case "agent_end" when frame["willRetry"]?.GetValue<bool>() != true:
                    Completed = true;
                    if (failure != null) yield return Fail(failure);
                    yield break;
            }
        }
    }
}
