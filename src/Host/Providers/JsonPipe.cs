using System.Text.Json.Nodes;

namespace Tcode.Host.Providers;

internal sealed class RpcFailure(string message, int? code = null) : Exception(message)
{
    internal int? Code { get; } = code;
}

internal sealed class JsonPipe : IAsyncDisposable
{
    private readonly HarnessProcess process;
    private readonly HarnessCommand command;
    private readonly bool versioned;
    private readonly CancellationTokenSource lifetime;
    private readonly Dictionary<string, TaskCompletionSource<JsonNode?>> pending = [];
    private Task? reader;
    private long sequence;
    private bool ended;
    internal Func<JsonObject, ValueTask>? Message { get; set; }
    internal Action<string>? Diagnostic { get; set; }
    internal Action<string?>? Closed { get; set; }

    private JsonPipe(HarnessProcess process, HarnessCommand command, bool versioned, CancellationTokenSource lifetime)
    {
        this.process = process;
        this.command = command;
        this.versioned = versioned;
        this.lifetime = lifetime;
    }

    internal static async Task<JsonPipe> OpenAsync(HarnessCommand command, bool versioned, CancellationToken cancel)
    {
        var lifetime = CancellationTokenSource.CreateLinkedTokenSource(cancel);
        try
        {
            var process = await HarnessProcess.StartAsync(command, lifetime.Token);
            return new JsonPipe(process, command, versioned, lifetime);
        }
        catch { lifetime.Dispose(); throw; }
    }

    internal void StartReading() => reader ??= ReadAsync();

    internal async Task<JsonObject> RequestAsync(string method, JsonObject args, CancellationToken cancel, bool prompt = false, Action? sent = null)
    {
        var id = ++sequence;
        var message = new JsonObject { ["method"] = method, ["params"] = args, ["id"] = id };
        var reply = await ExchangeAsync(id.ToString(), message, cancel, prompt, sent);
        return reply as JsonObject ?? (reply is null ? new JsonObject() : new JsonObject { ["data"] = reply });
    }

    internal async Task<JsonNode?> ExchangeAsync(string id, JsonObject payload, CancellationToken cancel, bool prompt = false, Action? sent = null)
    {
        if (ended) throw new EndOfStreamException("The provider stream has closed.");
        var source = new TaskCompletionSource<JsonNode?>(TaskCreationOptions.RunContinuationsAsynchronously);
        pending.Add(id, source);
        try
        {
            await WriteAsync(payload, cancel);
            sent?.Invoke();
            return prompt ? await source.Task.WaitAsync(cancel) : await source.Task.WaitAsync(TimeSpan.FromSeconds(90), cancel);
        }
        finally { pending.Remove(id); }
    }

    internal bool Complete(string id, JsonNode? response, Exception? error = null)
    {
        if (!pending.Remove(id, out var source)) return false;
        return error is null ? source.TrySetResult(response?.DeepClone()) : source.TrySetException(error);
    }

    internal Task NotifyAsync(string method, JsonObject? args, CancellationToken cancel)
    {
        var message = new JsonObject { ["method"] = method };
        if (args is not null) message["params"] = args;
        return WriteAsync(message, cancel);
    }

    internal Task ReplyAsync(JsonNode id, JsonNode? result, CancellationToken cancel)
        => WriteAsync(new JsonObject { ["id"] = id.DeepClone(), ["result"] = result }, cancel);

    internal Task RejectAsync(JsonNode id, int code, string error, CancellationToken cancel)
        => WriteAsync(new JsonObject
        {
            ["id"] = id.DeepClone(), ["error"] = new JsonObject { ["code"] = code, ["message"] = error }
        }, cancel);

    internal Task WriteAsync(JsonObject payload, CancellationToken cancel)
    {
        if (versioned) payload["jsonrpc"] = "2.0";
        return process.WriteAsync(payload, cancel);
    }

    private async Task ReadAsync()
    {
        string? reason = null;
        try
        {
            while (await process.Output.ReadLineAsync(lifetime.Token) is { } line)
            {
                if (string.IsNullOrWhiteSpace(line)) continue;
                if (ProviderJson.ParseObject(line) is not { } message)
                {
                    Diagnostic?.Invoke(command.Redact(line));
                    continue;
                }
                if (message["id"] is { } id && message["method"] is null && message["type"] is null &&
                    (message.ContainsKey("result") || message.ContainsKey("error")))
                {
                    var exception = message.Object("error") is { } error
                        ? new RpcFailure(command.Redact(error.Text("message") ?? "The provider rejected the request."), (int?)error.Number("code")) : null;
                    Complete(id.ToString(), message["result"], exception);
                    continue;
                }
                try { if (Message is { } receive) await receive(message); }
                catch (Exception e) { Diagnostic?.Invoke(command.Redact(e.Message)); }
            }
            if (!lifetime.IsCancellationRequested)
            {
                var status = await process.ExitCodeAsync(lifetime.Token).WaitAsync(TimeSpan.FromSeconds(5));
                if (status != 0)
                {
                    var error = (await process.ErrorOutput.WaitAsync(TimeSpan.FromSeconds(2))).Trim();
                    reason = error.Length == 0 ? $"The provider exited with status {status}." : error;
                }
            }
        }
        catch (OperationCanceledException) when (lifetime.IsCancellationRequested) { }
        catch (Exception error) { reason = command.Redact(error.Message); }
        finally
        {
            ended = true;
            foreach (var waiting in pending.Values)
                waiting.TrySetException(new EndOfStreamException(reason ?? "The provider stream has closed."));
            pending.Clear();
            Closed?.Invoke(reason);
        }
    }

    internal void Stop() => process.Stop();

    public async ValueTask DisposeAsync()
    {
        if (!ended && !process.Exited)
        {
            try { process.EndInput(); }
            catch (IOException) { }
            if (reader is not null)
            {
                try { await reader.WaitAsync(TimeSpan.FromMilliseconds(800)); }
                catch (TimeoutException) { }
            }
        }
        await lifetime.CancelAsync();
        if (reader is not null) await reader;
        await process.DisposeAsync();
        lifetime.Dispose();
    }
}
