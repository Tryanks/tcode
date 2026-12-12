using System.Runtime.CompilerServices;
using System.Text.Json.Nodes;

namespace Tcode;

internal sealed partial class NativeTurn
{
    private async IAsyncEnumerable<AgentEvent> Codex([EnumeratorCancellation] CancellationToken token)
    {
        await Call(1, "initialize", new()
        {
            ["clientInfo"] = new JsonObject { ["name"] = "tcode", ["title"] = "Tcode", ["version"] = typeof(CliAgent).Assembly.GetName().Version?.ToString() }
        });

        var streamed = new HashSet<string>();
        await foreach (var frame in Read(token))
        {
            string? method = Field(frame, "method");
            if (method == null)
            {
                if (frame["error"] is { } error)
                {
                    yield return Fail(Field(error, "message") ?? error.ToString());
                    yield break;
                }
                switch (Field(frame, "id"))
                {
                    case "1":
                        await Send(new() { ["method"] = "initialized" }, token);
                        var options = new JsonObject { ["cwd"] = Path.GetFullPath(request.Directory) };
                        if (!string.IsNullOrWhiteSpace(request.Model)) options["model"] = request.Model;
                        if (!string.IsNullOrWhiteSpace(request.SessionId)) options["threadId"] = request.SessionId;
                        await Call(2, options.ContainsKey("threadId") ? "thread/resume" : "thread/start", options);
                        break;
                    case "2":
                        codexThread = Field(frame["result"]?["thread"], "id")
                            ?? throw new InvalidDataException("Codex omitted the thread ID.");
                        yield return new(EventKind.Session, codexThread);
                        await Call(3, "turn/start", new() { ["threadId"] = codexThread, ["input"] = AgentContent.Blocks(request) });
                        break;
                    case "3":
                        codexTurn = Field(frame["result"]?["turn"], "id") ?? codexTurn;
                        break;
                }
                continue;
            }

            JsonNode data = frame["params"] ?? new JsonObject();
            if (frame["id"] is { } id)
            {
                await CodexRequest(method, data, id, token);
                continue;
            }
            if (codexThread is null || Field(data, "threadId") is { } origin && origin != codexThread)
                continue;
            if (method != "turn/started" && Field(data, "turnId") is { } owner && owner != codexTurn)
                continue;
            switch (method)
            {
                case "turn/started":
                    codexTurn = Field(data["turn"], "id") ?? codexTurn;
                    break;
                case "item/agentMessage/delta":
                case "item/plan/delta":
                    if (Field(data, "delta") is { Length: > 0 } delta)
                    {
                        streamed.Add(Field(data, "itemId") ?? "");
                        yield return new(EventKind.Text, delta);
                    }
                    break;
                case "item/reasoning/summaryTextDelta":
                case "item/reasoning/textDelta":
                    if (Field(data, "delta") is { } thought)
                        yield return new(EventKind.Thinking, thought);
                    break;
                case "item/started":
                case "item/completed":
                    var item = data["item"];
                    var type = Field(item, "type");
                    if (type is "agentMessage" or "plan")
                    {
                        if (method == "item/completed" && !streamed.Contains(Field(item, "id") ?? "") &&
                            Field(item, "text") is { Length: > 0 } text)
                            yield return new(EventKind.Text, text);
                    }
                    else if (type is "commandExecution" or "fileChange" or "mcpToolCall" or "webSearch" or
                        "dynamicToolCall" or "collabAgentToolCall" or "imageView" or "imageGeneration")
                    {
                        string detail = Field(item, "command") ?? Field(item, "tool") ?? Field(item, "query")
                            ?? Field(item, "path") ?? type;
                        var result = item?["aggregatedOutput"] ?? item?["changes"] ?? (item?["result"] as JsonObject)?["content"]
                            ?? item?["error"] ?? item?["arguments"];
                        yield return Tool($"{detail} · {Field(item, "status") ?? method}", result);
                    }
                    break;
                case "thread/tokenUsage/updated":
                    if (codexTurn != null && data["tokenUsage"]?["last"] is { } usage)
                        yield return Usage(usage, "inputTokens", "outputTokens");
                    break;
                case "error":
                    if (data["willRetry"]?.GetValue<bool>() == true)
                        yield return new(EventKind.Status, Field(data["error"], "message") ?? "Retrying…");
                    else
                    {
                        yield return Fail(Field(data["error"], "message") ?? "Codex failed.");
                        yield break;
                    }
                    break;
                case "turn/completed":
                    Completed = true;
                    if (Field(data["turn"], "status") is "failed" or "interrupted")
                        yield return Fail(Field(data["turn"]?["error"], "message") ?? "Codex stopped.");
                    yield break;
            }
        }

        Task Call(int id, string method, JsonObject parameters) =>
            Send(new() { ["id"] = id, ["method"] = method, ["params"] = parameters }, token);
    }

    private async Task CodexRequest(string method, JsonNode data, JsonNode id, CancellationToken token)
    {
        var response = new JsonObject { ["id"] = id.DeepClone() };
        switch (method)
        {
            case "item/commandExecution/requestApproval":
            case "item/fileChange/requestApproval":
                var accepted = await approve($"{method}\n{data}", token);
                response["result"] = new JsonObject { ["decision"] = accepted ? "accept" : "decline" };
                break;
            case "item/permissions/requestApproval":
                var permissions = data["permissions"] is JsonObject requested && await approve($"{method}\n{data}", token)
                    ? requested.DeepClone() : new JsonObject();
                response["result"] = new JsonObject { ["permissions"] = permissions, ["scope"] = "turn" };
                break;
            default:
                response["error"] = new JsonObject { ["code"] = -32601, ["message"] = $"Unsupported request {method}" };
                break;
        }
        await Send(response, token);
    }
}
