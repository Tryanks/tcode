using System.Text.Json.Nodes;
using static Tcode.Host.Providers.ProviderJson;

namespace Tcode.Host.Providers;

internal sealed record SessionBinding(ProviderLaunch Launch, HarnessProfile Profile, HarnessCommand Command, string DataDirectory,
    CancellationToken Stopping, Action<AgentEvent> Emit, Action Validate, Func<bool>? Outdated = null);

internal abstract class ProviderSession : IProviderSession
{
    private readonly SessionBinding binding;
    private readonly CancellationTokenSource lifetime;
    private readonly Dictionary<string, Func<JsonNode?, CancellationToken, Task>> approvals = [];
    private readonly Dictionary<string, Func<JsonObject, CancellationToken, Task>> questions = [];
    private readonly HashSet<Task> ongoing = [];
    private readonly HashSet<string> started = [];
    private readonly Dictionary<string, JsonObject> items = [];
    private bool disposed;
    private bool closed;
    private int sequence;
    private JsonNode? delivery;

    protected ProviderSession(SessionBinding binding)
    {
        this.binding = binding;
        lifetime = CancellationTokenSource.CreateLinkedTokenSource(binding.Stopping);
        Model = Launch.Model;
        Cwd = Launch.Cwd;
        Options = Launch.Options?.OfType<JsonObject>().Copies() ?? new JsonArray();
        if (Profile.DefaultPermission is { } value && ProviderCapabilities.Permission(Profile.Kind)?.Text("id") is { } id &&
            Options.Selected(id) is null) Options.Add(Selection(id, value));
    }

    internal HarnessProfile Profile => binding.Profile;
    internal ProviderLaunch Launch => binding.Launch;
    internal HarnessCommand Command => binding.Command;
    public bool ConfigurationChanged => binding.Outdated?.Invoke() == true;
    public void RequireInputAllowed() => binding.Validate();
    internal bool Running => TurnId is not null || delivery is not null;
    internal bool Closed => closed || disposed;
    internal event Action<ProviderSession>? Released;
    protected string DataDirectory => binding.DataDirectory;
    protected CancellationToken Stopping => lifetime.Token;
    protected string? Model { get; set; }
    protected string Cwd { get; set; }
    protected JsonArray Options { get; private set; }
    protected string? SessionId { get; private set; }
    protected string? TurnId { get; private set; }
    protected JsonObject? LastUsage { get; private set; }
    protected bool Interrupted { get; set; }
    protected JsonNode? Fork => Launch.Extras?["pending_fork"];
    protected string? ForkPoint => Fork is JsonValue ? Fork.ToString() : (Fork as JsonObject)?.FirstOrDefault().Key;
    protected string? Checkpoint => Fork.Object("before").Text("checkpoint_id");
    protected string? Resume(string field) => Launch.Extras.Object("resume_cursor").Text(field) ?? Launch.ResumeId;
    protected IReadOnlyList<McpEndpoint> Servers => Launch.Servers ?? [];
    protected string NewId(string kind) => $"{Profile.Kind}-{kind}-{++sequence}-{Guid.NewGuid():N}";

    internal abstract Task StartAsync(CancellationToken cancel);
    protected abstract Task HandleAsync(SessionCommand command, CancellationToken cancel);
    protected virtual Task BeforeCloseAsync() => Task.CompletedTask;
    protected abstract ValueTask CloseAsync();
    public abstract void ForceStop();

    internal virtual Task<JsonObject> UsageAsync(CancellationToken cancel)
        => throw new NotSupportedException("This provider has no account usage request.");

    public async Task SendAsync(SessionCommand command, CancellationToken cancel)
    {
        if (command.Kind == SessionVerb.Shutdown) { await DisposeAsync(); return; }
        if (Closed) throw new ProtocolException("provider_closed", "The provider session has closed.");
        cancel.ThrowIfCancellationRequested();
        var args = command.Fields;
        if (command.Kind is SessionVerb.SendTurn or SessionVerb.Steer or SessionVerb.RetryTurn) binding.Validate();
        switch (command.Kind)
        {
            case SessionVerb.RespondApproval:
            {
                var id = args.Required("request_id");
                if (!approvals.Remove(id, out var respond)) throw Expired(id);
                try { await respond(args["decision"], cancel); }
                catch { if (!Closed) approvals.TryAdd(id, respond); throw; }
                Emit(AgentKind.ApprovalResolved, new JsonObject { ["request_id"] = id, ["decision"] = args["decision"]?.DeepClone() });
                return;
            }
            case SessionVerb.RespondUserInput:
            {
                var id = args.Required("request_id");
                if (!questions.Remove(id, out var respond)) throw Expired(id);
                var answers = args.Object("answers") ?? new();
                try { await respond(answers, cancel); }
                catch { if (!Closed) questions.TryAdd(id, respond); throw; }
                if (!questions.ContainsKey(id))
                    Emit(AgentKind.UserInputResolved, new JsonObject { ["request_id"] = id, ["answers"] = answers.DeepClone() });
                return;
            }
            case SessionVerb.SendTurn:
                if (Running) throw new ProtocolException("turn_in_progress", "The provider is handling an earlier turn.");
                delivery = args["delivery_id"]?.DeepClone();
                Interrupted = false;
                break;
            case SessionVerb.Interrupt:
                Interrupted = true;
                break;
        }
        try { await HandleAsync(command, cancel); }
        catch (Exception error) when (command.Kind is SessionVerb.PreviewRewind or SessionVerb.Rewind or SessionVerb.UndoRewind)
        {
            RefuseRewind(command, error is NotSupportedException ? "unsupported" : "other", error.Message);
        }
        catch
        {
            if (command.Kind == SessionVerb.SendTurn) delivery = null;
            throw;
        }
    }

    private static ProtocolException Expired(string id) => new("request_withdrawn", $"The provider no longer has a pending request {id}.");

    protected void Emit(AgentKind kind, JsonObject? fields = null)
    {
        if (!Closed) binding.Emit(new AgentEvent(kind, fields?.Copy() ?? new()));
    }

    protected void Warn(string message) => Emit(AgentKind.Warning, new JsonObject { ["message"] = Command.Redact(message) });
    protected void CompactionFailed(string message) => Emit(AgentKind.Warning, new JsonObject
    {
        ["operation"] = "compact", ["message"] = Command.Redact(message)
    });

    protected void Error(string message, bool fatal = false)
        => Emit(AgentKind.Error, new JsonObject { ["message"] = Command.Redact(message), ["fatal"] = fatal });

    protected void Observe(Task operation, Action<Exception>? failed = null)
    {
        var settled = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        lock (ongoing) ongoing.Add(settled.Task);
        _ = SettleAsync();

        async Task SettleAsync()
        {
            try { await operation; }
            catch (OperationCanceledException) when (lifetime.IsCancellationRequested) { }
            catch (Exception e) when (!Closed)
            {
                if (failed is null) Warn(e.Message);
                else failed(e);
            }
            catch (Exception) when (Closed) { }
            finally
            {
                lock (ongoing) ongoing.Remove(settled.Task);
                settled.SetResult();
            }
        }
    }

    protected void Connected(string id, JsonObject resume)
    {
        if (SessionId == id) return;
        SessionId = id;
        Emit(AgentKind.SessionStarted, new JsonObject { ["provider_session_id"] = id, ["resume"] = resume, ["model"] = Model });
    }

    protected void Accepted()
    {
        if (delivery is null) return;
        var id = delivery;
        delivery = null;
        Emit(AgentKind.TurnAccepted, new JsonObject { ["delivery_id"] = id });
    }

    protected void Begin(string? id = null)
    {
        Accepted();
        if (TurnId is not null) return;
        TurnId = id ?? NewId("turn");
        LastUsage = null;
        Emit(AgentKind.TurnStarted, new JsonObject { ["turn_id"] = TurnId });
    }

    protected void Usage(JsonObject usage)
    {
        LastUsage = usage;
        Emit(AgentKind.TokenUsage, usage);
    }

    protected virtual bool OutlivesTurn(string id, JsonObject entry) => false;

    protected void Finish(string status = "completed", string? checkpoint = null, JsonObject? usage = null)
    {
        if (TurnId is not { } turn) return;
        if (Interrupted) status = "interrupted";
        foreach (var item in started.ToArray())
        {
            if (!items.TryGetValue(item, out var data) || OutlivesTurn(item, data)) continue;
            var body = data.Object("content")!;
            if (body.ContainsKey("status")) body["status"] = status;
            Emit(AgentKind.ItemCompleted, data);
            started.Remove(item);
        }
        TurnId = null;
        Interrupted = false;
        Emit(AgentKind.TurnCompleted, new JsonObject
        {
            ["turn_id"] = turn, ["status"] = status, ["usage"] = (usage ?? LastUsage)?.DeepClone()
        });
        if (checkpoint is not null) Emit(AgentKind.TurnCheckpoint, new JsonObject { ["turn_id"] = turn, ["checkpoint_id"] = checkpoint });
        foreach (var done in items.Keys.Where(id => !started.Contains(id)).ToArray()) items.Remove(done);
    }

    protected void Disconnected(string? reason)
    {
        if (Closed) return;
        if (TurnId is not null) Finish("failed");
        WithdrawAll();
        Emit(AgentKind.SessionClosed, new JsonObject { ["reason"] = reason is null ? null : Command.Redact(reason) });
        closed = true;
        Released?.Invoke(this);
    }

    protected void UpdateSettings(JsonObject fields)
    {
        if (fields.ContainsKey("model")) Model = fields.Text("model");
        if (fields["option_selections"] is JsonArray selections) Options = selections.OfType<JsonObject>().Copies();
        if (fields.Text("id") is { } id) SetSelection(id, fields["value"]);
    }

    protected void SetSelection(string id, JsonNode? value)
    {
        for (int i = Options.Count - 1; i >= 0; i--)
            if (Options[i].Text("id") == id) Options.RemoveAt(i);
        if (value is not null) Options.Add(Selection(id, value));
    }

    protected void ReportOptions(JsonArray descriptors, JsonArray? selections = null)
        => Emit(AgentKind.ProviderOptions, new JsonObject
        {
            ["descriptors"] = descriptors.DeepClone(), ["selections"] = (selections ?? Options).DeepClone()
        });

    protected void Applied(bool applied)
        => Emit(AgentKind.SettingsApplied, new JsonObject { ["applied"] = applied });

    protected void Steered(string request, bool ok)
        => Emit(ok ? AgentKind.SteerAccepted : AgentKind.SteerRejected, new JsonObject { ["request_id"] = request });

    protected void Move(string cwd)
    {
        var previous = Cwd;
        Cwd = cwd;
        Emit(AgentKind.SessionMoved, new JsonObject { ["from"] = previous, ["to"] = cwd });
    }

    protected void Item(string id, JsonObject content, bool complete = false, string? parent = null)
    {
        bool fresh = started.Add(id);
        var fields = new JsonObject { ["id"] = id, ["content"] = content.DeepClone() };
        parent ??= items.GetValueOrDefault(id).Text("parent_item_id");
        if (parent is not null) fields["parent_item_id"] = parent;
        items[id] = fields;
        if (complete) started.Remove(id);
        Emit(complete ? AgentKind.ItemCompleted : fresh ? AgentKind.ItemStarted : AgentKind.ItemUpdated, fields);
    }

    protected JsonObject? Content(string id) => items.GetValueOrDefault(id).Object("content");

    protected IEnumerable<string> RunningCommands => started.Where(id =>
        items[id]["parent_item_id"] == null && Content(id).Text("kind") == "command_execution");

    protected void Background(string id, string? parent = null, bool keepOpen = false)
    {
        if (!keepOpen) started.Remove(id);
        Emit(AgentKind.ItemBackgrounded, new JsonObject { ["item_id"] = id, ["parent_item_id"] = parent });
    }

    protected void Delta(string id, string kind, string text, string? parent = null)
    {
        if (text.Length == 0) return;
        if (!started.Contains(id))
        {
            var body = kind switch
            {
                "command_output" => CommandItem("", ""),
                "reasoning_text" => TextItem("", true),
                _ => TextItem("")
            };
            Item(id, body, parent: parent);
        }
        var content = Content(id)!;
        string field = kind == "command_output" ? "output" : content.Text("kind") == "plan" ? "markdown" : "text";
        content[field] = content.Text(field) + text;
        Emit(AgentKind.Delta, new JsonObject { ["item_id"] = id, ["kind"] = kind, ["text"] = text });
    }

    protected static JsonObject TextItem(string text, bool thought = false)
        => new() { ["kind"] = thought ? "reasoning" : "assistant_message", ["text"] = text };

    protected static JsonObject CommandItem(string command, string output, string status = "in_progress", long? exit = null)
        => new() { ["kind"] = "command_execution", ["command"] = command, ["output"] = output, ["status"] = status, ["exit_code"] = exit };

    protected static JsonObject ToolItem(string name, JsonNode? input, JsonNode? result = null, string status = "in_progress")
        => ProviderContent.Tool(name, input, result, status);

    protected static JsonObject ApprovalChoice(string id, string label, string kind)
        => new() { ["id"] = id, ["label"] = label, ["kind"] = kind };

    protected static JsonObject ToolApproval(string name, JsonNode? input, string detail)
        => new() { ["kind"] = "tool_use", ["name"] = name, ["input"] = input?.DeepClone(), ["detail"] = detail };

    protected void Approval(string id, JsonObject kind, JsonArray options, Func<JsonNode?, CancellationToken, Task> reply,
        string? reason = null, string? parent = null, string? blockedPath = null)
    {
        approvals.Add(id, reply);
        var request = new JsonObject { ["id"] = id, ["turn_id"] = TurnId, ["kind"] = kind, ["options"] = options };
        if (reason is not null) request["reason"] = reason;
        if (parent is not null) request["parent_item_id"] = parent;
        if (blockedPath is not null) request["blocked_path"] = blockedPath;
        Emit(AgentKind.ApprovalRequested, request);
    }

    protected void Ask(string id, JsonArray prompts, Func<JsonObject, CancellationToken, Task> reply,
        string? parent = null, bool asynchronous = false, int revision = 0, string? validation = null)
    {
        questions.Add(id, reply);
        var request = new JsonObject { ["request_id"] = id, ["questions"] = prompts };
        if (parent is not null) request["parent_item_id"] = parent;
        if (asynchronous) request["delivery"] = "async";
        if (revision > 0) request["revision"] = revision;
        if (validation != null) request["validation_error"] = validation;
        Emit(AgentKind.UserInputRequested, request);
    }

    protected void AskForm(string id, ProviderForm form, Func<JsonObject, CancellationToken, Task> reply,
        string? parent = null)
    {
        int revision = 0;
        void Show(string? validation) => Ask(id, (JsonArray)form.Questions.DeepClone(), (answers, cancel) =>
        {
            JsonObject response;
            try { response = form.Answer(answers); }
            catch (ProtocolException failure) when (failure.Code == "invalid_answer")
            {
                Warn(failure.Message);
                revision++;
                Show(Command.Redact(failure.Message));
                return Task.CompletedTask;
            }
            return reply(response, cancel);
        }, parent, revision: revision, validation: validation);
        Show(null);
    }

    protected bool PendingApproval(string id) => approvals.ContainsKey(id);

    protected void WithdrawAll()
    {
        foreach (var id in approvals.Keys.Concat(questions.Keys).ToList()) Withdraw(id);
    }

    protected void Withdraw(string id, JsonNode? decision = null, JsonObject? answers = null)
    {
        if (approvals.Remove(id)) Emit(AgentKind.ApprovalResolved, new JsonObject { ["request_id"] = id, ["decision"] = decision?.DeepClone() ?? "cancel" });
        if (questions.Remove(id)) Emit(AgentKind.UserInputResolved, new JsonObject { ["request_id"] = id, ["answers"] = answers?.Copy() ?? new JsonObject() });
    }

    protected static string? Decision(JsonNode? value) => value.Text("option") ?? (value is JsonValue ? value.ToString() : null);

    protected static JsonObject RewindFields(JsonObject command)
        => new() { ["checkpoint_id"] = command.Required("checkpoint_id"), ["mode"] = command.Text("mode") ?? "conversation" };

    protected void RefuseRewind(SessionCommand command, string reason, string? detail = null)
    {
        var fields = RewindFields(command.Fields);
        var failure = new JsonObject { ["reason"] = reason, ["detail"] = detail };
        if (command.Kind == SessionVerb.PreviewRewind)
        {
            fields["result"] = Wire.Tag("refused", failure);
            Emit(AgentKind.RewindPreviewed, fields);
        }
        else
        {
            fields["failure"] = failure;
            Emit(command.Kind == SessionVerb.UndoRewind ? AgentKind.RewindUndoFailed : AgentKind.RewindFailed, fields);
        }
    }

    protected static Exception Unsupported(SessionCommand command) => new NotSupportedException($"The harness does not support {command.Kind}.");

    public async ValueTask DisposeAsync()
    {
        if (disposed) return;
        disposed = true;
        if (!closed)
        {
            Released?.Invoke(this);
            if (!lifetime.IsCancellationRequested)
                try { await BeforeCloseAsync(); }
                catch (Exception e) when (e is IOException or OperationCanceledException or TimeoutException or InvalidOperationException or RpcFailure)
                { Console.Error.WriteLine(Command.Redact(e.Message)); }
        }
        await lifetime.CancelAsync();
        try { await CloseAsync(); }
        finally
        {
            while (true)
            {
                Task[] pending;
                lock (ongoing) pending = ongoing.ToArray();
                if (pending.Length == 0) break;
                await Task.WhenAll(pending);
            }
            lifetime.Dispose();
        }
    }
}

internal abstract class PipeSession(SessionBinding binding) : ProviderSession(binding)
{
    protected JsonPipe Pipe { get; private set; } = null!;

    protected async Task OpenAsync(HarnessCommand command, CancellationToken cancel, bool jsonRpc = false)
    {
        cancel.ThrowIfCancellationRequested();
        Pipe = await JsonPipe.OpenAsync(command, jsonRpc, Stopping);
        Pipe.Closed = Disconnected;
        Pipe.Diagnostic = Warn;
        Pipe.Message = ReceiveAsync;
        Pipe.StartReading();
    }

    internal virtual ValueTask ReceiveAsync(JsonObject message)
    {
        Receive(message);
        return ValueTask.CompletedTask;
    }

    protected abstract void Receive(JsonObject message);
    public override void ForceStop() => Pipe?.Stop();
    protected override ValueTask CloseAsync() => Pipe is null ? ValueTask.CompletedTask : Pipe.DisposeAsync();
}
