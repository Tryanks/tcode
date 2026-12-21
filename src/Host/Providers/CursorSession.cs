using System.Text.Json.Nodes;
using static Tcode.Host.Providers.ProviderJson;

namespace Tcode.Host.Providers;

internal sealed class CursorSession(SessionBinding binding) : AcpSession(binding)
{
    private readonly Dictionary<string, JsonObject> todos = [];
    private readonly Dictionary<string, JsonObject> agents = [];
    private bool reportedFailure;
    internal override bool FailedInStream => reportedFailure;
    protected override void PromptAccepted(JsonObject fields) => reportedFailure = false;
    protected override bool ClientServices => false;
    protected override JsonObject ClientMeta => new() { ["parameterizedModelPicker"] = true, ["subagents"] = true };
    protected override HarnessCommand Prepare() => Command with { Arguments = ["--force", .. Command.Arguments, "acp"] };
    protected override string AuthError() => "Cursor is not signed in. Run cursor-agent login, or set CURSOR_API_KEY in Settings → Harnesses → Cursor, then try again.";

    protected override Task<JsonObject> EstablishAsync(CancellationToken cancel)
    {
        if (ForkPoint is not null) throw new ProtocolException("unsupported", "Cursor cannot fork this session.");
        var session = Resume("session_id");
        return OpenNativeAsync(session is null ? "session/new" : "session/load", session, cancel, true);
    }

    internal override async Task<(JsonArray Models, JsonArray Options)> ProbeAsync(CancellationToken cancel)
    {
        await ConnectAsync(cancel);
        JsonObject listed;
        try { listed = await Pipe.RequestAsync("cursor/list_available_models", new(), cancel); }
        catch (RpcFailure e) when (e.Code == -32000) { throw new ProtocolException("provider_not_authenticated", AuthError()); }
        return (Catalog(listed), []);
    }

    internal static JsonArray Catalog(JsonObject listed)
        => listed.Rows("models").Where(model => model.Trimmed("value") is not null)
            .Select(model => ModelSpec(model.Required("value"), model.Text("name") ?? model.Required("value"), false)).Copies();

    internal JsonArray UpdateTodos(JsonObject data)
    {
        if (!data.Flag("merge")) todos.Clear();
        foreach (var todo in data.Rows("todos"))
            if (todo.Text("id") is { } key && todo.Text("content") is not null) todos[key] = todo;
        var active = new JsonObject { ["todos"] = todos.Values.Where(todo => todo.Text("status") != "cancelled").Copies() };
        return ProviderContent.Steps(active, "todos");
    }

    internal static (JsonObject Reply, List<string> Unsent) Answers(JsonObject data, JsonObject? answers)
    {
        var unsent = new List<string>();
        var values = new JsonArray();
        var outcome = new JsonObject { ["outcome"] = answers is null ? "cancelled" : "skipped" };
        foreach (var question in data.Rows("questions"))
        {
            if (answers is null || question.Text("id") is not { } key) continue;
            var selected = new JsonArray();
            foreach (var label in ProviderContent.Answers(answers[key]).Where(text => !string.IsNullOrWhiteSpace(text)))
            {
                var option = question.Rows("options").FirstOrDefault(choice => choice.Text("label") == label);
                if (option.Text("id") is not { } id) unsent.Add(question.Text("prompt") ?? key);
                else selected.Add(id);
            }
            if (selected.Count > 0) values.Add(new JsonObject { ["questionId"] = key, ["selectedOptionIds"] = selected });
        }
        if (values.Count > 0)
        {
            outcome["outcome"] = "answered";
            outcome["answers"] = values;
        }
        return (new JsonObject { ["outcome"] = outcome }, unsent);
    }

    protected override bool HandleRequest(JsonNode id, string method, JsonObject data)
    {
        switch (method)
        {
            case "cursor/ask_question":
                var questions = data.Rows("questions").Select(q => ProviderContent.Question(q.Required("id"),
                    q.Required("prompt"), data.Text("title") ?? "", q["options"], q.Flag("allowMultiple"))).Copies();
                AskQuestions(id, questions, answers =>
                {
                    var (reply, unsent) = Answers(data, answers);
                    if (unsent.Count > 0) Warn("Cursor accepts only the listed options. No typed answer was sent for " + string.Join(", ", unsent));
                    return reply;
                });
                return true;
            case "cursor/create_plan":
                AskPlan(id, data, "plan", new JsonArray(ApprovalChoice("accept", "Accept", "allow_once"),
                    ApprovalChoice("reject", "Reject", "reject_once")), decision =>
                {
                    var result = new JsonObject
                    {
                        ["outcome"] = Decision(decision) switch { "accept" => "accepted", "cancel" => "cancelled", _ => "rejected" }
                    };
                    if (decision.Text("feedback") is { } feedback) result["reason"] = feedback;
                    return new JsonObject { ["outcome"] = result };
                });
                return true;
            case "cursor/update_todos":
                Emit(AgentKind.PlanUpdated, new JsonObject { ["turn_id"] = TurnId, ["steps"] = UpdateTodos(data) });
                break;
            case "cursor/task":
            case "cursor/generate_image":
                break;
            default: return false;
        }
        Observe(Pipe.ReplyAsync(id, new JsonObject(), Stopping));
        return true;
    }

    protected override void Update(string session, JsonObject data)
    {
        var kind = data.Text("sessionUpdate");
        if (data.Text("subagentSessionId") is { } child)
        {
            var meta = data.Object("_meta").Object("cursor");
            if (kind == "subagent_spawned" && meta.Text("toolCallId") is { } call)
            {
                var parent = Children.GetValueOrDefault(session);
                var id = parent is null ? call : $"{session}/{call}";
                Children[child] = id;
                var item = Agent(id, data.Trimmed("name"), data.Trimmed("task"));
                if (item.Text("status") != "in_progress") return;
                if (meta.Text("model") is { } model) item["model"] = model;
                Item(id, item, parent: parent);
            }
            else if (kind == "subagent_state_update" && Children.TryGetValue(child, out var key) && agents.TryGetValue(key, out var item))
            {
                var status = data.Text("state") switch
                {
                    "completed" => "completed", "failed" => "failed", "cancelled" or "disconnected" => "interrupted", _ => null
                };
                if (status is not null && item.Text("status") == "in_progress")
                {
                    FlushText(child);
                    item["status"] = status;
                    Item(key, item, true);
                }
            }
            return;
        }
        if (!Children.ContainsKey(session))
        {
            if (kind == "agent_message_chunk")
            {
                var text = data.Object("content").Text("text");
                reportedFailure = text?.StartsWith("\n\nError: ") == true || text is "\n\nPlease sign in to continue"
                    or "\n\nUpgrade your plan to continue" or "\n\nAdd a payment method to continue" or "\n\nCheck your settings to continue";
            }
            if (kind is "agent_thought_chunk" or "tool_call" or "tool_call_update" or "plan") reportedFailure = false;
        }
        base.Update(session, data);
    }

    private JsonObject Agent(string id, string? kind, string? description)
    {
        if (agents.TryGetValue(id, out var item))
        {
            if (kind is not null && item.Text("agent_type") == "subagent") item["agent_type"] = kind;
            if (description is not null && item.Trimmed("description") is null) item["description"] = description;
            return item;
        }
        agents[id] = item = new JsonObject
        {
            ["kind"] = "subagent", ["agent_type"] = kind ?? "subagent", ["description"] = description ?? "", ["status"] = "in_progress"
        };
        return item;
    }

    protected override void MapTool(string id, JsonObject tool, string? parent)
    {
        var input = tool.Object("rawInput");
        var raw = tool.Object("rawOutput");
        if (tool.Text("status") == "completed" && raw is not null)
        {
            if (raw.Flag("rejected") || raw.Flag("permissionDenied")) tool["status"] = "declined";
            else if (raw["error"] is not null || raw.Number("exitCode") is not (null or 0)) tool["status"] = "failed";
        }
        if (input.Text("_toolName") == "task" || agents.ContainsKey(id))
        {
            var agent = Agent(id, input.Trimmed("subagentType"), input.Trimmed("description"));
            if (agent.Text("status") != "in_progress") return;
            var status = tool.Text("status");
            if (status == "completed" && raw.Flag("isBackground"))
            {
                Item(id, agent, parent: parent);
                Background(id, parent);
                return;
            }
            bool complete = status is "completed" or "failed" or "declined";
            if (complete) agent["status"] = status;
            Item(id, agent, complete, parent);
        }
        else base.MapTool(id, tool, parent);
    }
}
