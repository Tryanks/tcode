using System.Text.Json.Nodes;
using static Tcode.Host.Providers.ProviderJson;

namespace Tcode.Host.Providers;

internal sealed partial class ClaudeSession
{
    private void ControlRequest(string id, JsonObject request)
    {
        var input = request.Object("input") ?? new();
        var parent = taskTools.GetValueOrDefault(request.Text("agent_id") ?? "");
        switch (request.Text("subtype"))
        {
            case "hook_callback":
                var worktree = input.Text("hook_event_name") switch
                {
                    "WorktreeCreate" when input.Text("cwd") is { } cwd && input.Text("name") is { } branch =>
                        new JsonObject { ["kind"] = "create", ["cwd"] = cwd, ["name"] = branch },
                    "WorktreeRemove" when input.Text("worktree_path") is { } path =>
                        new JsonObject { ["kind"] = "remove", ["path"] = path },
                    _ => null
                };
                if (worktree is null) { Observe(RespondAsync(id, new(), Stopping)); return; }
                worktrees.Add(id, worktree);
                Emit(AgentKind.WorktreeRequested, new JsonObject { ["request_id"] = id, ["request"] = worktree.Copy() });
                return;
            case "elicitation":
                try
                {
                    var form = new ProviderForm(request, false);
                    Ask(id, form.Questions, (answers, cancel) => RespondAsync(id, answers.Count == 0
                        ? new JsonObject { ["action"] = "cancel" } : form.Answer(answers), cancel), parent);
                }
                catch (NotSupportedException e)
                {
                    Warn(e.Message);
                    Observe(RespondAsync(id, new JsonObject { ["action"] = "decline" }, Stopping));
                }
                return;
            case "can_use_tool": break;
            case "request_user_dialog": return;
            default:
                Observe(RespondAsync(id, null, Stopping, $"Unsupported control request {request.Text("subtype")}."));
                return;
        }

        var name = request.Text("tool_name") ?? "";
        if (name == "AskUserQuestion")
        {
            var prompts = input.Rows("questions").Select((q, index) =>
                ProviderContent.Question(q.Text("question") ?? $"q-{index}", q.Text("question") ?? "", q.Text("header") ?? "",
                    q["options"], q.Flag("multiSelect"))).Copies();
            Ask(id, prompts, (answers, cancel) => RespondAsync(id, new JsonObject
            {
                ["behavior"] = "allow", ["updatedInput"] = new JsonObject
                {
                    ["questions"] = input["questions"]?.DeepClone() ?? new JsonArray(), ["answers"] = answers.DeepClone()
                }
            }, cancel), parent);
            return;
        }
        var isPlan = name == "ExitPlanMode";
        var item = request.Text("tool_use_id") ?? "plan-" + id;
        var detail = input.Text("file_path") ?? input.Text("path") ?? input.Text("command") ?? input.Text("description")
            ?? input.Text("query") ?? input.Text("url") ?? input.Text("pattern") ?? input.ToJsonString();
        var kind = name switch
        {
            "ExitPlanMode" => new JsonObject { ["kind"] = "plan", ["item_id"] = item, ["markdown"] = input.Text("plan") ?? "" },
            "Read" or "Glob" or "Grep" or "WebSearch" => new JsonObject { ["kind"] = "file_read", ["detail"] = detail },
            "Bash" or "PowerShell" => new JsonObject
            {
                ["kind"] = "exec_command", ["command"] = input.Text("command") ?? "", ["cwd"] = input.Text("cwd"),
                ["description"] = input.Text("description")
            },
            "Edit" or "Write" or "MultiEdit" or "NotebookEdit" => new JsonObject { ["kind"] = "file_change", ["changes"] = Changes(name, input) },
            _ => ToolApproval(name, input, detail)
        };
        if (isPlan && Content(item).Text("markdown") != kind.Text("markdown"))
            Item(item, new JsonObject { ["kind"] = "plan", ["markdown"] = kind.Text("markdown") }, parent: parent);

        var choices = new JsonArray(ApprovalChoice("allow", isPlan ? "Approve" : "Allow", "allow_once"),
            ApprovalChoice("deny", isPlan ? "Keep planning" : "Deny", "reject_once"));
        var suggestions = new Dictionary<string, JsonArray>();
        if (!isPlan)
            foreach (var group in request.Rows("permission_suggestions").GroupBy(entry => entry.Text("destination") ?? "session"))
            {
                var key = $"allow_suggestion:{suggestions.Count}";
                suggestions.Add(key, group.Copies());
                var caption = group.Key switch
                {
                    "session" => "Allow and remember for this session",
                    "userSettings" => "Allow and save to user settings",
                    "projectSettings" => "Allow and save to project settings",
                    "localSettings" => "Allow and save to local settings",
                    _ => "Allow and remember in " + group.Key
                };
                choices.Add(ApprovalChoice(key, caption, "allow_always"));
            }
        Approval(id, kind, choices, (decision, cancel) =>
        {
            var choice = Decision(decision);
            var answer = new JsonObject();
            if (choice is "deny" or "cancel" || decision.Text("feedback") is not null)
            {
                answer["behavior"] = "deny";
                answer["message"] = decision.Text("feedback") ?? (choice == "deny" ? "User declined tool execution." : "User cancelled tool execution.");
            }
            else
            {
                answer["behavior"] = "allow";
                answer["updatedInput"] = input.Copy();
                if (choice != "allow")
                    answer["updatedPermissions"] = suggestions.GetValueOrDefault(choice ?? "")?.DeepClone()
                        ?? throw new ProtocolException("invalid_choice", "Choose an offered permission option.");
            }
            return RespondAsync(id, answer, cancel);
        }, request.Trimmed("decision_reason"), parent, request.Trimmed("blocked_path"));
    }

    private static JsonArray Changes(string name, JsonObject input)
    {
        var path = input.Text("file_path") ?? input.Text("notebook_path");
        if (path is null) return [];
        var edits = name == "MultiEdit" ? input.Rows("edits") : [input];
        var hunks = new List<string>();
        foreach (var edit in edits)
        {
            var old = edit.Text("old_string");
            var next = edit.Text("new_string") ?? edit.Text("content") ?? edit.Text("new_source");
            if (old is null && next is null) continue;
            var from = string.IsNullOrEmpty(old) ? [] : old.Split('\n');
            var to = string.IsNullOrEmpty(next) ? [] : next.Split('\n');
            hunks.Add($"@@ -1,{from.Length} +1,{to.Length} @@");
            hunks.AddRange(from.Select(line => "-" + line));
            hunks.AddRange(to.Select(line => "+" + line));
        }
        return new JsonArray(new JsonObject
        {
            ["path"] = path, ["kind"] = name == "Write" ? "create" : "modify", ["diff"] = hunks.Count == 0 ? null : string.Join('\n', hunks)
        });
    }
}
