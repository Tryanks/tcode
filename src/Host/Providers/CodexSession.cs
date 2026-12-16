using System.Text.Json.Nodes;
using static Tcode.Host.Providers.ProviderJson;

namespace Tcode.Host.Providers;

internal sealed partial class CodexSession(SessionBinding binding) : PipeSession(binding)
{
    private CodexModels models = new([], null);
    private JsonArray permissionProfiles = [];
    private string requestedPermission = "ask";
    private JsonObject activeSettings = new();
    private string? nativeDefault;
    private string? configuredEffort;
    private string? retryId;
    private string? lastEffort;
    private bool continuing;
    private string? previousTurn;
    private TaskCompletionSource? refreshTerminals;
    private readonly HashSet<string> detachedCommands = [];
    private JsonArray background = [];
    private readonly HashSet<string> stoppedCommands = [];
    private readonly List<(string Id, string Text)> steers = [];
    private readonly HashSet<string> echoes = [];
    private string? openQuestion;
    private JsonArray openQuestions = [];
    private JsonObject Thread => new() { ["threadId"] = SessionId };

    internal override async Task StartAsync(CancellationToken cancel)
    {
        await OpenAsync(CodexApi.Server(Command, Servers), cancel);
        await CodexApi.InitializeAsync(Pipe, cancel);
        requestedPermission = Options.Selected("permissions") ?? "ask";
        var args = CodexApi.Permission(requestedPermission, false);
        args["cwd"] = Cwd;
        var method = "thread/start";
        if (Resume("thread_id") is { } thread)
        {
            args["threadId"] = thread;
            method = ForkPoint switch
            {
                "tail" or "before" => "thread/fork",
                null => "thread/resume",
                _ => throw new ProtocolException("invalid_fork", "Codex has no branch for this fork point.")
            };
            if (Checkpoint is { } checkpoint) args["beforeTurnId"] = checkpoint;
        }
        if (Model is not null) args["model"] = Model;
        if (Options.Selected("serviceTier") is { } service) args["serviceTier"] = service;
        if (CodexApi.SelectedWindow(Options) is { } window)
            args["config"] = new JsonObject { ["model_context_window"] = window };
        if (Servers.Any(server => server.Name == "tcode_preview"))
            args["developerInstructions"] = ProviderCapabilities.PreviewBrowserInstructions;
        var result = await Pipe.RequestAsync(method, args, cancel);
        var opened = result.Object("thread") ?? throw new InvalidDataException("Codex did not return a thread.");
        string id = opened.Required("id");
        Model = nativeDefault = result.Required("model");
        configuredEffort = result.Text("reasoningEffort");
        activeSettings = result;
        activeSettings.Remove("thread");
        Connected(id, new JsonObject { ["thread_id"] = id });
        bool unsupported = opened.Flag("ephemeral") || opened.Text("historyMode") != "paginated";
        Emit(AgentKind.RewindAvailability, new JsonObject { ["unavailable"] = unsupported ? "unsupported" : null });
        ReportSettings();
        Observe(LoadPermissionsAsync());
        Observe(LoadSkillsAsync());
        Observe(ReadGoalAsync());
        Observe(LoadBackgroundAsync());
        try { await LoadModelsAsync(cancel); }
        catch (Exception error) when (error is RpcFailure or TimeoutException) { Warn(error.Message); }
    }

    private async Task LoadPermissionsAsync()
    {
        permissionProfiles = await CodexApi.PagesAsync(Pipe, "permissionProfile/list", new JsonObject { ["cwd"] = Cwd }, Stopping);
        ReportSettings();
    }

    private async Task LoadModelsAsync(CancellationToken cancel)
    {
        models = await CodexModels.ReadAsync(Pipe, Profile.ConfigDirectory(Command), cancel);
        if (Launch.Model is not null) nativeDefault = models.Default ?? nativeDefault;
        Emit(AgentKind.ProviderModels, new JsonObject { ["models"] = models.Visible.DeepClone() });
        ReportSettings();
    }

    private async Task LoadSkillsAsync()
    {
        var result = await Pipe.RequestAsync("skills/list", new JsonObject { ["cwds"] = new JsonArray(Cwd) }, Stopping);
        var commands = result.Rows("data").SelectMany(row => row.Rows("skills"))
            .Where(skill => skill.Trimmed("name") is not null).DistinctBy(skill => skill.Trimmed("name")).Select(skill => new JsonObject
            {
                ["kind"] = "skill", ["name"] = skill.Trimmed("name"), ["description"] = skill.Trimmed("description")
            }).Copies();
        Emit(AgentKind.ProviderCommands, new JsonObject { ["commands"] = commands });
    }

    private void ReportSettings()
    {
        var reported = activeSettings.Text("model") ?? Model;
        var effort = models.Effort(reported, activeSettings.Text("effort") ?? activeSettings.Text("reasoningEffort"));
        var permission = CodexApi.EffectivePermission(activeSettings);
        var spec = models.Visible.FirstOrDefault(entry => entry.Text("id") == reported);
        var descriptors = spec.Rows("options").Copies();
        descriptors.Add(CodexApi.Permissions(permissionProfiles, permission, activeSettings));
        ReportOptions(descriptors, new JsonArray(Selection("permissions", permission), Selection("reasoningEffort", effort),
            Selection("serviceTier", activeSettings.Text("serviceTier") ?? "default")));
    }

    private async Task ReadGoalAsync()
    {
        var state = await Pipe.RequestAsync("thread/goal/get", Thread, Stopping);
        if (state.ContainsKey("goal")) Goal(state.Object("goal"));
    }

    protected override bool OutlivesTurn(string id, JsonObject entry) => detachedCommands.Contains(id);

    private void DetachCommand(string id)
    {
        if (detachedCommands.Add(id)) Background(id, keepOpen: true);
    }

    private async Task LoadBackgroundAsync(bool afterTurn = false)
    {
        if (afterTurn) await Task.Delay(TimeSpan.FromSeconds(1), Stopping);
        if (refreshTerminals != null)
        {
            refreshTerminals.TrySetResult();
            return;
        }
        try
        {
            do
            {
                var refresh = refreshTerminals = new(TaskCreationOptions.RunContinuationsAsynchronously);
                var state = await Pipe.RequestAsync("thread/backgroundTerminals/list", Thread, Stopping);
                if (refresh.Task.IsCompleted) continue;
                var tasks = new JsonArray();
                foreach (var entry in state.Rows("data"))
                {
                    if (entry.Trimmed("processId") is not { } process) continue;
                    var known = background.FirstOrDefault(row => row.Text("id") == process);
                    string? item = entry.Text("itemId");
                    if (item is not null && !background.Any(row => row.Text("item_id") == item))
                    {
                        if (Content(item).Text("status") == "in_progress") DetachCommand(item);
                        else Background(item);
                    }
                    tasks.Add(new JsonObject
                    {
                        ["id"] = process, ["name"] = entry.Text("command") ?? process, ["item_id"] = item,
                        ["kind"] = "command", ["started_at"] = known.Number("started_at") ?? Wire.Now, ["started_reported"] = false
                    });
                }
                if (!JsonNode.DeepEquals(background, tasks))
                {
                    background = tasks;
                    Emit(AgentKind.BackgroundTaskList, new JsonObject { ["tasks"] = tasks.DeepClone() });
                    Emit(AgentKind.BackgroundTasksChanged, new JsonObject { ["count"] = tasks.Count });
                }
                if (tasks.Count == 0) break;
                try { await refresh.Task.WaitAsync(TimeSpan.FromSeconds(5), Stopping); }
                catch (TimeoutException) { }
            }
            while (!Closed);
        }
        finally { refreshTerminals = null; }
    }

    internal override Task<JsonObject> UsageAsync(CancellationToken cancel)
        => Pipe.RequestAsync("account/rateLimits/read", new(), cancel);

    protected override async Task HandleAsync(SessionCommand command, CancellationToken cancel)
    {
        var data = command.Fields;
        var args = Thread;
        switch (command.Kind)
        {
            case SessionVerb.SendTurn:
                retryId = null;
                lastEffort = data.Object("options").Text("effort");
                await SendTurnAsync(Input(data), cancel);
                return;
            case SessionVerb.RetryTurn:
                if (retryId is null || retryId != data.Text("turn_id")) throw new ProtocolException("no_retry", "This turn has no retry pending.");
                continuing = true;
                retryId = null;
                Interrupted = false;
                Emit(AgentKind.TurnRetry, new JsonObject { ["retry"] = null });
                try { await SendTurnAsync([], cancel); }
                catch { continuing = false; throw; }
                return;
            case SessionVerb.Interrupt:
                if (retryId is not null)
                {
                    retryId = null;
                    Emit(AgentKind.TurnRetry, new JsonObject { ["retry"] = null });
                }
                if (TurnId is not null) await InterruptAsync(cancel);
                return;
            case SessionVerb.Steer:
                await SteerAsync(data.Required("request_id"), Input(data), cancel);
                return;
            case SessionVerb.SetOption:
                if (data.Text("id") == "permissions")
                {
                    var permission = data.Required("value");
                    CodexApi.Permission(permission, true);
                    requestedPermission = permission;
                }
                UpdateSettings(data);
                return;
            case SessionVerb.ApplySettings:
                var next = data["option_selections"] as JsonArray;
                if (CodexApi.SelectedWindow(next) != CodexApi.SelectedWindow(Launch.Options))
                    Applied(false);
                else
                {
                    UpdateSettings(data);
                    Model ??= nativeDefault;
                    Applied(true);
                }
                return;
            case SessionVerb.MoveTo:
                var folder = data.Required("cwd");
                if (!Directory.Exists(folder)) throw new DirectoryNotFoundException(folder);
                Move(folder);
                Observe(LoadSkillsAsync());
                return;
            case SessionVerb.StopBackgroundTask:
                var process = data.Text("task_id");
                if (process is not null) args["processId"] = process;
                var stopped = background.Where(row => process is null || row.Text("id") == process)
                    .Select(row => row.Text("item_id")).OfType<string>().ToArray();
                stoppedCommands.UnionWith(stopped);
                try
                {
                    await Pipe.RequestAsync(process is not null ? "thread/backgroundTerminals/terminate" : "thread/backgroundTerminals/clean", args, cancel);
                }
                catch { stoppedCommands.ExceptWith(stopped); throw; }
                Observe(LoadBackgroundAsync());
                return;
            case SessionVerb.Rewind when data.Text("mode") == "conversation":
                args["beforeTurnId"] = data.Required("checkpoint_id");
                if (TurnId is null && previousTurn is null && Resume("thread_id") is null)
                {
                    RefuseRewind(command, "target_not_found", "This thread has no recorded turns.");
                    return;
                }
                try { await Pipe.RequestAsync("thread/revert", args, cancel); }
                catch (RpcFailure failure)
                {
                    var reason = failure.Message.Contains("ephemeral") || failure.Message.Contains("paginated")
                        ? "unsupported" : failure.Message.Contains("no rollout") ? "target_not_found" : "other";
                    RefuseRewind(command, reason, failure.Message);
                    return;
                }
                if (TurnId is not null) Finish("interrupted");
                ClearPendingInput();
                WithdrawAll();
                approvalsByItem.Clear();
                reviews.Clear();
                if (retryId is not null) Emit(AgentKind.TurnRetry, new JsonObject { ["retry"] = null });
                retryId = null;
                Interrupted = false;
                continuing = false;
                var restored = RewindFields(data);
                restored["later_history"] = "truncated";
                Emit(AgentKind.RewindCompleted, restored);
                return;
            case SessionVerb.Compact:
                await Pipe.RequestAsync("thread/compact/start", args, cancel);
                return;
            case SessionVerb.SetGoal:
            case SessionVerb.ClearGoal:
                args["origin"] = "user";
                if (data.Text("objective") is { } objective) args["objective"] = objective;
                if (data.Text("status") is { } status) args["status"] = status switch
                {
                    "usage_limited" => "usageLimited", "budget_limited" => "budgetLimited", _ => status
                };
                await Pipe.RequestAsync(command.Kind == SessionVerb.SetGoal ? "thread/goal/set" : "thread/goal/clear", args, cancel);
                await ReadGoalAsync();
                return;
            default: throw Unsupported(command);
        }
    }

    private Task InterruptAsync(CancellationToken cancel) => Pipe.RequestAsync("turn/interrupt",
        new JsonObject { ["threadId"] = SessionId, ["turnId"] = TurnId }, cancel);

    private async Task SteerAsync(string id, JsonArray input, CancellationToken cancel)
    {
        try
        {
            if (TurnId is null) throw new RpcFailure("There is no running turn to steer.");
            steers.Add((id, UserText(input)));
            await Pipe.RequestAsync("turn/steer", new JsonObject
            {
                ["threadId"] = SessionId, ["expectedTurnId"] = TurnId, ["input"] = input
            }, cancel);
        }
        catch (RpcFailure e)
        {
            steers.RemoveAll(entry => entry.Id == id);
            Warn(e.Message);
            Steered(id, false);
        }
        catch { steers.RemoveAll(entry => entry.Id == id); throw; }
    }

    private static string UserText(JsonArray parts)
        => string.Concat(parts.Where(part => part.Text("type") == "text").Select(part => part.Text("text")));

    private void Echo(JsonObject item)
    {
        if (steers.Count == 0 || item["content"] is not JsonArray content) return;
        if (item.Text("id") is { } id && !echoes.Add(id)) return;
        var text = UserText(content);
        int index = steers.FindIndex(row => row.Text == text);
        if (index < 0) return;
        var request = steers[index].Id;
        steers.RemoveAt(index);
        Steered(request, true);
    }

    private void ClearPendingInput()
    {
        if (openQuestion is not null) Withdraw(openQuestion);
        openQuestion = null;
        openQuestions = [];
        foreach (var (id, _) in steers) Steered(id, false);
        steers.Clear();
        echoes.Clear();
    }

    private async Task SendTurnAsync(JsonArray input, CancellationToken cancel)
    {
        var args = CodexApi.Permission(requestedPermission, true);
        args["threadId"] = SessionId;
        args["input"] = input;
        var effort = lastEffort ?? Options.Selected("reasoningEffort");
        if (effort is not null) args["effort"] = effort;
        if (Cwd != Launch.Cwd) args["cwd"] = Cwd;
        if (Options.Selected("serviceTier") is { } serviceTier) args["serviceTier"] = serviceTier;
        if (Launch.Instructions is { Length: > 0 } instructions)
            args["additionalContext"] = new JsonObject { ["tcode"] = new JsonObject { ["kind"] = "application", ["value"] = instructions } };
        args["collaborationMode"] = new JsonObject
        {
            ["mode"] = "default",
            ["settings"] = new JsonObject
            {
                ["model"] = Model, ["reasoning_effort"] = models.Effort(Model, effort ?? configuredEffort), ["developer_instructions"] = null
            }
        };
        var response = await Pipe.RequestAsync("turn/start", args, cancel);
        Accepted();
        if (response.Object("turn").Text("id") is { } id && id != previousTurn && TurnId is null) Begin(id);
    }

    private JsonArray Input(JsonObject data)
    {
        var (text, attachments) = ProviderContent.Fold(data, file => file.Image || file.Audio && file.Source is not null, Warn);
        var content = new JsonArray();
        if (text.Length > 0 || attachments.Length == 0)
            content.Add(new JsonObject { ["type"] = "text", ["text"] = text, ["text_elements"] = new JsonArray() });
        foreach (var file in attachments)
            content.Add(file.Audio
                ? new JsonObject { ["type"] = "localAudio", ["path"] = file.Source }
                : new JsonObject { ["type"] = "image", ["url"] = $"data:{file.MediaType};base64,{file.Data}" });
        return content;
    }
}
