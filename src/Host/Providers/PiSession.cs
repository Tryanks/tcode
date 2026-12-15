using System.Text.Json.Nodes;
using static Tcode.Host.Providers.ProviderJson;

namespace Tcode.Host.Providers;

internal sealed partial class PiSession(SessionBinding binding) : PipeSession(binding)
{
    private string? registrationFile;
    private string? instructionsFile;
    private string? sessionFile;
    private string? requestedThinking;
    private string? lastEntry;
    private long? window;
    private readonly Dictionary<string, CancellationTokenSource> dialogs = [];
    private readonly SemaphoreSlim checkpoint = new(1, 1);

    private static async Task<JsonObject> RequestAsync(JsonPipe pipe, string command, JsonObject? data, CancellationToken cancel, bool prompt = false)
    {
        var id = Guid.NewGuid().ToString("N");
        var request = data ?? new();
        request["id"] = id;
        request["type"] = command;
        return await pipe.ExchangeAsync(id, request, cancel, prompt) as JsonObject ?? new();
    }

    private Task<JsonObject> SendAsync(string command, JsonObject? data, CancellationToken cancel)
        => RequestAsync(Pipe, command, data, cancel);

    private static void Response(JsonPipe pipe, JsonObject data)
    {
        if (data.Text("id") is not { } id) return;
        pipe.Complete(id, data["data"], data.Flag("success") ? null : new RpcFailure(data.Text("error") ?? "pi rejected the request."));
    }

    internal static async Task<JsonArray> ModelsAsync(HarnessCommand command, CancellationToken cancel)
    {
        await using var pipe = await JsonPipe.OpenAsync(command.Append("--mode", "rpc", "--no-session"), false, cancel);
        pipe.Message = data =>
        {
            if (data.Text("type") == "response") Response(pipe, data);
            return ValueTask.CompletedTask;
        };
        pipe.StartReading();
        var state = await RequestAsync(pipe, "get_state", null, cancel);
        return Models(state, await RequestAsync(pipe, "get_available_models", null, cancel));
    }

    internal static JsonArray Models(JsonObject state, JsonObject catalog)
    {
        var current = WireId(state.Object("model"));
        var models = new JsonArray();
        foreach (var model in catalog.Rows("models"))
        {
            if (WireId(model) is not { } id) continue;
            var descriptors = new JsonArray();
            if (model.Flag("reasoning"))
            {
                var levels = model.Object("thinkingLevelMap");
                var choices = new JsonArray();
                foreach (var level in new[] { "off", "minimal", "low", "medium", "high", "xhigh", "max" })
                {
                    if (level is "xhigh" or "max" ? levels.Text(level) is null : levels?.ContainsKey(level) == true && levels[level] is null) continue;
                    choices.Add(Choice(level, level == "xhigh" ? "Extra High" : char.ToUpperInvariant(level[0]) + level[1..]));
                }
                var first = state.Text("thinkingLevel");
                descriptors.Add(Select("reasoningEffort", "Thinking", choices, choices.Any(c => c.Text("value") == first) ? first : null, "effort"));
            }
            models.Add(ModelSpec(id, model.Text("name") ?? model.Text("id"), id == current, descriptors));
        }
        return models;
    }

    private static string? WireId(JsonObject? model)
        => model.Text("provider") is { } provider && model.Text("id") is { } id ? $"{provider}/{id}" : null;

    internal override async Task StartAsync(CancellationToken cancel)
    {
        var args = new List<string> { "--mode", "rpc" };
        var branch = Fork.Object("branch").Text("token");
        if (branch is not null && !File.Exists(branch)) throw new ProtocolException("target_not_found", "The pi branch has been removed.");
        if ((branch ?? Launch.Extras.Object("resume_cursor").Text("session_file") ?? Resume("session_id")) is { } path)
            args.AddRange(["--session", path]);
        requestedThinking = Options.Selected("reasoningEffort");
        var forking = ForkPoint is "before" or "tail";
        if (!forking && requestedThinking is not null) args.AddRange(["--thinking", requestedThinking]);
        var command = Command;
        if (!string.IsNullOrWhiteSpace(Launch.Instructions))
        {
            instructionsFile = Path.Combine(DataDirectory, $"pi-instructions-{Guid.NewGuid():N}.md");
            await PrivateFile.WriteAsync(instructionsFile, Launch.Instructions, cancel);
            args.AddRange(["--append-system-prompt", instructionsFile]);
        }
        if (Servers.Count > 0)
        {
            var registrations = new List<string>();
            foreach (var server in Servers)
            {
                var name = JsonValue.Create(server.Name)!.ToJsonString();
                var config = new JsonObject
                {
                    ["url"] = server.Url.AbsoluteUri, ["exposure"] = "direct",
                    ["headers"] = new JsonObject { ["Authorization"] = "Bearer " + server.Bearer }
                };
                registrations.Add($"pi.registerMcpServer({name},{config.ToJsonString()})");
            }
            registrationFile = Path.Combine(DataDirectory, $"pi-servers-{Guid.NewGuid():N}.mjs");
            await PrivateFile.WriteAsync(registrationFile, "export default pi => [" + string.Join(',', registrations) + "]", cancel);
            args.AddRange(["--extension", registrationFile]);
            command = command with { Secrets = [.. command.Secrets, .. Servers.Select(server => server.Bearer)] };
        }
        await OpenAsync(command.Append(args), cancel);
        if (forking)
        {
            var outcome = Checkpoint is null ? await SendAsync("clone", null, cancel)
                : await SendAsync("fork", new() { ["entryId"] = Checkpoint }, cancel);
            CheckFork(outcome);
            if (requestedThinking is not null) await SetThinkingAsync(requestedThinking, cancel);
        }
        if (Model is { } model) await SetModelAsync(model, cancel);
        var state = await SendAsync("get_state", null, cancel);
        Adopt(state);
        try { await ReadEntriesAsync(null, cancel); }
        catch (RpcFailure e) { Warn(e.Message); }
        try { await CommandsAsync(cancel); }
        catch (RpcFailure e) { Warn(e.Message); }
        Observe(RefreshModelsAsync(state));
    }

    private static void CheckFork(JsonObject outcome)
    {
        if (outcome.Flag("cancelled")) throw new RpcFailure("A pi extension cancelled the session switch.");
    }

    private async Task RefreshModelsAsync(JsonObject state)
    {
        var catalog = await SendAsync("get_available_models", null, Stopping);
        Emit(AgentKind.ProviderModels, new JsonObject { ["models"] = Models(state, catalog) });
    }

    private void Adopt(JsonObject state)
    {
        var id = state.Required("sessionId");
        var resume = new JsonObject { ["session_id"] = id };
        if ((sessionFile = state.Text("sessionFile")) is not null) resume["session_file"] = sessionFile;
        window = state.Object("model").Number("contextWindow");
        Model = WireId(state.Object("model")) ?? Model;
        Connected(id, resume);
        if (state.Text("thinkingLevel") is { } level) Thinking(level);
    }

    private void Thinking(string level)
    {
        SetSelection("reasoningEffort", level);
        ReportOptions([], new JsonArray(Selection("reasoningEffort", level)));
    }

    private async Task SetModelAsync(string model, CancellationToken cancel)
    {
        var values = model.Split('/', 2);
        if (values.Length != 2 || values.Any(string.IsNullOrWhiteSpace))
            throw new ProtocolException("invalid_model", "A pi model uses the provider/model format.");
        var result = await SendAsync("set_model", new() { ["provider"] = values[0], ["modelId"] = values[1] }, cancel);
        Model = WireId(result) ?? model;
        window = result.Number("contextWindow") ?? window;
        if (SessionId is not null) Emit(AgentKind.SessionModel, new JsonObject { ["model"] = Model });
    }

    private async Task SetThinkingAsync(string level, CancellationToken cancel)
    {
        await SendAsync("set_thinking_level", new() { ["level"] = level }, cancel);
        requestedThinking = level;
        var state = await SendAsync("get_state", null, cancel);
        if (state.Text("thinkingLevel") is { } actual) Thinking(actual);
    }

    private async Task CommandsAsync(CancellationToken cancel)
    {
        var data = await SendAsync("get_commands", null, cancel);
        var commands = new JsonArray();
        foreach (var entry in data.Rows("commands"))
        {
            if (entry.Trimmed("name") is not { } name) continue;
            bool skill = entry.Text("source") == "skill";
            commands.Add(new JsonObject
            {
                ["name"] = skill && name.StartsWith("skill:") ? name["skill:".Length..] : name,
                ["kind"] = skill ? "skill" : "command", ["description"] = entry.Text("description")
            });
        }
        Emit(AgentKind.ProviderCommands, new JsonObject { ["commands"] = commands });
    }

    private async Task ReadEntriesAsync(string? turn, CancellationToken cancel)
    {
        await checkpoint.WaitAsync(cancel);
        try
        {
            var args = new JsonObject();
            if (turn is not null && lastEntry is not null) args["since"] = lastEntry;
            var entries = (await SendAsync("get_entries", args, cancel)).Rows("entries").ToList();
            lastEntry = entries.LastOrDefault().Text("id") ?? (turn is null ? null : lastEntry);
            if (turn is null) return;
            var user = entries.FirstOrDefault(entry => entry.Text("type") == "message" && entry.Object("message").Text("role") == "user");
            if (user.Text("id") is { } key)
                Emit(AgentKind.TurnCheckpoint, new JsonObject { ["turn_id"] = turn, ["checkpoint_id"] = key });
        }
        finally { checkpoint.Release(); }
    }

    private async Task RewindAsync(SessionCommand command, CancellationToken cancel)
    {
        var fields = RewindFields(command.Fields);
        var key = fields.Required("checkpoint_id");
        bool undo = command.Kind == SessionVerb.UndoRewind;
        if (!undo && fields.Text("mode") != "conversation") throw Unsupported(command);
        var previous = sessionFile;
        JsonObject response;
        try
        {
            response = undo ? await SendAsync("switch_session", new() { ["sessionPath"] = command.Fields.Required("undo_token") }, cancel)
                : await SendAsync("fork", new() { ["entryId"] = key }, cancel);
            CheckFork(response);
        }
        catch (RpcFailure e)
        {
            RefuseRewind(command, e.Message.Contains("Invalid entry") ? "target_not_found" : "other", e.Message);
            return;
        }
        Finish("interrupted");
        var state = await SendAsync("get_state", null, cancel);
        var model = state.Object("model");
        if (requestedThinking is { } level && model.Flag("reasoning") && WireId(model) == Model
            && state.Text("thinkingLevel") != level)
        {
            try
            {
                await SendAsync("set_thinking_level", new() { ["level"] = level }, cancel);
                state = await SendAsync("get_state", null, cancel);
            }
            catch (RpcFailure error) { Warn(error.Message); }
        }
        Adopt(state);
        Observe(ReadEntriesAsync(null, Stopping));
        if (undo) Emit(AgentKind.RewindUndone, new JsonObject { ["checkpoint_id"] = key });
        else
        {
            fields["prefill"] = response.Text("text");
            fields["later_history"] = "branch";
            if (previous != sessionFile) fields["undo_token"] = previous;
            Emit(AgentKind.RewindCompleted, fields);
        }
    }

    private async Task PromptAsync(JsonObject fields, bool steer, CancellationToken cancel)
    {
        var (text, files) = ProviderContent.Fold(fields, file => file.Image, Warn);
        var data = new JsonObject { ["message"] = text };
        if (files.Length > 0) data["images"] = files.Select(file => new JsonObject
        {
            ["type"] = "image", ["data"] = file.Data, ["mimeType"] = file.MediaType
        }).Copies();
        if (steer) data["streamingBehavior"] = "steer";
        var request = steer ? fields.Required("request_id") : null;
        try
        {
            var result = await RequestAsync(Pipe, "prompt", data, cancel, true);
            if (steer) Steered(request!, true);
            else
            {
                Accepted();
                if (result.Text("disposition") == "handled" && TurnId is null) { Begin(); Finish(); }
            }
        }
        catch (RpcFailure e) when (steer) { Warn(e.Message); Steered(request!, false); }
    }

    protected override async Task HandleAsync(SessionCommand command, CancellationToken cancel)
    {
        var data = command.Fields;
        switch (command.Kind)
        {
            case SessionVerb.SendTurn: await PromptAsync(data, false, cancel); break;
            case SessionVerb.Steer: await PromptAsync(data, true, cancel); break;
            case SessionVerb.Interrupt: await AbortAsync(cancel); break;
            case SessionVerb.SetOption when data.Text("id") == "reasoningEffort":
                await SetThinkingAsync(data.Required("value"), cancel);
                break;
            case SessionVerb.ApplySettings:
                try
                {
                    if (data.Text("model") is { } model && model != Model) await SetModelAsync(model, cancel);
                    if ((data["option_selections"] as JsonArray).Selected("reasoningEffort") is { } level)
                        await SetThinkingAsync(level, cancel);
                    else requestedThinking = null;
                    Applied(true);
                }
                catch (RpcFailure e) { Warn(e.Message); Applied(false); }
                break;
            case SessionVerb.Rewind:
            case SessionVerb.UndoRewind: await RewindAsync(command, cancel); break;
            case SessionVerb.Compact: await SendAsync("compact", null, cancel); break;
            default: throw Unsupported(command);
        }
    }

    protected override async ValueTask CloseAsync()
    {
        try { await base.CloseAsync(); }
        finally
        {
            foreach (var source in dialogs.Values) source.Dispose();
            dialogs.Clear();
            try { if (registrationFile is not null) File.Delete(registrationFile); }
            finally { if (instructionsFile is not null) File.Delete(instructionsFile); }
        }
    }
}
