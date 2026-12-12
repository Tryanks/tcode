using System.Runtime.CompilerServices;
using System.Text.Json.Nodes;

namespace Tcode;

internal sealed partial class NativeTurn(AgentRequest request, TextWriter input, TextReader output, Approve approve)
{
    private string? codexThread;
    private string? codexTurn;
    public bool Completed { get; private set; }

    public async Task InterruptAsync()
    {
        JsonObject? frame = request.Provider switch
        {
            Harness.Codex when codexThread != null && codexTurn != null => new()
            {
                ["id"] = 4,
                ["method"] = "turn/interrupt",
                ["params"] = new JsonObject { ["threadId"] = codexThread, ["turnId"] = codexTurn }
            },
            Harness.Claude => new()
            {
                ["type"] = "control_request",
                ["request_id"] = "cancel",
                ["request"] = new JsonObject { ["subtype"] = "interrupt" }
            },
            Harness.Pi => new() { ["type"] = "abort" },
            _ => null
        };
        if (frame == null) return;
        using var timeout = new CancellationTokenSource(TimeSpan.FromMilliseconds(300));
        try { await Send(frame, timeout.Token).ConfigureAwait(false); }
        catch (Exception error) when (error is IOException or OperationCanceledException or ObjectDisposedException) { }
    }

    public IAsyncEnumerable<AgentEvent> Stream(CancellationToken token) => request.Provider switch
    {
        Harness.Claude => Claude(token),
        Harness.Codex => Codex(token),
        Harness.Pi => Pi(token),
        _ => throw new NotSupportedException(request.Provider.ToString())
    };

    private Task Send(JsonObject frame, CancellationToken token) =>
        input.WriteLineAsync(frame.ToJsonString().AsMemory(), token);

    private async IAsyncEnumerable<JsonObject> Read([EnumeratorCancellation] CancellationToken token)
    {
        while (await output.ReadLineAsync(token).ConfigureAwait(false) is { } line)
        {
            token.ThrowIfCancellationRequested();
            if (string.IsNullOrWhiteSpace(line)) continue;
            if (JsonNode.Parse(line) is not JsonObject frame)
                throw new InvalidDataException($"{request.Provider} sent an invalid message.");
            yield return frame;
        }
    }

    private static string? Field(JsonNode? obj, string key) => obj is JsonObject map ? map[key]?.ToString() : null;

    private static AgentEvent Tool(string name, JsonNode? content)
    {
        string? body = content is JsonArray parts
            ? string.Join("\n", parts.Select(p => Field(p, "text") ?? Field(p, "type") ?? p?.ToString()))
            : content?.ToString();
        if (body is { Length: > 32768 })
        {
            int limit = char.IsHighSurrogate(body[32767]) ? 32767 : 32768;
            body = body[..limit] + "\n… (output truncated)";
        }
        return new(EventKind.Tool, string.IsNullOrEmpty(body) ? name : $"{name}\n{body}");
    }

    private static AgentEvent Usage(JsonNode usage, string inputKey, string outputKey) =>
        new(EventKind.Usage, $"↑ {Field(usage, inputKey) ?? "–"}  ↓ {Field(usage, outputKey) ?? "–"}");

    private AgentEvent Fail(string message)
    {
        Completed = true;
        return new(EventKind.Error, message);
    }
}
