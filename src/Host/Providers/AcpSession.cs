using System.Text;
using System.Text.Json.Nodes;
using static Tcode.Host.Providers.ProviderJson;

namespace Tcode.Host.Providers;

internal partial class AcpSession : PipeSession
{
    protected readonly AcpOptions Registry;
    protected readonly Dictionary<string, string> Children = [];
    protected readonly Dictionary<string, JsonObject> Calls = [];
    private readonly Dictionary<string, (string Request, Func<CancellationToken, Task> Cancel)> pending = [];
    private readonly AcpClient? client;
    private string? instructions;
    private JsonArray registered = [];
    private JsonArray? previousModels;
    private bool opening = true;
    protected bool Opening => opening;
    private bool loading;
    private long generation;
    protected string NativeId { get; private set; } = "";
    protected bool HasRequests => pending.Count > 0;
    protected JsonObject Initialization { get; private set; } = new();
    protected JsonObject Capabilities => Initialization.Object("agentCapabilities") ?? new();
    protected JsonObject PromptCapabilities => Capabilities.Object("promptCapabilities") ?? new();
    protected string Name => Profile.Settings.Text("name") ?? Profile.Harness.Name;
    protected virtual bool AcceptsMcp => Capabilities.Object("mcpCapabilities").Flag("http") ||
        Initialization.Object("agentInfo").Text("name") == "Antigravity ACP Server";
    protected virtual bool ClientServices => !Launch.Extras.Flag("catalog_probe");
    protected virtual JsonObject? ClientMeta => null;
    protected virtual HarnessCommand Prepare() => Command;
    protected virtual string? ResumeKey => Profile.Kind == "acp" ? "acp_session_id" : "session_id";

    internal AcpSession(SessionBinding binding) : base(binding)
    {
        Registry = new(Profile.Kind);
        if (ClientServices) client = new AcpClient(Cwd, Stopping, Written);
    }

    protected async Task ConnectAsync(CancellationToken cancel)
    {
        var command = Prepare();
        await OpenAsync(command with { Secrets = [.. command.Secrets, .. Servers.Select(server => server.Bearer)] }, cancel, true);
        var caps = new JsonObject
        {
            ["fs"] = new JsonObject { ["readTextFile"] = ClientServices, ["writeTextFile"] = ClientServices },
            ["terminal"] = ClientServices
        };
        if (ClientMeta is { } meta) caps["_meta"] = meta;
        Initialization = await Pipe.RequestAsync("initialize", new JsonObject
        {
            ["protocolVersion"] = 1, ["clientCapabilities"] = caps, ["clientInfo"] = new JsonObject
            {
                ["name"] = "tcode", ["title"] = "Tcode", ["version"] = typeof(ProviderModule).Assembly.GetName().Version?.ToString(3)
            }
        }, cancel);
        if (Initialization.Number("protocolVersion") != 1) throw new InvalidDataException($"{Name} does not support ACP version 1.");
        if (Servers.Count == 0) return;
        if (!AcceptsMcp)
        {
            Emit(AgentKind.McpServersNotAttached);
            Warn($"{Name} did not advertise HTTP MCP. Tcode's tools are unavailable for this session.");
            return;
        }
        registered = Servers.Select(server => new JsonObject
        {
            ["name"] = server.Name, ["type"] = "http", ["url"] = server.Url.AbsoluteUri,
            ["headers"] = new JsonArray(new JsonObject { ["name"] = "Authorization", ["value"] = "Bearer " + server.Bearer })
        }).Copies();
        if (ProviderCapabilities.For(Profile.Kind).Text("instruction_channel") == "per_prompt_user_block")
            instructions = Launch.Instructions;
    }

    protected virtual JsonObject SessionParameters(string? session)
    {
        var data = new JsonObject { ["cwd"] = Cwd, ["mcpServers"] = registered.DeepClone() };
        if (session is not null) data["sessionId"] = session;
        return data;
    }

    protected virtual string AuthError()
    {
        var methods = string.Join(", ", Initialization.Rows("authMethods").Select(row => row.Text("name")).OfType<string>());
        return $"{Name} requires authentication. " + (methods.Length == 0 ? "" : $"Available methods include {methods}. ") +
            "Sign in using the agent CLI or configure its environment in Harnesses.";
    }

    protected virtual async Task<bool> AuthenticateAsync(CancellationToken cancel)
    {
        var method = Initialization.Rows("authMethods").FirstOrDefault(row => row.Text("type") is null or "agent");
        if (method.Text("id") is not { } id) return false;
        await Pipe.RequestAsync("authenticate", new JsonObject { ["methodId"] = id }, cancel);
        return true;
    }

    protected async Task<JsonObject> OpenNativeAsync(string method, string? id, CancellationToken cancel, bool probe = false)
    {
        bool tried = probe;
        while (true)
        {
            try
            {
                loading = method == "session/load";
                var result = await Pipe.RequestAsync(method, SessionParameters(id), cancel);
                NativeId = result.Text("sessionId") ?? id ?? throw new InvalidDataException($"{Name} omitted its session ID.");
                return result;
            }
            catch (RpcFailure e) when (e.Code == -32000)
            {
                if (tried) throw new ProtocolException("provider_not_authenticated", AuthError());
                tried = true;
                try
                {
                    if (!await AuthenticateAsync(cancel)) throw new ProtocolException("provider_not_authenticated", AuthError());
                }
                catch (RpcFailure failure) { throw new ProtocolException("provider_not_authenticated", AuthError() + " " + failure.Message); }
            }
            finally { loading = false; }
        }
    }

    protected virtual async Task<JsonObject> EstablishAsync(CancellationToken cancel)
    {
        if (ForkPoint is not null) throw new ProtocolException("unsupported", $"{Name} cannot fork this session.");
        if (ResumeKey is { } key && Resume(key) is { } id)
        {
            if (Capabilities.Object("sessionCapabilities")?["resume"] is not null)
                try { return await OpenNativeAsync("session/resume", id, cancel, true); }
                catch (Exception e) when (e is RpcFailure or ProtocolException) { Warn(e.Message); }
            if (Capabilities.Flag("loadSession"))
                try { return await OpenNativeAsync("session/load", id, cancel, true); }
                catch (Exception e) when (e is RpcFailure or ProtocolException) { Warn(e.Message); }
            Warn($"{Name} could not resume the previous conversation. Starting a new one.");
        }
        return await OpenNativeAsync("session/new", null, cancel);
    }

    internal virtual async Task<(JsonArray Models, JsonArray Options)> ProbeAsync(CancellationToken cancel)
    {
        await ConnectAsync(cancel);
        var session = await OpenNativeAsync("session/new", null, cancel, true);
        Registry.Ingest(session);
        return (Registry.Models, Registry.Descriptors);
    }

    internal override async Task StartAsync(CancellationToken cancel)
    {
        await ConnectAsync(cancel);
        var data = await EstablishAsync(cancel);
        Registry.Ingest(data);
        await RestoreAsync(cancel);
        var cursor = new JsonObject { [ResumeKey ?? "session_id"] = NativeId };
        if (Profile.Kind == "acp") cursor["acp_agent_id"] = Profile.Id;
        Model = Registry.Model ?? Model;
        Connected(NativeId, cursor);
        opening = false;
        OptionsChanged();
        await ReadyAsync(cancel);
    }

    protected virtual Task ReadyAsync(CancellationToken cancel) => Task.CompletedTask;

    private async Task RestoreAsync(CancellationToken cancel)
    {
        if (Model is not null && Registry.Get(AcpOptions.ModelId) is not null && Registry.Model != Model)
            try { await ChangeAsync(AcpOptions.ModelId, Model, cancel); }
            catch (RpcFailure error) { Warn(error.Message); }
        foreach (var row in Options.OfType<JsonObject>().ToList())
        {
            if (row.Text("id") is not { } key || row["value"] is not { } value || Registry.Get(key) is not { } setting ||
                JsonNode.DeepEquals(value, setting.Value)) continue;
            try { await ChangeAsync(key, value, cancel); }
            catch (RpcFailure error) { Warn(error.Message); }
        }
    }

    private async Task ChangeAsync(string id, JsonNode value, CancellationToken cancel)
    {
        var entry = Registry.Get(id) ?? throw new RpcFailure($"The current agent does not offer {id}.");
        if (JsonNode.DeepEquals(value, entry.Value)) return;
        if (entry.Descriptor.Rows("options").Any(choice => choice.Text("apply") == "restart" &&
                (JsonNode.DeepEquals(choice["value"], value) || JsonNode.DeepEquals(choice["value"], entry.Value))))
            throw new RpcFailure("The selected mode requires restarting this session.");
        var fields = new JsonObject { ["sessionId"] = NativeId };
        if (entry.ConfigId is { } config)
        {
            fields["configId"] = config;
            fields["value"] = value.DeepClone();
            var data = await Pipe.RequestAsync("session/set_config_option", fields, cancel);
            if (data["configOptions"] is JsonArray) Registry.Ingest(data);
            else Registry.Changed(id, value);
        }
        else
        {
            var model = id == AcpOptions.ModelId;
            fields[model ? "modelId" : "modeId"] = value.DeepClone();
            await Pipe.RequestAsync(model ? "session/set_model" : "session/set_mode", fields, cancel);
            Registry.Changed(id, value);
        }
        if (!opening) OptionsChanged();
    }

    protected void OptionsChanged()
    {
        if (opening) return;
        if (Registry.Model is { } model && Model != model)
        {
            Model = model;
            Emit(AgentKind.SessionModel, new JsonObject { ["model"] = model });
        }
        if (Profile.Kind == "acp")
        {
            var models = Registry.Models;
            if (!JsonNode.DeepEquals(previousModels, models))
            {
                previousModels = models;
                Emit(AgentKind.ProviderModels, new JsonObject { ["models"] = models });
            }
        }
        ReportOptions(Registry.Descriptors, Registry.Selections);
    }

    internal static JsonArray Prompt(JsonObject fields, JsonObject caps, string? instructions)
    {
        static bool IsText(string mime) => mime.StartsWith("text/") || mime is "application/json" or "application/xml" or "application/yaml"
            or "application/toml" or "application/javascript" or "image/svg+xml";
        var (text, files) = ProviderContent.Fold(fields, mime =>
            ProviderContent.Image(mime) ? caps.Flag("image") : mime.StartsWith("audio/") ? caps.Flag("audio") :
            caps.Flag("embeddedContext") && (mime == "application/pdf" || IsText(mime)));
        var content = new JsonArray();
        if (text.Length > 0 || files.Length == 0) content.Add(new JsonObject { ["type"] = "text", ["text"] = text });
        foreach (var file in files)
        {
            var mime = file.Required("media_type");
            var bytes = file.Required("data_base64");
            if (ProviderContent.Image(mime) || mime.StartsWith("audio/"))
            {
                content.Add(new JsonObject { ["type"] = ProviderContent.Image(mime) ? "image" : "audio", ["data"] = bytes, ["mimeType"] = mime });
                continue;
            }
            var resource = new JsonObject
            {
                ["mimeType"] = mime, ["uri"] = file.Text("source_path") is { } path
                    ? new Uri(Path.GetFullPath(path)).AbsoluteUri : "attachment:file"
            };
            if (IsText(mime)) resource["text"] = new UTF8Encoding(false, true).GetString(Convert.FromBase64String(bytes));
            else resource["blob"] = bytes;
            content.Add(new JsonObject { ["type"] = "resource", ["resource"] = resource });
        }
        if (!string.IsNullOrWhiteSpace(instructions) && !text.StartsWith('/'))
            content.Add(new JsonObject { ["type"] = "text", ["text"] = instructions });
        return content;
    }

    protected override async Task HandleAsync(SessionCommand command, CancellationToken cancel)
    {
        var fields = command.Fields;
        switch (command.Kind)
        {
            case SessionVerb.SendTurn:
                await SubmitPromptAsync(fields, false, cancel);
                break;
            case SessionVerb.Interrupt:
                await CancelPendingAsync(cancel);
                await Pipe.NotifyAsync("session/cancel", new JsonObject { ["sessionId"] = NativeId }, cancel);
                break;
            case SessionVerb.SetOption when fields["value"] is { } value:
                try { await ChangeAsync(fields.Required("id"), value, cancel); }
                catch (RpcFailure e) { Warn(e.Message); OptionsChanged(); }
                break;
            case SessionVerb.ApplySettings:
                try
                {
                    if (fields.Text("model") is { } model && model != Model) await ChangeAsync(AcpOptions.ModelId, model, cancel);
                    foreach (var selection in fields.Rows("option_selections"))
                        if (selection.Text("id") is { } key && selection["value"] is { } next && Registry.Get(key) is not null)
                            await ChangeAsync(key, next, cancel);
                    Applied(true);
                }
                catch (RpcFailure e) { Warn(e.Message); Applied(false); }
                break;
            default: throw Unsupported(command);
        }

    }

    protected async Task SubmitPromptAsync(JsonObject fields, bool steer, CancellationToken cancel)
    {
        var prompt = Prompt(fields, PromptCapabilities, steer ? null : instructions);
        var turn = steer ? TurnId : NewId("turn");
        string? request = steer ? fields.Required("request_id") : null;
        if (turn is null) { Steered(request!, false); return; }
        var sequence = ++generation;
        var written = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        Observe(SendPromptAsync());
        await written.Task.WaitAsync(cancel);

        async Task SendPromptAsync()
        {
            JsonObject? response = null;
            string? failure = null;
            try
            {
                response = await Pipe.RequestAsync("session/prompt", new JsonObject
                {
                    ["sessionId"] = NativeId, ["prompt"] = prompt
                }, Stopping, true, () =>
                {
                    if (steer) Steered(request!, true);
                    else
                    {
                        Begin(turn);
                        PromptAccepted(fields);
                    }
                    written.TrySetResult();
                });
            }
            catch (Exception e)
            {
                if (written.TrySetException(e)) return;
                failure = e.Message;
            }
            if (generation == sequence && TurnId == turn) await CompletePromptAsync(response, failure);
        }
    }

    protected virtual void PromptAccepted(JsonObject fields) { }
    internal virtual bool FailedInStream => false;

    protected virtual async Task CompletePromptAsync(JsonObject? response, string? failure)
    {
        FlushText();
        if (pending.Count > 0) await CancelPendingAsync(Stopping);
        var reason = response.Text("stopReason");
        if (reason == "cancelled" || Interrupted) { Finish("interrupted"); return; }
        if (response.Object("usage") is { } report)
        {
            var usage = ProviderContent.Usage(report.Number("inputTokens"), report.Number("outputTokens"),
                report.Number("cachedReadTokens"), LastUsage.Number("used_tokens"), LastUsage.Number("context_window"));
            var perTurn = Profile.Kind == "antigravity";
            usage["total_processed_tokens"] = perTurn ? null : report.Number("totalTokens");
            usage["turn_processed_tokens"] = perTurn ? report.Number("totalTokens") : null;
            usage["cost_usd"] = LastUsage?["cost_usd"]?.DeepClone();
            Usage(usage);
        }
        failure ??= reason switch
        {
            "end_turn" => null, "refusal" => "The agent declined to continue this turn.",
            "max_tokens" => "The agent reached the token limit.", "max_turn_requests" => "The agent reached its request limit.",
            _ => $"The agent stopped ({reason ?? "unknown reason"})."
        };
        if (failure is not null) Error(failure);
        Finish(failure is null && !FailedInStream ? "completed" : "failed");
    }

    protected override async Task BeforeCloseAsync()
    {
        if (NativeId.Length == 0 || Capabilities.Object("sessionCapabilities")?["close"] is null) return;
        using var timeout = new CancellationTokenSource(TimeSpan.FromMilliseconds(750));
        await Pipe.RequestAsync("session/close", new JsonObject { ["sessionId"] = NativeId }, timeout.Token);
    }

    public override void ForceStop()
    {
        client?.Stop();
        base.ForceStop();
    }

    protected override async ValueTask CloseAsync()
    {
        if (client is not null) await client.DisposeAsync();
        await base.CloseAsync();
    }
}
