using System.Runtime.CompilerServices;
using System.Text.Json.Nodes;

namespace Tcode;

internal sealed class AcpAgent : IAgent
{
    public async IAsyncEnumerable<AgentEvent> Run(AgentRequest request, Approve approve,
        [EnumeratorCancellation] CancellationToken cancellation)
    {
        cancellation.ThrowIfCancellationRequested();
        if (request.Provider == Harness.Antigravity)
            request = request with
            {
                Executable = string.IsNullOrWhiteSpace(request.Executable) ? CliAgent.Executable(request.Provider) : request.Executable,
                Arguments = ["acp", .. request.Arguments ?? []]
            };
        if (string.IsNullOrWhiteSpace(request.Executable))
            throw new InvalidOperationException("Choose an executable for the ACP agent.");

        using var forceStop = new CancellationTokenSource();
        using var registration = cancellation.Register(() => forceStop.CancelAfter(TimeSpan.FromSeconds(1)));
        using var process = new AgentProcess(request, forceStop.Token);
        var session = new AcpSession(process.Output, process.Input, approve);
        await using var events = session.Run(request, cancellation).GetAsyncEnumerator();
        while (true)
        {
            bool next;
            try
            {
                next = await events.MoveNextAsync();
            }
            catch (EndOfStreamException ex) when (!cancellation.IsCancellationRequested)
            {
                throw new IOException($"ACP agent disconnected. {await process.FailureAsync()}", ex);
            }
            if (!next) break;
            yield return events.Current;
        }
        await process.FinishAsync();
    }
}

internal sealed class AcpSession(TextReader output, TextWriter input, Approve approve)
{
    private sealed class RpcError(int code, string message) : InvalidOperationException(message)
    {
        public int Code => code;
    }

    private int sequence;
    private string? sessionId;

    public async IAsyncEnumerable<AgentEvent> Run(AgentRequest request,
        [EnumeratorCancellation] CancellationToken cancellation)
    {
        using (var setup = CancellationTokenSource.CreateLinkedTokenSource(cancellation))
        {
            setup.CancelAfter(TimeSpan.FromMinutes(2));
            try
            {
                await Initialize(request, setup.Token);
            }
            catch (OperationCanceledException ex) when (!cancellation.IsCancellationRequested)
            {
                throw new TimeoutException("The agent timed out while opening an ACP session.", ex);
            }
        }

        yield return new AgentEvent(EventKind.Session, sessionId!);

        await Send("session/prompt", new JsonObject
        {
            ["sessionId"] = sessionId,
            ["prompt"] = AgentContent.Blocks(request)
        }, cancellation);
        bool finished = false;
        try
        {
            while (true)
            {
                var (result, update) = await Receive(cancellation);
                if (result is not null)
                {
                    finished = true;
                    if (result["usage"] is JsonObject usage)
                        yield return new AgentEvent(EventKind.Usage, $"↑ {usage["inputTokens"]?.ToString() ?? "–"}  ↓ {usage["outputTokens"]?.ToString() ?? "–"}");
                    var reason = (string?)result["stopReason"];
                    if (reason != "end_turn")
                        yield return new AgentEvent(EventKind.Error, $"ACP agent stopped: {reason ?? "missing stopReason"}");
                    yield break;
                }
                if (Translate(update!) is { } item) yield return item;
            }
        }
        finally
        {
            if (!finished)
            {
                using var timeout = new CancellationTokenSource(TimeSpan.FromMilliseconds(500));
                try
                {
                    await Write(new JsonObject
                    {
                        ["method"] = "session/cancel",
                        ["params"] = new JsonObject { ["sessionId"] = sessionId }
                    }, timeout.Token);
                }
                catch (Exception ex) when (ex is IOException or OperationCanceledException or ObjectDisposedException)
                {
                }
            }
        }
    }

    private async Task Initialize(AgentRequest request, CancellationToken token)
    {
        var init = await Call("initialize", new JsonObject
        {
            ["protocolVersion"] = 1,
            ["clientInfo"] = new JsonObject { ["name"] = "tcode", ["version"] = typeof(AcpAgent).Assembly.GetName().Version?.ToString() },
            ["clientCapabilities"] = new JsonObject()
        }, token);
        if ((int?)init["protocolVersion"] != 1)
            throw new InvalidDataException("The agent does not support ACP protocol version 1.");

        var capabilities = init["agentCapabilities"];
        if (request.Images is { Length: > 0 } && (bool?)capabilities?["promptCapabilities"]?["image"] != true)
            throw new NotSupportedException("This ACP agent does not support images. Remove attachments or choose another agent.");

        var methods = init["authMethods"] as JsonArray ?? [];
        if (request.Provider == Harness.Grok && methods.Any(x => (string?)x?["id"] == "xai.api_key"))
        {
            try
            {
                await Authenticate("xai.api_key", token);
            }
            catch (RpcError)
            {
            }
        }

        var cwd = Path.GetFullPath(request.Directory);
        async Task<JsonObject> Open()
        {
            var parameters = new JsonObject { ["cwd"] = cwd, ["mcpServers"] = new JsonArray() };
            if (string.IsNullOrEmpty(request.SessionId))
                return await Call("session/new", parameters, token);
            parameters["sessionId"] = request.SessionId;
            var load = (bool?)capabilities?["loadSession"] == true || request.Provider is Harness.Cursor or Harness.OpenCode;
            if (request.Provider == Harness.Grok || capabilities?["sessionCapabilities"]?["resume"] is JsonObject)
            {
                try
                {
                    return await Call("session/resume", parameters.DeepClone(), token);
                }
                catch (RpcError error) when (load && error.Code != -32000)
                {
                }
            }
            if (load) return await Call("session/load", parameters, token);
            throw new InvalidOperationException("This agent cannot reopen its previous session. Start a new conversation.");
        }

        JsonObject session;
        try
        {
            session = await Open();
        }
        catch (RpcError error) when (error.Code == -32000)
        {
            var id = request.Provider switch
            {
                Harness.Antigravity => "gemini-api-key",
                Harness.Cursor => "cursor_login",
                Harness.Grok => null,
                _ => (string?)methods.FirstOrDefault(x => x?["type"] is null || (string?)x["type"] == "agent")?["id"]
            };
            if (string.IsNullOrWhiteSpace(id)) throw;
            await Authenticate(id, token);
            session = await Open();
        }

        sessionId = string.IsNullOrEmpty(request.SessionId) ? (string?)session["sessionId"] : request.SessionId;
        if (string.IsNullOrWhiteSpace(sessionId))
            throw new InvalidDataException("ACP agent returned no session ID.");

        if (string.IsNullOrWhiteSpace(request.Model) || request.Provider == Harness.Grok) return;
        var option = (session["configOptions"] as JsonArray)?.FirstOrDefault(x =>
            (string?)x?["category"] == "model" || (string?)x?["id"] == "model");
        if (option?["id"] is JsonValue configId)
        {
            if ((string?)option["currentValue"] != request.Model)
                await Call("session/set_config_option", new JsonObject
                {
                    ["sessionId"] = sessionId, ["configId"] = (string?)configId, ["value"] = request.Model
                }, token);
        }
        else if ((string?)session["models"]?["currentModelId"] != request.Model)
            await Call("session/set_model", new JsonObject
            {
                ["sessionId"] = sessionId, ["modelId"] = request.Model
            }, token);
    }

    private Task<JsonObject> Authenticate(string method, CancellationToken token) =>
        Call("authenticate", new JsonObject { ["methodId"] = method }, token);

    private async Task<JsonObject> Call(string method, JsonNode parameters, CancellationToken token)
    {
        await Send(method, parameters, token);
        while (true)
        {
            var (result, _) = await Receive(token);
            if (result is not null) return result;
        }
    }

    private Task Send(string method, JsonNode parameters, CancellationToken token) =>
        Write(new JsonObject { ["id"] = ++sequence, ["method"] = method, ["params"] = parameters }, token);

    private async Task Write(JsonObject message, CancellationToken token)
    {
        message["jsonrpc"] = "2.0";
        await input.WriteLineAsync(message.ToJsonString().AsMemory(), token);
        await input.FlushAsync(token);
    }

    private async Task<(JsonObject? Result, JsonObject? Update)> Receive(CancellationToken token)
    {
        while (true)
        {
            token.ThrowIfCancellationRequested();
            var line = await output.ReadLineAsync(token) ?? throw new EndOfStreamException();
            if (string.IsNullOrWhiteSpace(line)) continue;
            if (JsonNode.Parse(line) is not JsonObject packet || (string?)packet["jsonrpc"] != "2.0")
                throw new InvalidDataException("Expected an ACP JSON-RPC 2.0 message.");
            if (packet["method"] is { } method)
            {
                var args = packet["params"] as JsonObject;
                var current = sessionId is not null && sessionId == (string?)args?["sessionId"];
                if (packet["id"] is { } id)
                {
                    var reply = new JsonObject { ["id"] = id.DeepClone() };
                    if ((string?)method == "session/request_permission")
                        reply["result"] = await Permission(current ? args : null, token);
                    else
                        reply["error"] = new JsonObject { ["code"] = -32601, ["message"] = "Method not found" };
                    await Write(reply, token);
                }
                else if ((string?)method == "session/update" && current &&
                         args?["update"] is JsonObject update && (bool?)args["_meta"]?["isReplay"] != true)
                    return (null, update);
                continue;
            }
            if (packet["id"] is not JsonValue idValue || !idValue.TryGetValue<int>(out var responseId) || responseId != sequence)
                throw new InvalidDataException("Unexpected response ID from ACP agent.");
            if (packet["error"] is JsonObject error)
                throw new RpcError((int?)error["code"] ?? 0, (string?)error["message"] ?? "ACP request failed.");
            return (packet["result"] as JsonObject ?? throw new InvalidDataException("Expected an ACP result."), null);
        }
    }

    private async Task<JsonObject> Permission(JsonObject? args, CancellationToken token)
    {
        var options = args?["options"] as JsonArray;
        string? Once(string kind) => (string?)options?.FirstOrDefault(x => (string?)x?["kind"] == kind)?["optionId"];
        var allow = Once("allow_once");
        var outcome = new JsonObject { ["outcome"] = "cancelled" };
        if (!string.IsNullOrWhiteSpace(allow) && args?["toolCall"] is JsonObject tool)
        {
            var title = (string?)tool["title"] ?? (string?)tool["kind"] ?? "Tool request";
            var description = tool["rawInput"] is { } raw ? $"{title}\n{raw}" : title;
            var selected = await approve(description, token).WaitAsync(token) ? allow : Once("reject_once");
            if (!string.IsNullOrWhiteSpace(selected))
                outcome = new JsonObject { ["outcome"] = "selected", ["optionId"] = selected };
        }
        return new JsonObject { ["outcome"] = outcome };
    }

    private static AgentEvent? Translate(JsonObject update)
    {
        switch ((string?)update["sessionUpdate"])
        {
            case "agent_message_chunk":
            case "agent_thought_chunk":
                var text = (string?)update["content"]?["text"];
                if (string.IsNullOrEmpty(text)) return null;
                return new AgentEvent((string?)update["sessionUpdate"] == "agent_message_chunk"
                    ? EventKind.Text : EventKind.Thinking, text);
            case "tool_call":
            case "tool_call_update":
                var title = (string?)update["title"] ?? (string?)update["toolCallId"] ?? "Tool";
                var output = (update["content"] as JsonArray)?.Select(part =>
                    (string?)part?["content"]?["text"] ?? (string?)part?["path"]);
                var summary = string.Join("\n", output ?? []);
                return new AgentEvent(EventKind.Tool, $"{title} {update["status"]}\n{summary}".Trim());
            case "plan" when update["entries"] is JsonArray entries:
                return new AgentEvent(EventKind.Status, string.Join("\n", entries.Select(x => $"{x?["status"]} · {x?["content"]}")));
            case "usage_update":
                return new AgentEvent(EventKind.Usage, $"{update["used"]} / {update["size"]} tokens");
            default:
                return null;
        }
    }
}
