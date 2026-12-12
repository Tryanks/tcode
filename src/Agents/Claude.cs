using System.Runtime.CompilerServices;
using System.Text.Json.Nodes;

namespace Tcode;

internal sealed partial class NativeTurn
{
    private async IAsyncEnumerable<AgentEvent> Claude([EnumeratorCancellation] CancellationToken token)
    {
        await Send(new()
        {
            ["type"] = "user",
            ["session_id"] = "",
            ["parent_tool_use_id"] = null,
            ["message"] = new JsonObject
            {
                ["role"] = "user",
                ["content"] = AgentContent.Blocks(request)
            }
        }, token);

        string? session = null;
        var tools = new Dictionary<string, string>();
        bool streamedText = false, streamedThought = false, anyText = false;
        await foreach (var frame in Read(token))
        {
            if (session == null && Field(frame, "session_id") is { Length: > 0 } found)
            {
                session = found;
                yield return new(EventKind.Session, found);
            }
            switch (Field(frame, "type"))
            {
                case "control_request":
                    await ClaudeApproval(frame, token);
                    break;
                case "stream_event":
                    var chunk = frame["event"];
                    if (Field(chunk, "type") == "message_start")
                        streamedText = streamedThought = false;
                    if (Field(chunk?["delta"], "text") is { Length: > 0 } text)
                    {
                        streamedText = anyText = true;
                        yield return new(EventKind.Text, text);
                    }
                    if (Field(chunk?["delta"], "thinking") is { Length: > 0 } thinking)
                    {
                        streamedThought = true;
                        yield return new(EventKind.Thinking, thinking);
                    }
                    break;
                case "assistant":
                    if (frame["message"]?["content"] is not JsonArray blocks) continue;
                    foreach (var block in blocks)
                    {
                        if (!streamedText && Field(block, "text") is { Length: > 0 } body)
                        {
                            anyText = true;
                            yield return new(EventKind.Text, body);
                        }
                        if (!streamedThought && Field(block, "thinking") is { Length: > 0 } thought)
                            yield return new(EventKind.Thinking, thought);
                        if (Field(block, "type") == "tool_use" && block != null)
                        {
                            string name = Field(block, "name") ?? "Tool";
                            if (Field(block, "id") is { } id) tools[id] = name;
                            yield return Tool(name, block["input"]);
                        }
                    }
                    break;
                case "user":
                    if (frame["message"]?["content"] is not JsonArray results) continue;
                    foreach (var part in results)
                    {
                        if (Field(part, "type") != "tool_result" || part == null) continue;
                        tools.Remove(Field(part, "tool_use_id") ?? "", out var name);
                        string status = part["is_error"]?.GetValue<bool>() == true ? "failed" : "completed";
                        yield return Tool($"{name ?? "Tool"} · {status}", part["content"]);
                    }
                    break;
                case "result":
                    if (frame["usage"] is { } usage)
                        yield return Usage(usage, "input_tokens", "output_tokens");
                    Completed = true;
                    if (frame["is_error"]?.GetValue<bool>() == true ||
                        Field(frame, "subtype") is { } subtype && subtype != "success")
                        yield return Fail(Field(frame, "result") ?? Field(frame, "errors") ?? "Claude failed.");
                    else if (!anyText && Field(frame, "result") is { Length: > 0 } result)
                        yield return new(EventKind.Text, result);
                    yield break;
            }
        }
    }

    private async Task ClaudeApproval(JsonObject frame, CancellationToken token)
    {
        var action = frame["request"];
        var response = new JsonObject { ["request_id"] = frame["request_id"]?.DeepClone() };
        if (Field(action, "subtype") == "can_use_tool" && action?["input"] is JsonObject args)
        {
            bool allow = await approve($"{Field(action, "tool_name")}\n{args}", token);
            response["subtype"] = "success";
            response["response"] = allow
                ? new JsonObject { ["behavior"] = "allow", ["updatedInput"] = args.DeepClone() }
                : new JsonObject { ["behavior"] = "deny", ["message"] = "Declined" };
        }
        else
        {
            response["subtype"] = "error";
            response["error"] = "Unsupported control request";
        }
        await Send(new() { ["type"] = "control_response", ["response"] = response }, token);
    }
}
