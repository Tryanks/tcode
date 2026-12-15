using System.Text;
using System.Text.Json.Nodes;
using static Tcode.Host.Providers.ProviderJson;

namespace Tcode.Host.Providers;

internal partial class AcpSession
{
    private readonly Dictionary<string, (string Id, string Kind, StringBuilder? ChildText)> fragments = [];

    protected override void Receive(JsonObject message)
    {
        if (message.Text("method") is not { } method) return;
        var args = message.Object("params") ?? new();
        if (method is "$/cancel_request" or "$/cancelRequest" or "notifications/cancelled")
        {
            if ((args["requestId"] ?? args["id"]) is { } key && pending.Remove(key.ToJsonString(), out var prompt))
                Withdraw(prompt.Request);
            return;
        }
        if (message["id"] is { } id)
        {
            var sessionId = args.Text("sessionId") ?? NativeId;
            var live = !loading && !opening && !args.Object("_meta").Flag("isReplay") &&
                (sessionId == NativeId || Children.ContainsKey(sessionId));
            if (!live && method == "session/request_permission")
            {
                Observe(Pipe.ReplyAsync(id, Cancelled(), Stopping));
                return;
            }
            try
            {
                if (method == "elicitation/create")
                {
                    if (!live || args.Text("sessionId") is null || args.Text("mode") != "form" || TurnId is null)
                        Observe(Pipe.ReplyAsync(id, CancelForm(), Stopping));
                    else RequestForm(id, args);
                }
                else if (method == "session/request_permission") Permission(id, args);
                else if (client is not null && AcpClient.Supports(method) && live)
                    Observe(ClientRequestAsync(id, method, args));
                else if (!HandleRequest(id, method, args))
                    Observe(Pipe.RejectAsync(id, -32601, "Unsupported ACP method.", Stopping));
            }
            catch (Exception e) { Observe(Pipe.RejectAsync(id, -32602, Command.Redact(e.Message), Stopping)); }
            return;
        }
        ReceiveNotification(method, args);
    }

    internal void ReceiveNotification(string method, JsonObject args)
    {
        if (loading || args.Object("_meta").Flag("isReplay")) return;
        if (method == "session/update" && args.Object("update") is { } update)
        {
            string session = args.Text("sessionId") ?? NativeId;
            Update(session, update);
        }
        else Notification(method, args);
    }

    protected virtual void Notification(string method, JsonObject data) { }

    private async Task ClientRequestAsync(JsonNode id, string method, JsonObject args)
    {
        try
        {
            var result = await client!.HandleAsync(method, args, Stopping);
            await Pipe.ReplyAsync(id, result, Stopping);
        }
        catch (Exception e) when (!Stopping.IsCancellationRequested)
        {
            await Pipe.RejectAsync(id, e is ArgumentException ? -32602 : -32603, Command.Redact(e.Message), Stopping);
        }
    }

    protected virtual bool HandleRequest(JsonNode id, string method, JsonObject data) => false;

    private static JsonObject CancelForm() => new() { ["action"] = "cancel" };

    private void RequestForm(JsonNode id, JsonObject data)
    {
        ProviderForm form;
        try { form = ProviderForm.ForAcp(data, Name); }
        catch (NotSupportedException e)
        {
            Warn(e.Message);
            Observe(Pipe.ReplyAsync(id, CancelForm(), Stopping));
            return;
        }

        var key = id.ToJsonString();
        var request = NewId("form");
        pending.Add(key, (request, cancel => Pipe.ReplyAsync(id, CancelForm(), cancel)));
        AskForm(request, form, async (response, cancel) =>
        {
            await Pipe.ReplyAsync(id, response, cancel);
            pending.Remove(key);
        }, data.Text("toolCallId") ?? Children.GetValueOrDefault(data.Required("sessionId")));
    }

    private static JsonObject Cancelled() => new() { ["outcome"] = new JsonObject { ["outcome"] = "cancelled" } };

    private void Permission(JsonNode id, JsonObject data)
    {
        var call = data.Object("toolCall") ?? new();
        var title = call.Text("title") ?? "";
        var changes = FileChanges(call);
        var kind = call.Text("kind") switch
        {
            "execute" => new JsonObject { ["kind"] = "exec_command", ["command"] = CommandText(call), ["cwd"] = null },
            _ when changes.Count > 0 => new JsonObject { ["kind"] = "file_change", ["changes"] = changes },
            "read" or "search" or "fetch" => new JsonObject { ["kind"] = "file_read", ["detail"] = title },
            _ => ToolApproval(ToolName(call), call["rawInput"], title)
        };
        var options = data.Rows("options").Where(choice => choice.Text("optionId") is not null).Select(choice =>
            ApprovalChoice(choice.Required("optionId"), choice.Text("name") ?? choice.Required("optionId"), choice.Text("kind") switch
            {
                "allow_once" => "allow_once", "allow_always" => "allow_always", "reject_always" => "reject_always", _ => "reject_once"
            })).Copies();
        var parent = Children.GetValueOrDefault(data.Text("sessionId") ?? "");
        if (call.Text("toolCallId") is { } callId)
        {
            var key = parent is null ? callId : $"{data.Text("sessionId")}/{callId}";
            if (!Calls.TryGetValue(key, out var target)) Calls[key] = target = new();
            foreach (var (field, value) in call)
                if (value is not null) target[field] = value.DeepClone();
        }
        AskApproval(id, kind, options, decision => PermissionAnswer(options, decision), parent);
    }

    internal static JsonObject PermissionAnswer(JsonArray options, JsonNode? decision)
    {
        var option = decision.Text("feedback") is not null
            ? options.FirstOrDefault(choice => choice.Text("kind") == "reject_once").Text("id") : Decision(decision);
        if (option is null || option == "cancel" && decision is JsonValue) return Cancelled();
        if (!options.Any(choice => choice.Text("id") == option))
            throw new ProtocolException("invalid_choice", "The permission option does not belong to this request.");
        return new JsonObject { ["outcome"] = new JsonObject { ["outcome"] = "selected", ["optionId"] = option } };
    }

    protected void AskApproval(JsonNode id, JsonObject kind, JsonArray choices, Func<JsonNode?, JsonObject> answer, string? parent = null)
    {
        var key = id.ToJsonString();
        var request = NewId("permission");
        pending.Add(key, (request, cancel => Pipe.ReplyAsync(id, answer("cancel"), cancel)));
        Approval(request, kind, choices, async (decision, cancel) =>
        {
            await ReplyToApprovalAsync(id, kind, answer(decision), cancel);
            pending.Remove(key);
        }, parent: parent);
    }

    protected virtual Task ReplyToApprovalAsync(JsonNode id, JsonObject kind, JsonObject response, CancellationToken cancel)
        => Pipe.ReplyAsync(id, response, cancel);

    protected void AskPlan(JsonNode id, JsonObject data, string field, JsonArray choices, Func<JsonNode?, JsonObject> answer)
    {
        string itemId = data.Text("toolCallId") ?? NewId("plan");
        var content = new JsonObject { ["kind"] = "plan", ["markdown"] = data.Text(field) ?? "" };
        Item(itemId, content, true);
        content["item_id"] = itemId;
        AskApproval(id, content, choices, answer);
    }

    protected void AskQuestions(JsonNode id, JsonArray questions, Func<JsonObject?, JsonObject> answer)
    {
        var key = id.ToJsonString();
        var request = NewId("dialog");
        pending.Add(key, (request, cancel => Pipe.ReplyAsync(id, answer(null), cancel)));
        Ask(request, questions, async (answers, cancel) =>
        {
            await Pipe.ReplyAsync(id, answer(answers.Count == 0 ? null : answers), cancel);
            pending.Remove(key);
        });
    }

    private async Task CancelPendingAsync(CancellationToken cancel)
    {
        foreach (var key in pending.Keys.ToArray())
            if (pending.Remove(key, out var prompt))
            {
                Withdraw(prompt.Request);
                await prompt.Cancel(cancel);
            }
    }

    protected void FlushText(string? session = null)
    {
        if (session is null)
        {
            foreach (var key in fragments.Keys.ToArray()) FlushText(key);
            return;
        }
        if (!fragments.Remove(session, out var part)) return;
        if (part.ChildText is { } text)
            Item(part.Id, TextItem(text.ToString(), part.Kind == "reasoning_text"), true, Children.GetValueOrDefault(session));
        else if (Content(part.Id) is { } content) Item(part.Id, content, true);
    }

    protected virtual void Update(string session, JsonObject data)
    {
        var parent = Children.GetValueOrDefault(session);
        var update = data.Text("sessionUpdate");
        switch (update)
        {
            case "agent_message_chunk":
            case "agent_thought_chunk":
                var block = data.Object("content");
                var text = block.Text("text") ?? block.Object("resource").Text("text") ?? block.Text("uri") ?? "";
                if (text.Length == 0) return;
                var kind = update == "agent_message_chunk" ? "assistant_text" : "reasoning_text";
                if (!fragments.TryGetValue(session, out var part) || part.Kind != kind)
                {
                    FlushText(session);
                    var key = NewId("chunk");
                    fragments[session] = part = parent is null ? (key, kind, null) : ($"{session}/{key}", kind, new StringBuilder());
                }
                if (part.ChildText is { } buffer) buffer.Append(text);
                else Delta(part.Id, kind, text);
                break;
            case "tool_call":
            case "tool_call_update":
                FlushText(session);
                if (data.Text("toolCallId") is not { } callId) return;
                var id = parent is null ? callId : $"{session}/{callId}";
                if (!Calls.TryGetValue(id, out var tool)) Calls[id] = tool = new();
                foreach (var (key, value) in data)
                    if (value is not null) tool[key] = value.DeepClone();
                MapTool(id, tool, parent);
                break;
            case "plan" when parent is null:
                Emit(AgentKind.PlanUpdated, new JsonObject { ["turn_id"] = TurnId, ["steps"] = ProviderContent.Steps(data, "entries") });
                break;
            case "available_commands_update" when parent is null:
                var commands = data.Rows("availableCommands").Where(command => command.Trimmed("name") is not null)
                    .Select(command => new JsonObject
                    {
                        ["name"] = command.Text("name"), ["kind"] = "command", ["description"] = command.Text("description")
                    }).Copies();
                Emit(AgentKind.ProviderCommands, new JsonObject { ["commands"] = commands });
                break;
            case "current_mode_update" when parent is null && data.Text("currentModeId") is { } mode:
                Registry.Changed(Registry.ModeId, mode);
                OptionsChanged();
                break;
            case "config_option_update" when parent is null:
                Registry.Ingest(data);
                OptionsChanged();
                break;
            case "usage_update" when parent is null:
                var usage = ProviderContent.Usage(null, null, context: data.Number("used"), window: data.Number("size"));
                if (data.Object("cost") is { } cost && string.Equals(cost.Text("currency"), "USD", StringComparison.OrdinalIgnoreCase))
                    usage["cost_usd"] = cost["amount"]?.DeepClone();
                Usage(usage);
                break;
        }
    }

    protected static string CommandText(JsonObject tool)
    {
        var input = tool.Object("rawInput");
        var command = input.Text("command") ?? string.Join(' ', input.Strings("command"));
        return command.Length > 0 ? command : tool.Text("title") ?? "";
    }

    protected virtual string ToolName(JsonObject tool)
    {
        var input = tool.Object("rawInput");
        var name = tool.Object("_meta").Object("x.ai/tool").Text("name");
        if (name == "use_tool") return ToolLabel(input.Trimmed("tool_name") ?? name);
        if (input.Text("providerIdentifier") is { } server && input.Text("toolName") is { } action) return $"{server}/{action}";
        return name ?? input.Text("_toolName") ?? tool.Text("title") ?? tool.Text("kind") ?? "tool";
    }

    internal static string ToolLabel(string wire)
    {
        var separator = wire.IndexOf("__", StringComparison.Ordinal);
        if (separator <= 0 || separator + 2 == wire.Length || wire.StartsWith("mcp__", StringComparison.Ordinal) || wire.Contains('/'))
            return wire;
        return wire[..separator] + "/" + wire[(separator + 2)..];
    }

    protected virtual void Written(string file, string? before, string after)
    {
        var entry = Calls.Reverse().FirstOrDefault(pair => pair.Value.Text("status") is not ("completed" or "failed")
            && pair.Value.Text("kind") is "edit" or "delete" or "move");
        if (entry.Value is null) return;
        var contents = entry.Value["content"] as JsonArray;
        if (contents is null) entry.Value["content"] = contents = [];
        contents.Add(new JsonObject { ["type"] = "diff", ["path"] = file, ["oldText"] = before, ["newText"] = after });
        MapTool(entry.Key, entry.Value, null);
    }

    internal static JsonArray FileChanges(JsonObject call)
    {
        var changes = new JsonArray();
        string? kind = call.Text("kind") switch { "edit" => "modify", "delete" => "delete", "move" => "rename", _ => null };
        var seen = new HashSet<string>();
        foreach (var diff in call.Rows("content").Where(piece => piece.Text("type") == "diff"))
        {
            if (diff.Text("path") is not { } path || !seen.Add(path)) continue;
            var old = diff.Text("oldText") ?? "";
            var next = diff.Text("newText") ?? "";
            changes.Add(new JsonObject
            {
                ["path"] = path, ["kind"] = kind is "delete" or "rename" ? kind : old.Length == 0 ? "create" : "modify",
                ["diff"] = TextDiff(path, old, next, diff.Object("_meta"))
            });
        }
        if (kind is not null && changes.Count == 0)
            foreach (var location in call.Rows("locations"))
                if (location.Text("path") is { } path && seen.Add(path))
                    changes.Add(new JsonObject { ["path"] = path, ["kind"] = kind, ["diff"] = null });
        return changes;
    }

    private static string? TextDiff(string path, string before, string after, JsonObject? meta)
    {
        if (meta?["details"] is JsonArray details) meta = details.Count == 1 ? details[0] as JsonObject : null;
        long left = Math.Max(1, meta.Number("old_line") ?? 1);
        long right = Math.Max(1, meta.Number("new_line") ?? 1);
        var (hunks, _, _) = TextHunks.Build(before, after, left, right, false, false);
        if (hunks.Length == 0) return null;
        string from = before.Length == 0 ? "/dev/null" : "a/" + path;
        string to = after.Length == 0 ? "/dev/null" : "b/" + path;
        return $"--- {from}\n+++ {to}\n{hunks}";
    }

    protected virtual void MapTool(string id, JsonObject tool, string? parent)
    {
        var status = tool.Text("status") switch
        {
            "completed" => "completed", "failed" => "failed", "cancelled" => "interrupted", "declined" => "declined", _ => "in_progress"
        };
        var raw = tool.Object("rawOutput");
        long? exit = raw.Number("exitCode") ?? raw.Number("exit_code");
        var output = new JsonArray();
        foreach (var piece in tool.Rows("content"))
        {
            if (piece["content"] is { } block) output.Add(block.DeepClone());
            if (piece.Text("terminalId") is { } key && client?.Output(key) is { } value)
            {
                exit ??= value.Object("exitStatus").Number("exitCode");
                output.Add(value.Text("output"));
            }
        }
        if (output.Count == 0 && tool["rawOutput"] is { } result)
        {
            var streams = string.Join('\n', new[] { raw.Text("stdout"), raw.Text("stderr") }.Where(text => text?.Length > 0));
            output.Add(streams.Length > 0 ? streams : result.DeepClone());
        }
        var input = tool.Object("rawInput");
        var arguments = input.Text("providerIdentifier") is not null && input.Text("toolName") is not null ?
            input?["args"] : tool["rawInput"];
        var item = ToolItem(ToolName(tool), arguments, output.Count > 0 ? output : null, status);
        var changes = FileChanges(tool);
        if (tool.Text("kind") == "execute") item = CommandItem(CommandText(tool), item.Text("output") ?? "", status, exit);
        else if (tool.Text("kind") == "think") item = TextItem(item.Text("output") ?? tool.Text("title") ?? "", true);
        else if (changes.Count > 0) item = new JsonObject
        {
            ["kind"] = "file_change", ["changes"] = changes, ["status"] = status, ["output"] = item.Text("output")
        };
        else if (tool.Text("kind") == "read" && tool.Rows("locations").FirstOrDefault() is { } location)
            item["family"] = new JsonObject { ["type"] = "read", ["path"] = location.Text("path"), ["first_line"] = location.Number("line") };
        PresentTool(id, item, status != "in_progress", parent);
    }

    protected virtual void PresentTool(string id, JsonObject item, bool complete, string? parent)
        => Item(id, item, complete, parent);
}
