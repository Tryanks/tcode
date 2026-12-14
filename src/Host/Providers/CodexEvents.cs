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
            Withdraw(key);
            if (approvalsByItem.Remove(key, out var item) && Content(item) is { } body && body.Text("status") == "in_progress")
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
                foreach (var childItem in parents.Values.Distinct())
                    if (Content(childItem).Text("status") == "in_progress") Background(childItem);
                Finish(status, continuing ? null : previousTurn);
                continuing = false;
                Observe(LoadBackgroundAsync());
                break;
            case "thread/closed": Disconnected(args.Text("reason")); break;
            case "thread/goal/updated": Goal(args.Object("goal")); break;
            case "thread/goal/cleared": Goal(null); break;
            case "thread/settings/updated" when args.Object("threadSettings") is { } settings:
                permission = CodexApi.EffectivePermission(settings);
                tier = settings.Text("serviceTier");
                configuredEffort = settings.Text("reasoningEffort");
                if (settings.Text("model") is { } model)
                {
                    Model = model;
                    Emit(AgentKind.SessionModel, new JsonObject { ["model"] = model });
                }
                ReportSettings();
                break;
            case "thread/tokenUsage/updated" when args.Object("tokenUsage") is { } usage && usage.Object("last") is { } last:
                var counts = ProviderContent.Usage(last.Number("inputTokens"), last.Number("outputTokens"),
                    last.Number("cachedInputTokens"), last.Number("totalTokens"), usage.Number("modelContextWindow"));
                counts["total_processed_tokens"] = usage.Object("total").Number("totalTokens");
                Usage(counts);
                break;
            case "turn/diff/updated":
                var (changes, complete) = ProviderContent.Diff(args.Text("diff") ?? "");
                if (!complete) Warn("Part of the turn diff has no file name.");
                Emit(AgentKind.TurnChangesUpdated, new JsonObject
                {
                    ["turn_id"] = args.Text("turnId") ?? TurnId, ["changes"] = changes, ["completeness"] = complete ? "exact" : "partial"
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
                    var input = (inputBuffer.GetValueOrDefault(command) + args.Text("stdin")).Replace("\r\n", "\n").Replace('\r', '\n').Split('\n');
                    inputBuffer[command] = input[^1];
                    var lines = (content["input"] ??= new JsonArray()).AsArray();
                    foreach (var line in input[..^1]) lines.Add(line);
                    if (input.Length > 1) Item(command, content);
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

    private void Lifecycle(JsonObject source, bool done, string? parent)
    {
        if (source.Text("id") is not { } id) return;
        var previous = Content(id);
        string status = source.Text("status") switch
        {
            "failed" or "error" => "failed", "declined" => "declined", "interrupted" => "interrupted",
            _ => done ? "completed" : "in_progress"
        };
        var type = source.Text("type");
        JsonObject body;
        switch (type)
        {
            case "userMessage": return;
            case "contextCompaction":
                Emit(AgentKind.ContextCompacted, new JsonObject { ["in_progress"] = !done });
                return;
            case "agentMessage" when source["questions"] is JsonArray { Count: > 0 }:
                body = ToolItem("request_user_input_async", new JsonObject { ["questions"] = source["questions"]!.DeepClone() }, status: status);
                if (done) AsyncQuestions(source);
                break;
            case "agentMessage":
                body = TextItem(source.Text("text") ?? previous.Text("text") ?? "");
                break;
            case "reasoning":
                var segments = source.Strings("summary").Concat(source.Strings("content"));
                body = TextItem(segments.Any() ? string.Join('\n', segments) : previous.Text("text") ?? "", true);
                break;
            case "plan" or "proposed_plan":
                body = new JsonObject { ["kind"] = "plan", ["markdown"] = source.Text("text") ?? previous.Text("markdown") ?? "" };
                break;
            case "commandExecution":
                body = CommandItem(source.Text("command") ?? previous.Text("command") ?? "",
                    source.Text("aggregatedOutput") ?? previous.Text("output") ?? "", status, source.Number("exitCode"));
                if (previous?["input"] is { } lines) body["input"] = lines.DeepClone();
                if (done) inputBuffer.Remove(id);
                break;
            case "fileChange":
                body = new JsonObject
                {
                    ["kind"] = "file_change", ["status"] = status, ["changes"] = source.Rows("changes").Select(row => new JsonObject
                    {
                        ["path"] = row.Text("path") ?? "", ["diff"] = row.Text("diff"),
                        ["kind"] = (row.Object("kind").Text("type") ?? row.Text("kind")) switch
                        {
                            "add" => "create", "delete" => "delete", _ when row.Object("kind").Text("movePath") is not null => "rename", _ => "modify"
                        }
                    }).Copies()
                };
                break;
            case "mcpToolCall" or "dynamicToolCall":
                var name = (type == "mcpToolCall" ? source.Text("server") + "/" : "") + source.Text("tool");
                body = ToolItem(name, source["arguments"], source.Object("error")?["message"] ?? source["result"] ?? source["contentItems"], status);
                break;
            case "collabAgentToolCall":
                body = ToolItem(source.Text("tool") ?? "agent", source, source["agentsStates"], status);
                break;
            case "imageView": body = new JsonObject { ["kind"] = "image_read", ["path"] = source.Text("path") ?? "" }; break;
            case "imageGeneration":
                body = ToolItem("image_generation", source["revisedPrompt"], source["result"], status);
                body["family"] = new JsonObject { ["type"] = "image_generation", ["prompt"] = source.Text("revisedPrompt") };
                break;
            case "webSearch": body = new JsonObject { ["kind"] = "web_search", ["query"] = source.Text("query") ?? "" }; break;
            default: body = new JsonObject { ["kind"] = "other", ["provider_kind"] = type ?? "unknown", ["summary"] = source.ToJsonString() }; break;
        }
        Item(id, body, done, parent);
    }
}
