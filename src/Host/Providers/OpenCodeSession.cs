using System.Net;
using System.Text;
using System.Text.Json.Nodes;
using static Tcode.Host.Providers.ProviderJson;

namespace Tcode.Host.Providers;

internal sealed partial class OpenCodeSession : ProviderSession
{
    private readonly OpenCodeServer server;
    private readonly Dictionary<string, long> windows = [];
    private readonly Dictionary<string, string> steers = [];
    private readonly HashSet<string> prompts = [];
    private readonly HashSet<string> permissions = [];
    private readonly HashSet<string> forms = [];
    private readonly HashSet<string> mcp = [];
    private string nativeId;
    private string? variant;
    private string? reportedVariant;
    private string? agent;
    private bool autoApprove;
    private JsonArray agents = [];
    private JsonArray commands = [];
    private TaskCompletionSource? submitting;
    private TaskCompletionSource? current;

    internal OpenCodeSession(SessionBinding binding) : base(binding)
    {
        server = new(Command, Servers, Stopping);
        nativeId = Resume("session_id") ?? "";
        mcp.UnionWith(Servers.Select(endpoint => endpoint.Name));
        autoApprove = Options.Selected("permission_mode") == "auto";
        variant = Options.Selected("reasoningEffort");
    }

    private static string SessionRoute(string id) => "/api/session/" + Uri.EscapeDataString(id);
    private string Route(string operation) => SessionRoute(nativeId) + "/" + operation;

    private static string? NameOf(JsonNode? model)
        => model.Trimmed("providerID") is { } provider && model.Trimmed("id") is { } id ? $"{provider}/{id}" : null;

    internal static JsonObject? Reference(string? model, string? effort)
    {
        if (model?.Split('/', 2) is not [string provider, string id] || provider.Length == 0 || id.Length == 0) return null;
        var result = new JsonObject { ["providerID"] = provider, ["id"] = id };
        if (!string.IsNullOrWhiteSpace(effort)) result["variant"] = effort;
        return result;
    }

    internal static JsonArray Models(JsonObject entries, JsonNode? preferred)
    {
        var models = new JsonArray();
        foreach (var model in entries.Rows("data"))
        {
            if (!model.Flag("enabled", true) || model.Text("status") == "deprecated" ||
                model.Text("type") is not (null or "chat") || NameOf(model) is not { } id) continue;
            var choices = model.Rows("variants").Select(row => row.Trimmed("id")).OfType<string>()
                .Select(value => Choice(value, char.ToUpperInvariant(value[0]) + value[1..])).Copies();
            var options = new JsonArray();
            if (choices.Count > 0) options.Add(Select("reasoningEffort", "Thinking", choices, null, "effort"));
            models.Add(ModelSpec(id, model.Text("name") ?? model.Text("id"), id == NameOf(preferred), options));
        }
        return models;
    }

    private async Task InitializeAsync(CancellationToken cancel)
    {
        using var timeout = CancellationTokenSource.CreateLinkedTokenSource(cancel, Stopping);
        timeout.CancelAfter(TimeSpan.FromSeconds(60));
        try
        {
            await server.StartAsync(timeout.Token);
            while (!(await server.GetAsync("/api/plugin", timeout.Token)).Rows("data").Any())
                while ((await server.NextAsync(timeout.Token)).Text("type") != "plugin.updated") { }
        }
        catch (OperationCanceledException) when (!cancel.IsCancellationRequested && !Stopping.IsCancellationRequested)
        {
            throw new TimeoutException("OpenCode did not load its plugins within 60 seconds.");
        }
    }

    internal async Task<JsonArray> ProbeAsync(CancellationToken cancel)
    {
        await InitializeAsync(cancel);
        var models = await server.GetAsync("/api/model", cancel);
        return Models(models, (await server.GetAsync("/api/model/default", cancel))["data"]);
    }

    internal override async Task StartAsync(CancellationToken cancel)
    {
        await InitializeAsync(cancel);
        var requested = Reference(Model, variant);
        var selected = Options.Selected("agent");
        JsonObject result;
        if (Resume("session_id") is { } prior)
        {
            var route = SessionRoute(prior);
            if (ForkPoint is null) result = await server.GetAsync(route, cancel);
            else
            {
                if (ForkPoint == "branch") throw new NotSupportedException("OpenCode does not keep alternate branches.");
                var checkpoint = Checkpoint ?? (await server.GetAsync(route, cancel)).Object("data").Object("revert").Text("messageID");
                var fork = new JsonObject();
                if (checkpoint is not null) fork["before"] = checkpoint;
                result = await server.PostAsync(route + "/fork", fork, cancel);
            }
        }
        else
        {
            var create = new JsonObject();
            if (requested is not null) create["model"] = requested;
            if (selected is not null) create["agent"] = selected;
            result = await server.PostAsync("/api/session", create, cancel);
        }
        var session = result.Object("data") ?? throw new InvalidDataException("OpenCode did not return a session.");
        nativeId = session.Required("id");
        if (session.Object("location").Text("directory") is { } directory && Resume("session_id") is not null &&
            !Path.GetFullPath(directory).Equals(Path.GetFullPath(Cwd), OperatingSystem.IsWindows() ?
                StringComparison.OrdinalIgnoreCase : StringComparison.Ordinal))
        {
            server.Directory = directory;
            await MoveAsync(Cwd, cancel);
        }
        Model = NameOf(session["model"]);
        reportedVariant = session.Object("model").Text("variant");
        if (requested is not null) await SetModelAsync(requested, cancel);
        if (Model is null)
            await OptionalAsync("default model", async () =>
            {
                var model = (await server.GetAsync("/api/model/default", cancel))["data"];
                Model = NameOf(model);
                reportedVariant = model.Text("variant");
            });
        agent = session.Text("agent");
        if (selected is not null && selected != agent) await SelectAgentAsync(selected, cancel);
        var entry = $"/api/experimental/session/{Uri.EscapeDataString(nativeId)}/instructions/entries/tcode";
        if (Launch.Instructions is { } instructions)
            await server.SendAsync(HttpMethod.Put, entry, new JsonObject { ["value"] = instructions }, cancel);
        else await server.SendAsync(HttpMethod.Delete, entry, null, cancel);
        Connected(nativeId, new JsonObject { ["session_id"] = nativeId });
        await RefreshAsync("agents", cancel);
        await RefreshAsync("commands", cancel);
        await RefreshAsync("models", cancel);
        await RefreshAsync("MCP servers", cancel);
        if (Profile.Settings.Text("home_path") is not null)
            Warn("OpenCode does not support a single-directory home override. Custom environment variables still apply.");
        Observe(ReceiveAsync(), error => Disconnected(error.Message));
    }

    private async Task OptionalAsync(string what, Func<Task> read)
    {
        try { await read(); }
        catch (Exception error) when (error is HttpRequestException or IOException or System.Text.Json.JsonException)
        {
            Warn($"Could not read OpenCode {what}. {error.Message}");
        }
    }

    private Task RefreshAsync(string what, CancellationToken cancel)
        => OptionalAsync(what, async () =>
        {
            switch (what)
            {
                case "agents":
                    agents = (await server.GetAsync("/api/agent", cancel)).Rows("data")
                        .Where(row => row.Text("mode") == "primary" && !row.Flag("hidden") && row.Text("id") is not null)
                        .Select(row => Choice(row.Required("id"), row.Text("name") ?? row.Required("id"), row.Text("description"))).Copies();
                    ReportSettings();
                    break;
                case "commands":
                    var items = new JsonArray();
                    foreach ((string kind, string key) in new[] { ("command", "name"), ("skill", "id") })
                        foreach (var row in (await server.GetAsync("/api/" + kind, cancel)).Rows("data"))
                            if (row.Trimmed(key) is { } name)
                                items.Add(new JsonObject { ["name"] = name, ["kind"] = kind, ["description"] = row.Text("description") });
                    commands = items;
                    Emit(AgentKind.ProviderCommands, new JsonObject { ["commands"] = commands.DeepClone() });
                    break;
                case "models":
                    var entries = await server.GetAsync("/api/model", cancel);
                    var preferred = await server.GetAsync("/api/model/default", cancel);
                    windows.Clear();
                    foreach (var row in entries.Rows("data"))
                        if (NameOf(row) is { } model && row.Object("limit").Number("context") is { } limit) windows[model] = limit;
                    Emit(AgentKind.ProviderModels, new JsonObject { ["models"] = Models(entries, preferred["data"]) });
                    break;
                case "MCP servers":
                    var listing = await server.GetAsync("/api/mcp", cancel);
                    mcp.Clear();
                    mcp.UnionWith(listing.Rows("data").Select(server => server.Text("name")).OfType<string>());
                    break;
            }
        });

    private void ReportSettings()
    {
        var descriptors = new JsonArray(ProviderCapabilities.Permission("open_code"));
        var selections = new JsonArray(Selection("permission_mode", autoApprove ? "auto" : "normal"),
            Selection("reasoningEffort", reportedVariant));
        if (agents.Count > 1)
        {
            descriptors.Add(Select("agent", "Agent", (JsonArray)agents.DeepClone(), null));
            if (agent is not null) selections.Add(Selection("agent", agent));
        }
        ReportOptions(descriptors, selections);
    }

    internal static (string Route, JsonObject Body) Prompt(JsonObject input, JsonArray commands, bool steer)
    {
        var (text, attachments) = ProviderContent.Fold(input, media => ProviderContent.Image(media) ||
            media == "application/pdf" || media.StartsWith("text/", StringComparison.Ordinal) ||
            media is "application/json" or "application/xml" or "application/yaml" or "application/toml");
        var body = new JsonObject { ["text"] = text, ["delivery"] = steer ? "steer" : "queue" };
        if (attachments.Length > 0)
            body["files"] = attachments.Select(file =>
            {
                var entry = new JsonObject { ["uri"] = $"data:{file.Required("media_type")};base64,{file.Required("data_base64")}" };
                if (file.Text("source_path") is { } path) entry["name"] = Path.GetFileName(path);
                return entry;
            }).Copies();
        if (text.Length > 1 && text[0] is '/' or '$')
        {
            var name = text[1..].Split((char[]?)null, 2)[0];
            bool Has(string kind) => commands.Any(entry => entry.Text("name") == name && entry.Text("kind") == kind);
            if (!steer && text[0] == '/' && Has("command"))
            {
                body["name"] = name;
                body["text"] = text[(name.Length + 1)..].TrimStart();
                return ("command", body);
            }
            if (text[0] == '$' && Has("skill"))
                body["skills"] = new JsonArray(new JsonObject
                {
                    ["id"] = name, ["mention"] = new JsonObject
                    {
                        ["start"] = 0, ["end"] = Encoding.UTF8.GetByteCount(name) + 1, ["text"] = "$" + name
                    }
                });
        }
        return ("prompt", body);
    }

    private async Task SendPromptAsync(JsonObject input, bool steer, CancellationToken cancel)
    {
        var request = steer ? input.Required("request_id") : null;
        if (steer && TurnId is null) { Steered(request!, false); return; }
        var (route, body) = Prompt(input, commands, steer);
        var barrier = submitting = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        try
        {
            if (!steer && (input.Object("options").Text("effort") ?? variant) is { } effort && Reference(Model, effort) is { } next)
                await SetModelAsync(next, cancel);
            var response = await server.PostAsync(Route(route), body, cancel);
            var id = response.Object("data").Text("id");
            if (!steer)
            {
                if (id is not null) prompts.Add(id);
                Accepted();
            }
            else if (id is null) Steered(request!, false);
            else steers[id] = request!;
        }
        finally
        {
            barrier.TrySetResult();
            if (submitting == barrier) submitting = null;
        }
    }

    private async Task SetModelAsync(JsonObject value, CancellationToken cancel)
    {
        if (NameOf(value) == Model && value.Text("variant") == reportedVariant) return;
        await server.PostAsync(Route("model"), new JsonObject { ["model"] = value.DeepClone() }, cancel);
        Model = NameOf(value);
        reportedVariant = value.Text("variant");
    }

    private async Task SelectAgentAsync(string id, CancellationToken cancel)
    {
        if (id == agent) return;
        await server.PostAsync(Route("agent"), new JsonObject { ["agent"] = id }, cancel);
        agent = id;
    }

    private async Task SetOptionAsync(JsonObject entry, CancellationToken cancel)
    {
        switch (entry.Required("id"))
        {
            case "permission_mode" when entry.Text("value") is "auto" or "normal":
                autoApprove = entry.Text("value") == "auto";
                if (autoApprove)
                    foreach (var id in permissions.ToArray())
                        await SendAsync(new(SessionVerb.RespondApproval, new JsonObject
                        {
                            ["request_id"] = id, ["decision"] = new JsonObject { ["option"] = "once" }
                        }), cancel);
                break;
            case "reasoningEffort": variant = entry.Text("value"); break;
            case "agent" when entry.Text("value") is { } id: await SelectAgentAsync(id, cancel); break;
            default: throw new ProtocolException("unknown_option", "Unknown OpenCode setting.");
        }
        ReportSettings();
    }

    private Task MoveAsync(string path, CancellationToken cancel)
        => server.PostAsync(Route("move"), new JsonObject { ["directory"] = path, ["delivery"] = "queue" }, cancel);

    protected override async Task HandleAsync(SessionCommand command, CancellationToken cancel)
    {
        var input = command.Fields;
        switch (command.Kind)
        {
            case SessionVerb.SendTurn:
            case SessionVerb.Steer: await SendPromptAsync(input, command.Kind == SessionVerb.Steer, cancel); break;
            case SessionVerb.Interrupt: await server.PostAsync(Route("interrupt"), new JsonObject(), cancel); break;
            case SessionVerb.Compact: await server.PostAsync(Route("compact"), new JsonObject(), cancel); break;
            case SessionVerb.MoveTo: await MoveAsync(input.Required("cwd"), cancel); break;
            case SessionVerb.StopBackgroundTask: await StopTasksAsync(input.Text("task_id"), cancel); break;
            case SessionVerb.Rewind:
            case SessionVerb.UndoRewind: await RewindAsync(command, cancel); break;
            case SessionVerb.SetOption: await SetOptionAsync(input, cancel); break;
            case SessionVerb.ApplySettings:
                try
                {
                    foreach (var entry in input.Rows("option_selections"))
                        if (entry.Text("id") is "reasoningEffort" or "agent" or "permission_mode")
                            await SetOptionAsync(entry, cancel);
                    var model = Reference(input.Text("model"), variant);
                    if (model is not null) await SetModelAsync(model, cancel);
                    Applied(model is not null || Model is null && input.Text("model") is null);
                }
                catch (Exception error) when (error is HttpRequestException or ProtocolException) { Warn(error.Message); Applied(false); }
                break;
            default: throw Unsupported(command);
        }
    }

    private async Task RewindAsync(SessionCommand command, CancellationToken cancel)
    {
        var fields = RewindFields(command.Fields);
        var id = fields.Required("checkpoint_id");
        try
        {
            if (TurnId is not null && current is { } running)
            {
                await server.PostAsync(Route("interrupt"), new JsonObject(), cancel);
                await running.Task.WaitAsync(TimeSpan.FromSeconds(30), cancel);
            }
            var staged = (await server.GetAsync(SessionRoute(nativeId), cancel)).Object("data").Object("revert").Text("messageID");
            if (command.Kind == SessionVerb.UndoRewind)
            {
                if (staged != id) { RefuseRewind(command, "expired"); return; }
                await server.SendAsync(HttpMethod.Delete, Route("revert"), null, cancel);
                Emit(AgentKind.RewindUndone, new JsonObject { ["checkpoint_id"] = id });
                return;
            }
            if (fields.Text("mode") == "files") { RefuseRewind(command, "unsupported"); return; }
            bool files = fields.Text("mode") == "files_and_conversation";
            var source = (await server.GetAsync(Route("message/" + Uri.EscapeDataString(id)), cancel)).Object("data");
            var revert = await server.PostAsync(Route("revert/stage"), new JsonObject { ["messageID"] = id, ["files"] = files }, cancel);
            fields["prefill"] = source.Text("text");
            fields["prefill_attachments"] = StringArray(source.Rows("files")
                .Where(file => file.Text("mime")?.StartsWith("image/", StringComparison.Ordinal) == true)
                .Select(file => Uri.TryCreate(file.Object("source").Text("uri"), UriKind.Absolute, out var uri) && uri.IsFile ? uri.LocalPath : null)
                .OfType<string>());
            fields["later_history"] = "hidden_until_next_send";
            if (staged is null) fields["undo_token"] = id;
            if (files) fields["files"] = new JsonObject
            {
                ["files"] = revert.Object("data").Rows("files").Where(file => file.Text("file") is not null)
                    .Select(file => new JsonObject
                    {
                        ["path"] = file.Text("file"), ["insertions"] = file.Number("additions"), ["deletions"] = file.Number("deletions")
                    }).Copies()
            };
            Emit(AgentKind.RewindCompleted, fields);
        }
        catch (HttpRequestException e)
        {
            RefuseRewind(command, e.StatusCode switch
            {
                HttpStatusCode.Conflict => "busy", HttpStatusCode.NotFound => "target_not_found", null => "process_gone", _ => "other"
            }, e.Message);
        }
    }

    public override void ForceStop() => server.Stop();
    protected override ValueTask CloseAsync() => server.DisposeAsync();
}
