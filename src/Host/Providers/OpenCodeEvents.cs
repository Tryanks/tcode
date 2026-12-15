using System.Text.Json.Nodes;
using static Tcode.Host.Providers.ProviderJson;

namespace Tcode.Host.Providers;

internal sealed partial class OpenCodeSession
{
    internal enum FollowUp { Permission, Commands, Models, Servers, Agents, Directory, Changes, Shell }

    private readonly Dictionary<string, string?> children = [];
    private readonly Dictionary<string, bool> inbox = [];
    private readonly Dictionary<string, JsonObject> synthetic = [];
    private string? held;
    private bool clearedRevert;
    private string? previousTurn;
    private string? failure;
    private string? servedModel;
    private long processed;
    private double? totalCost;

    private async Task ReceiveAsync()
    {
        servedModel = Model;
        while (!Stopping.IsCancellationRequested)
        {
            var message = await server.NextAsync(Stopping);
            if (submitting is { } pending) await pending.Task.WaitAsync(Stopping);
            if (Event(message) is { } next) await ContinueAsync(next, message.Object("data") ?? new());
        }
    }

    private bool IsOurs(string id) => id.Length > 0 && (id == nativeId || children.ContainsKey(id));

    internal async Task ContinueAsync(FollowUp next, JsonObject data)
    {
        switch (next)
        {
            case FollowUp.Permission: await PermitAsync(data.Required("sessionID"), data); break;
            case FollowUp.Commands: await RefreshAsync("commands", Stopping); break;
            case FollowUp.Models: await RefreshAsync("models", Stopping); break;
            case FollowUp.Servers: await RefreshAsync("MCP servers", Stopping); break;
            case FollowUp.Agents: await RefreshAsync("agents", Stopping); break;
            case FollowUp.Directory:
                await RefreshAsync("commands", Stopping);
                await RefreshAsync("agents", Stopping);
                await RefreshAsync("MCP servers", Stopping);
                break;
            case FollowUp.Changes when (TurnId ?? previousTurn) is { } turnId:
                await OptionalAsync("turn changes", async () =>
                {
                    var changes = await server.GetAsync(Route("diff"), Stopping);
                    Emit(AgentKind.TurnChangesUpdated, new JsonObject
                    {
                        ["turn_id"] = turnId, ["changes"] = FileDiffs(changes.Rows("data")), ["completeness"] = "exact"
                    });
                });
                break;
            case FollowUp.Shell when tools.TryGetValue(ToolId(data), out var tool) && tool.Shell is { } shell:
                Observe(PollShellAsync(tool, shell));
                break;
        }
    }

    internal FollowUp? Event(JsonObject message)
    {
        string type = message.Text("type") ?? "";
        var data = message.Object("data") ?? new JsonObject();
        string session = data.Text("sessionID") ?? "";
        switch (type)
        {
            case "permission.asked":
                return IsOurs(session) ? FollowUp.Permission : null;
            case "permission.replied":
                if (data.Text("requestID") is { } id && permissions.Remove(id))
                    Withdraw(id, new JsonObject { ["option"] = data.Text("reply") ?? "reject" });
                return null;
            case "form.created" when data.Object("form") is { } form:
                if (form.Text("sessionID") is { } subject && IsOurs(subject)) Form(subject, form);
                return null;
            case "form.replied":
            case "form.cancelled":
                if (data.Text("id") is { } key && forms.Remove(key)) Withdraw(key, answers: data.Object("answer"));
                return null;
            case "command.updated":
            case "skill.updated": return FollowUp.Commands;
            case "model.updated": return FollowUp.Models;
            case "mcp.status.changed": return FollowUp.Servers;
            case "agent.updated": return FollowUp.Agents;
            case "session.created":
                if (session.Length > 0 && data.Text("parentID") is { } parent && IsOurs(parent)) children.TryAdd(session, null);
                return null;
            case "shell.exited": ShellExited(data); return null;
        }
        if (!IsOurs(session)) return null;
        bool root = nativeId == session;
        var itemParent = children.GetValueOrDefault(session);
        string? inboxId = data.Text("inboxID");
        if (root && held is { } activeTurn && type is "session.step.started" or "session.compaction.started" or "session.tool.called")
        {
            held = null;
            StartTurn(activeTurn);
        }
        switch (type)
        {
            case "session.revert.cleared" when root:
                clearedRevert = true;
                break;
            case "session.inbox.enqueued" when inboxId is not null:
                var queued = data.Object("item");
                if (root) inbox[inboxId] = queued.Text("type") == "move";
                if (queued.Text("type") == "synthetic" && queued.Object("payload") is { } notice)
                {
                    synthetic[inboxId] = notice;
                    AgentEnded(notice);
                }
                break;
            case "session.inbox.delivered" when inboxId is not null:
                if (root)
                {
                    if ((!inbox.Remove(inboxId, out var move) || !move) && held is { } deferred)
                    {
                        StartTurn(deferred);
                        held = null;
                    }
                    if (steers.Remove(inboxId, out var steer)) Steered(steer, true);
                    else if (prompts.Remove(inboxId) && TurnId is not null)
                        Emit(AgentKind.TurnCheckpoint, new JsonObject { ["turn_id"] = TurnId, ["checkpoint_id"] = inboxId });
                }
                if (synthetic.Remove(inboxId, out var delivered)) Synthetic(inboxId, delivered, itemParent);
                break;
            case "session.inbox.cancelled" when inboxId is not null:
                inbox.Remove(inboxId);
                synthetic.Remove(inboxId);
                prompts.Remove(inboxId);
                if (steers.Remove(inboxId, out var declined)) Steered(declined, false);
                break;
            case "session.synthetic": Synthetic(message.Required("id"), data, itemParent); break;
            case "session.execution.started" when root:
                processed = 0;
                totalCost = null;
                failure = null;
                if (TurnId is null && held is null)
                {
                    var turn = message.Required("id");
                    if (inbox.Count == 0 ? clearedRevert : inbox.Values.All(move => move)) held = turn;
                    else StartTurn(turn);
                }
                clearedRevert = false;
                break;
            case "session.execution.succeeded" or "session.execution.interrupted" or "session.execution.failed" when root:
                held = null;
                if (type == "session.execution.failed") ReportFailure(data["error"]);
                if (type == "session.execution.interrupted") Interrupted = true;
                previousTurn = TurnId ?? previousTurn;
                if (LastUsage is { } summary)
                {
                    summary["turn_processed_tokens"] = processed;
                    summary["cost_usd"] = totalCost;
                }
                Finish(failure is null ? "completed" : "failed");
                current?.TrySetResult();
                current = null;
                break;
            case "session.step.started":
                var model = data.Object("model");
                if (root)
                {
                    if (NameOf(model) is { } active && active != servedModel)
                    {
                        Emit(AgentKind.ServedModel, new JsonObject { ["model"] = active, ["from"] = servedModel });
                        servedModel = active;
                    }
                    if (data.Text("agent") is { } selected && selected != agent || reportedVariant != model.Text("variant"))
                    {
                        agent = data.Text("agent") ?? agent;
                        reportedVariant = model.Text("variant");
                        ReportSettings();
                    }
                }
                else if (itemParent is not null && tools.TryGetValue(itemParent, out var agentCall))
                {
                    agentCall.Model = NameOf(model);
                    Render(agentCall);
                }
                break;
            case "session.step.ended" when root:
                if (StepUsage(data.Object("tokens"), windows.GetValueOrDefault(servedModel ?? "")) is { } usage)
                {
                    processed += usage.Number("used_tokens") ?? 0;
                    if (data["cost"] is JsonValue cost && cost.TryGetValue<double>(out var value)) totalCost = (totalCost ?? 0) + value;
                    Usage(usage);
                }
                if (data["files"] is JsonArray { Count: > 0 }) return FollowUp.Changes;
                break;
            case "session.step.failed" when root && data.Object("error").Text("type") != "aborted": ReportFailure(data["error"]); break;
            case "session.retry.scheduled" when root:
                Emit(AgentKind.RequestRetry, new JsonObject { ["message"] = $"OpenCode retry {data.Number("attempt") ?? 0}. {Problem(data["error"])}" });
                break;
            case "session.text.started" or "session.text.delta" or "session.text.ended" or
                "session.reasoning.started" or "session.reasoning.delta" or "session.reasoning.ended":
                bool thought = type.StartsWith("session.reasoning.", StringComparison.Ordinal);
                var item = $"{data.Text("assistantMessageID")}:{(thought ? "reasoning" : "text")}:{data.Number("ordinal") ?? 0}";
                if (type.EndsWith(".delta", StringComparison.Ordinal))
                    Delta(item, thought ? "reasoning_text" : "assistant_text", data.Text("delta") ?? "", itemParent);
                else Item(item, TextItem(data.Text("text") ?? Content(item).Text("text") ?? "", thought),
                    type.EndsWith(".ended", StringComparison.Ordinal), itemParent);
                break;
            case "session.compaction.started" or "session.compaction.ended" when root:
                Emit(AgentKind.ContextCompacted, new JsonObject { ["in_progress"] = type == "session.compaction.started", ["trigger"] = data.Text("reason") });
                break;
            case "session.compaction.failed" when root: CompactionFailed($"OpenCode context compaction failed. {Problem(data["error"])}"); break;
            case "session.model.selected" when root && NameOf(data["model"]) is { } modelId:
                Model = modelId;
                reportedVariant = data.Object("model").Text("variant");
                Emit(AgentKind.SessionModel, new JsonObject { ["model"] = Model });
                ReportSettings();
                break;
            case "session.agent.selected" when root && data.Text("agent") is { } newAgent:
                agent = newAgent;
                ReportSettings();
                break;
            case "session.moved" when root && data.Object("location").Text("directory") is { } directory:
                server.Directory = directory;
                Move(directory);
                return FollowUp.Directory;
            case "session.tool.input.started" or "session.tool.called" or "session.tool.progress" or "session.tool.success" or "session.tool.failed":
                return ToolEvent(type, data, itemParent, message.Object("location").Text("directory"));
        }
        return null;
    }

    private void StartTurn(string id)
    {
        Begin(id);
        current = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
    }

    private void Synthetic(string id, JsonObject payload, string? parent)
        => Item(id, new JsonObject { ["kind"] = "other", ["provider_kind"] = "synthetic", ["summary"] = payload.Text("text") ?? "" }, true, parent);

    private static string Problem(JsonNode? error)
        => error.Text("message") is { } message ? error.Text("type") is { } type && type != "unknown" ?
            $"{message} ({type})" : message : error?.ToString() ?? "Unknown OpenCode error.";

    private void ReportFailure(JsonNode? error)
    {
        var message = Problem(error);
        if (failure == message) return;
        failure = message;
        Error(message);
    }

    internal static JsonObject? StepUsage(JsonObject? tokens, long window)
    {
        if (tokens.Number("input") is not { } input) return null;
        var output = (tokens.Number("output") ?? 0) + (tokens.Number("reasoning") ?? 0);
        var read = tokens.Object("cache").Number("read") ?? 0;
        var used = input + output + read + (tokens.Object("cache").Number("write") ?? 0);
        var usage = ProviderContent.Usage(input, output, read, used, window > 0 ? window : null);
        usage["turn_processed_tokens"] = null;
        return usage;
    }
}
