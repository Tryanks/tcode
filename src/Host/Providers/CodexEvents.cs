using System.Text.Json;
using System.Text.Json.Nodes;
using static Tcode.Host.Providers.ProviderJson;

namespace Tcode.Host.Providers;

internal sealed partial class CodexSession
{
    private readonly Dictionary<string, string> parents = [];
    private readonly Dictionary<string, string> inputBuffer = [];
    private readonly Dictionary<string, string> approvalsByItem = [];
    private readonly HashSet<string> seenActivities = [];
    private readonly HashSet<string> notices = [];

    internal override async ValueTask ReceiveAsync(JsonObject message)
    {
        var node = message.Object("params").Object("item");
        if (node is not null && node.Text("type") == "imageView" && node.Trimmed("path") is { } path)
        {
            var previous = Content(node.Text("id") ?? "");
            node["image"] = previous?["image"]?.DeepClone() ?? await ProviderContent.ImageAsync(Path.GetFullPath(path, Cwd), null, Stopping);
        }
        Receive(message);
    }

    protected override void Receive(JsonObject message)
    {
        if (message.Text("method") is not { } method) return;
        var args = message.Object("params") ?? new JsonObject();
        if (message["id"] is { } rpcId)
        {
            if (args.Text("itemId") is { } parent) approvalsByItem[rpcId.ToString()] = parent;
            ServerRequest(method, rpcId, args);
            return;
        }
        if (method is "item/autoApprovalReview/started" or "item/autoApprovalReview/completed") { Review(args); return; }
        if (method == "serverRequest/resolved" && args["requestId"] is { } resolved)
        {
            var key = resolved.ToString();
            bool pending = PendingApproval(key);
            Withdraw(key);
            if (approvalsByItem.Remove(key, out var item) && pending && Content(item) is { } body && body.Text("status") == "in_progress")
            {
                body["status"] = "interrupted";
                Item(item, body, true);
            }
            return;
        }
        if (args.Object("item") is { } node && method is "item/started" or "item/updated" or "item/completed")
        {
            if (node.Text("type") == "subAgentActivity") { Child(node); return; }
            var child = args.Text("threadId");
            var parent = child is not null && child != SessionId ? parents.GetValueOrDefault(child) ?? "codex-subagent:" + child : null;
            if (node.Text("type") == "userMessage")
            {
                if (parent is null) Echo(node);
                return;
            }
            if (node.Text("type") == "contextCompaction")
            {
                if (parent is not null || method == "item/updated") return;
                bool done = method == "item/completed";
                if (done && Launch.Instructions is { Length: > 0 } text)
                    Observe(Pipe.RequestAsync("thread/inject_items", RestoredInstructions(text), Stopping));
                Emit(AgentKind.ContextCompacted, new JsonObject { ["in_progress"] = !done });
                return;
            }
            Lifecycle(node, method == "item/completed", parent);
            return;
        }
        if (args.Text("threadId") is { } threadId && SessionId is not null && threadId != SessionId) return;
        switch (method)
        {
            case "turn/started" when args.Object("turn").Text("id") is { } turn:
                Begin(turn);
                if (Interrupted) Observe(InterruptAsync(Stopping));
                break;
            case "turn/completed" when args.Object("turn") is { } finished:
                previousTurn = finished.Text("id") ?? TurnId;
                var status = finished.Text("status") switch { "interrupted" => "interrupted", "failed" => "failed", _ => "completed" };
                if (!Interrupted && status == "failed" && finished.Object("error").Text("codexErrorInfo") == "serverOverloaded")
                {
                    retryId = previousTurn;
                    Emit(AgentKind.TurnRetry, new JsonObject { ["retry"] = new JsonObject { ["turn_id"] = previousTurn, ["retry_at"] = null } });
                }
                if (LastUsage is not null) LastUsage["duration_ms"] = finished.Number("durationMs");
                ClearPendingInput();
                if (status == "completed" && !Interrupted)
                {
                    foreach (var commandId in RunningCommands) DetachCommand(commandId);
                    foreach (var childItem in parents.Values.Distinct())
                        if (Content(childItem).Text("status") == "in_progress") Background(childItem);
                }
                Finish(status, continuing ? null : previousTurn);
                continuing = false;
                Observe(LoadBackgroundAsync(afterTurn: true));
                break;
            case "thread/closed": Disconnected(args.Text("reason")); break;
            case "thread/goal/updated": Goal(args.Object("goal")); break;
            case "thread/goal/cleared": Goal(null); break;
            case "thread/settings/updated" when args.Object("threadSettings") is { } settings:
                activeSettings = settings.Copy();
                Emit(AgentKind.SessionModel, new JsonObject { ["model"] = settings.Text("model") ?? Model });
                ReportSettings();
                break;
            case "thread/tokenUsage/updated" when args.Object("tokenUsage") is { } usage && usage.Object("last") is { } last:
                var counts = ProviderContent.Usage(last.Number("inputTokens"), last.Number("outputTokens"),
                    last.Number("cachedInputTokens"), last.Number("totalTokens"), usage.Number("modelContextWindow"));
                counts["turn_processed_tokens"] = null;
                counts["used_tokens"] = last.Number("totalTokens");
                counts["total_processed_tokens"] = usage.Object("total").Number("totalTokens");
                Usage(counts);
                break;
            case "turn/diff/updated":
                var (changes, unread) = ProviderContent.Diff(args.Text("diff") ?? "");
                foreach (string part in unread) Warn("Part of the turn diff has no file name.\n" + part);
                Emit(AgentKind.TurnChangesUpdated, new JsonObject
                {
                    ["turn_id"] = args.Text("turnId") ?? TurnId, ["changes"] = changes, ["completeness"] = unread.Count == 0 ? "exact" : "partial"
                });
                break;
            case "turn/plan/updated":
                Emit(AgentKind.PlanUpdated, new JsonObject
                {
                    ["turn_id"] = args.Text("turnId") ?? TurnId, ["explanation"] = args.Text("explanation"), ["steps"] = ProviderContent.Steps(args, "plan")
                });
                break;
            case "item/plan/delta":
            case "item/agentMessage/delta":
            case "item/reasoning/summaryTextDelta":
            case "item/reasoning/textDelta":
            case "item/commandExecution/outputDelta":
            case "command/exec/outputDelta":
                if ((args.Text("itemId") ?? args.Text("processId")) is { } id)
                    Delta(id, method.Contains("reasoning") ? "reasoning_text" : method.EndsWith("outputDelta") ? "command_output" : "assistant_text",
                        args.Text("delta") ?? "");
                break;
            case "item/commandExecution/terminalInteraction":
                if (args.Text("itemId") is { } command && Content(command) is { } content)
                {
                    var (partial, entered) = TypedLines(inputBuffer.GetValueOrDefault(command), args.Text("stdin") ?? "");
                    inputBuffer[command] = partial;
                    if (entered.Count == 0) break;
                    var lines = (content["input"] ??= new JsonArray()).AsArray();
                    foreach (var line in entered) lines.Add(line);
                    Item(command, content);
                }
                break;
            case "model/rerouted":
                Emit(AgentKind.ServedModel, new JsonObject { ["from"] = args.Text("fromModel"), ["model"] = args.Text("toModel"), ["reason"] = args.Text("reason") });
                break;
            case "error":
                var error = args.Object("error").Text("message") ?? args.Text("message") ?? "Codex reported an error.";
                if (args.Flag("willRetry")) Emit(AgentKind.RequestRetry, new JsonObject { ["message"] = Command.Redact(error) });
                else Error(error, true);
                break;
            case "warning" or "configWarning" or "deprecationNotice":
                if ((args.Text("message") ?? args.Text("summary")) is { } note && notices.Add(note))
                    Warn(args.Text("details") is { } details ? note + "\n" + details : note);
                break;
            case "mcpServer/startupStatus/updated" when args.Text("status") == "failed":
                Warn(args.Text("error") ?? "An MCP server failed to start.");
                break;
            case "skills/changed": Observe(LoadSkillsAsync()); break;
        }
    }

    private JsonObject RestoredInstructions(string text) => new()
    {
        ["threadId"] = SessionId,
        ["items"] = new JsonArray(new JsonObject
        {
            ["type"] = "message", ["role"] = "developer",
            ["content"] = new JsonArray(new JsonObject { ["type"] = "input_text", ["text"] = $"<tcode>{text}</tcode>" })
        })
    };

    private void Goal(JsonObject? state)
    {
        var goal = state is null ? null : new JsonObject
        {
            ["status"] = JsonNamingPolicy.SnakeCaseLower.ConvertName(state.Text("status") ?? "active"),
            ["objective"] = state.Text("objective") ?? "", ["tokens_used"] = state.Number("tokensUsed"),
            ["token_budget"] = state.Number("tokenBudget"), ["time_used_secs"] = state.Number("timeUsedSeconds")
        };
        Emit(AgentKind.GoalUpdated, new JsonObject { ["goal"] = goal });
    }

    private void Child(JsonObject activity)
    {
        string id = activity.Required("id"), thread = activity.Required("agentThreadId");
        string kind = activity.Text("kind") ?? "started";
        if (thread == SessionId || !seenActivities.Add(id + "\0" + thread + "\0" + kind)) return;
        if (!parents.TryGetValue(thread, out var parent)) parents[thread] = parent = kind == "started" ? id : "codex-subagent:" + thread;
        string path = activity.Text("agentPath") ?? "subagent";
        var prior = Content(parent);
        var request = prior.Object("input");
        var status = kind switch { "completed" => "completed", "interrupted" => "interrupted", "failed" => "failed", _ => "in_progress" };
        var body = new JsonObject
        {
            ["kind"] = "subagent", ["agent_type"] = request.Text("agent_type") ?? prior.Text("agent_type") ?? path.Split('/')[^1],
            ["description"] = request.Text("message") ?? prior.Text("description") ?? path, ["status"] = status,
            ["summary"] = activity.Text("message"), ["model"] = request.Text("model") ?? prior.Text("model"),
            ["effort"] = request.Text("reasoning_effort") ?? request.Text("reasoningEffort") ?? prior.Text("effort")
        };
        Item(parent, body, status != "in_progress");
        if (kind == "started") Observe(ReadChildAsync(parent, thread));
    }

    private async Task ReadChildAsync(string parent, string thread)
    {
        var result = await Pipe.RequestAsync("thread/read", new JsonObject { ["threadId"] = thread, ["includeTurns"] = false }, Stopping);
        if (Content(parent) is not { } item || item.Text("status") != "in_progress") return;
        if (result.Object("thread").Text("agentRole") is { } role) item["agent_type"] = role;
        if (result.Object("thread").Text("model") is { } model) item["model"] = model;
        Item(parent, item);
    }
}
