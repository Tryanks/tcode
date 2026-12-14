using System.Text.Json;
using System.Text.Json.Nodes;
using static Tcode.Host.Providers.ProviderJson;
using static Tcode.Host.Providers.ProviderContent;

namespace Tcode.Host.Providers;

internal sealed partial class CodexSession
{
    private readonly HashSet<string> reviews = [];

    private void ServerRequest(string method, JsonNode rpcId, JsonObject args)
    {
        var id = rpcId.ToString();
        if (method == "item/tool/requestUserInput")
        {
            var prompts = args.Rows("questions").Where(row => row.Trimmed("id") is not null)
                .Select(row => Question(row.Required("id"), row.Text("question") ?? "", row.Text("header") ?? "", row["options"])).Copies();
            Ask(id, prompts, (answers, cancel) =>
            {
                var result = new JsonObject();
                foreach (var (name, answer) in answers)
                    result[name] = new JsonObject { ["answers"] = StringArray(Answers(answer)) };
                return Pipe.ReplyAsync(rpcId, new JsonObject { ["answers"] = result }, cancel);
            });
            return;
        }
        if (method == "mcpServer/elicitation/request")
        {
            Elicit(rpcId, args);
            return;
        }
        var item = Content(args.Text("itemId") ?? "");
        var request = method switch
        {
            "item/commandExecution/requestApproval" => new JsonObject
            {
                ["kind"] = "exec_command", ["command"] = args.Text("command") ?? item.Text("command") ?? "", ["cwd"] = args.Text("cwd")
            },
            "item/fileChange/requestApproval" => new JsonObject
            {
                ["kind"] = "file_change", ["changes"] = item?["changes"]?.DeepClone() ?? new JsonArray()
            },
            "item/permissions/requestApproval" => ToolApproval("request_permissions", args["permissions"], args.Text("reason") ?? "Grant requested permissions"),
            _ => null
        };
        if (request is null)
        {
            Observe(Pipe.RejectAsync(rpcId, -32601, $"Unsupported Codex request {method}", Stopping));
            Warn($"Unsupported Codex request {method}");
            return;
        }
        var options = new JsonArray();
        var replies = new Dictionary<string, JsonObject>();
        var permissions = method == "item/permissions/requestApproval";
        if (permissions)
        {
            var requested = args.Object("permissions")?.Copy() ?? new JsonObject();
            foreach (var name in requested.Where(pair => pair.Value is null).Select(pair => pair.Key).ToList()) requested.Remove(name);
            foreach (var scope in new[] { "turn", "session", "decline" })
            {
                options.Add(ApprovalChoice(scope, scope == "decline" ? "Decline" : "Grant for this " + scope,
                    scope switch { "turn" => "allow_once", "session" => "allow_always", _ => "reject_once" }));
                replies[scope] = new JsonObject
                {
                    ["permissions"] = scope == "decline" ? new JsonObject() : requested.Copy(),
                    ["scope"] = scope == "session" ? "session" : "turn"
                };
            }
        }
        else
        {
            var decisions = args["availableDecisions"] as JsonArray ?? new JsonArray("accept", "acceptForSession", "decline", "cancel");
            for (int i = 0; i < decisions.Count; i++)
            {
                var decision = decisions[i];
                var option = decision?.ToString() switch
                {
                    "accept" => ApprovalChoice("accept", "Allow once", "allow_once"),
                    "acceptForSession" => ApprovalChoice("acceptForSession", "Allow for this session", "allow_always"),
                    "decline" => ApprovalChoice("decline", "Decline", "reject_once"),
                    _ when decision.Object("acceptWithExecpolicyAmendment") is not null =>
                        ApprovalChoice("decision:" + i, "Allow and remember this command", "allow_always"),
                    _ when decision.Object("applyNetworkPolicyAmendment") is { } amendment =>
                        amendment.Object("network_policy_amendment").Text("action") == "deny"
                            ? ApprovalChoice("decision:" + i, "Deny this host", "reject_always")
                            : ApprovalChoice("decision:" + i, "Allow this host", "allow_always"),
                    _ => null
                };
                if (option is null) continue;
                options.Add(option);
                replies[option.Required("id")] = new JsonObject { ["decision"] = decision?.DeepClone() };
            }
        }
        Approval(id, request, options, async (decision, token) =>
        {
            string selected = Decision(decision) ?? "cancel";
            if (!replies.TryGetValue(selected, out var response))
            {
                if (selected != "cancel") throw new ProtocolException("unknown_decision", "Choose one of the offered actions.");
                response = permissions ? replies["decline"] : new JsonObject { ["decision"] = "cancel" };
            }
            await Pipe.ReplyAsync(rpcId, response.Copy(), token);
            if (permissions && selected == "cancel" && TurnId is not null) await InterruptAsync(token);
        }, args.Text("reason"));
    }

    private void Elicit(JsonNode rpcId, JsonObject args)
    {
        if (args.Text("mode") == "form" && args.Object("requestedSchema").Object("properties") is { Count: 0 })
        {
            var options = new JsonArray(ApprovalChoice("accept", "Allow once", "allow_once"));
            foreach (var scope in args.Object("_meta").Strings("persist").Where(value => value is "session" or "always"))
                options.Add(ApprovalChoice("accept:" + scope, scope == "session" ? "Allow for this session" : "Always allow", "allow_always"));
            options.Add(ApprovalChoice("decline", "Decline", "reject_once"));
            Approval(rpcId.ToString(), ToolApproval(args.Text("serverName") ?? "MCP", args.Object("_meta")?["tool_params"],
                args.Text("message") ?? "MCP approval"), options, (decision, token) =>
            {
                string selected = Decision(decision) ?? "cancel";
                if (!options.Any(option => option.Text("id") == selected)) selected = "cancel";
                var result = new JsonObject { ["action"] = selected.Split(':')[0] };
                if (selected.StartsWith("accept", StringComparison.Ordinal)) result["content"] = new JsonObject();
                if (selected.StartsWith("accept:", StringComparison.Ordinal)) result["_meta"] = new JsonObject { ["persist"] = selected[7..] };
                return Pipe.ReplyAsync(rpcId, result, token);
            });
            return;
        }
        try
        {
            if (args.Text("mode") is not ("url" or "form")) throw new NotSupportedException("MCP requested an unsupported form.");
            var form = new ProviderForm(args, true);
            AskForm();

            void AskForm() => Ask(rpcId.ToString(), (JsonArray)form.Questions.DeepClone(), (answers, token) =>
            {
                try { return Pipe.ReplyAsync(rpcId, form.Answer(answers), token); }
                catch (ProtocolException failure) when (failure.Code == "invalid_answer")
                {
                    Warn(failure.Message);
                    AskForm();
                    return Task.CompletedTask;
                }
            });
        }
        catch (NotSupportedException e)
        {
            Warn(e.Message);
            Observe(Pipe.ReplyAsync(rpcId, new JsonObject { ["action"] = "decline" }, Stopping));
        }
    }

    private void AsyncQuestions(JsonObject source)
    {
        var id = source.Required("id");
        var questions = new JsonArray();
        int index = 0;
        foreach (var question in source.Rows("questions"))
        {
            string key = new JsonArray("request_user_input_async", id, index++).ToJsonString();
            if (question.Trimmed("title") is { } title) questions.Add(Question(key, title, choices: question["options"]));
        }
        if (questions.Count == 0) return;
        if (openQuestion is not null) Withdraw(openQuestion);
        foreach (var question in questions) openQuestions.Add(question?.DeepClone());
        openQuestion = id;
        var prompts = openQuestions.OfType<JsonObject>().Copies();
        Ask(id, prompts, async (answers, token) =>
        {
            var reply = AsyncReply(prompts, answers);
            if (reply is { } response)
            {
                var request = $"codex-question-reply-{id}";
                Emit(AgentKind.SteerRequested, new JsonObject
                {
                    ["request_id"] = request, ["text"] = response.Display, ["attachments"] = new JsonArray()
                });
                await SteerAsync(request, Input(new JsonObject { ["text"] = response.Wire }), token);
            }
            if (openQuestion == id)
            {
                openQuestion = null;
                openQuestions = [];
            }
        }, asynchronous: true);
    }

    internal static (string Wire, string Display)? AsyncReply(JsonArray questions, JsonObject answers)
    {
        var responses = new JsonArray();
        var display = new List<string>();
        foreach (var question in questions.OfType<JsonObject>())
        {
            string key = question.Required("id");
            var text = string.Join(", ", Answers(answers[key])).Trim();
            if (text.Length == 0) continue;
            var title = string.Concat(question.Required("question").EnumerateRunes().Take(512)).Replace('\n', ' ').Replace('\r', ' ');
            responses.Add(new JsonObject { ["question"] = title, ["answer"] = text, ["questionItemId"] = key });
            display.Add($"> {title}\n\n{text}");
        }
        if (responses.Count == 0) return null;
        return ($"<send_user_message_question_reply>\n{responses.ToJsonString()}\n</send_user_message_question_reply>", string.Join("\n\n", display));
    }

    private void Review(JsonObject args)
    {
        if (args.Text("reviewId") is not { } id || args.Object("review") is not { } review) return;
        var status = review.Text("status");
        string title = args.Object("action").Text("command") ?? args.Object("action").Text("type") ?? "Action";
        var body = ToolItem("Auto-reviewer", args["action"], review["rationale"], status switch
        {
            "inProgress" => "in_progress", "approved" => "completed", _ => "failed"
        });
        body["family"] = new JsonObject { ["type"] = "review", ["action"] = title, ["risk"] = review.Text("riskLevel") };
        Item(id, body, status != "inProgress");
        if (status != "denied" || !reviews.Add(id)) return;
        const string approve = "thread/approveGuardianDeniedAction";
        var entry = args.Object("event")?.Copy() ?? new JsonObject
        {
            ["id"] = id, ["turn_id"] = args.Text("turnId"), ["target_item_id"] = args.Text("targetItemId"),
            ["started_at_ms"] = args.Number("startedAtMs"), ["completed_at_ms"] = args.Number("completedAtMs"),
            ["status"] = status, ["risk_level"] = review.Text("riskLevel"), ["rationale"] = review.Text("rationale"),
            ["user_authorization"] = review.Text("userAuthorization"), ["decision_source"] = args.Text("decisionSource"),
            ["action"] = GuardianValue(args["action"])
        };
        Approval("guardian:" + id, ToolApproval("Codex auto-review", args["action"], review.Text("rationale") ?? title),
            new JsonArray(ApprovalChoice(approve, "Approve this action", "allow_once")), async (decision, token) =>
            {
                if (Decision(decision) == approve)
                    await Pipe.RequestAsync(approve, new JsonObject { ["threadId"] = args.Text("threadId") ?? SessionId, ["event"] = entry.Copy() }, token);
            });
    }

    private static JsonNode? GuardianValue(JsonNode? value)
    {
        if (value is JsonArray array) return new JsonArray(array.Select(GuardianValue).ToArray());
        if (value is not JsonObject obj) return value?.DeepClone();
        var mapped = new JsonObject();
        foreach (var (key, child) in obj)
            mapped[JsonNamingPolicy.SnakeCaseLower.ConvertName(key)] = key is "type" or "source" && child is JsonValue
                ? JsonNamingPolicy.SnakeCaseLower.ConvertName(child.ToString()) : GuardianValue(child);
        return mapped;
    }
}
