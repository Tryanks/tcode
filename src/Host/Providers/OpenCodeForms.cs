using System.Globalization;
using System.Text.Json;
using System.Text.Json.Nodes;
using static Tcode.Host.Providers.ProviderJson;

namespace Tcode.Host.Providers;

internal sealed partial class OpenCodeSession
{
    private async Task PermitAsync(string session, JsonObject request)
    {
        if (request.Text("id") is not { } id || !permissions.Add(id)) return;
        var path = SessionRoute(session) + "/permission/" + Uri.EscapeDataString(id) + "/reply";
        async Task Reply(JsonNode? decision, CancellationToken cancel)
        {
            var answer = Decision(decision);
            var body = new JsonObject { ["decision"] = answer is "once" or "always" ? answer : "reject" };
            if (decision.Text("feedback") is { } feedback) body["message"] = feedback;
            await server.PostAsync(path, body, cancel);
            permissions.Remove(id);
        }
        if (autoApprove)
        {
            var allow = new JsonObject { ["option"] = "once" };
            try
            {
                await Reply(allow, Stopping);
                Emit(AgentKind.ApprovalResolved, new JsonObject { ["request_id"] = id, ["decision"] = allow });
                return;
            }
            catch (HttpRequestException e) { Warn($"OpenCode did not accept the permission reply. {e.Message}"); }
        }
        var source = request.Object("source");
        var tool = tools.GetValueOrDefault($"{source.Text("messageID")}:{source.Text("id")}");
        var kind = ApprovalDetails(request, tool?.Name, tool?.Input);
        var reason = kind.Text("kind") == "tool_use" ? null : request.Text("message");
        Approval(id, kind, new JsonArray(ApprovalChoice("once", "Allow once", "allow_once"),
            ApprovalChoice("always", "Always allow", "allow_always"), ApprovalChoice("reject", "Reject", "reject_once")),
            Reply, reason, children.GetValueOrDefault(session));
    }

    internal static JsonObject ApprovalDetails(JsonObject request, string? name, JsonObject? input)
    {
        var paths = request.Strings("resources").ToArray();
        var action = request.Text("action") ?? "tool";
        return action switch
        {
            "shell" => new JsonObject
            {
                ["kind"] = "exec_command", ["command"] = input.Text("command") ?? string.Join('\n', paths), ["cwd"] = input.Text("workdir")
            },
            "edit" => new JsonObject
            {
                ["kind"] = "file_change",
                ["changes"] = request.Object("metadata")?["files"] is JsonArray list ? FileDiffs(list.OfType<JsonObject>()) :
                    paths.Select(path => new JsonObject { ["path"] = path, ["kind"] = "modify" }).Copies()
            },
            "read" or "grep" or "glob" => new JsonObject { ["kind"] = "file_read", ["detail"] = string.Join(", ", paths) },
            _ => ToolApproval(name ?? action, input ?? request["metadata"], paths.Length > 0 ? string.Join(", ", paths) : request.Text("message") ?? "")
        };
    }

    private void Form(string session, JsonObject form)
    {
        if (form.Text("id") is not { } id || !forms.Add(id)) return;
        var fields = form.Rows("fields").Where(row => !row.Flag("hidden") && row.Text("key") is not null).ToArray();
        var questions = fields.Select(field =>
        {
            var key = field.Required("key");
            var label = field.Text("title") ?? key;
            var kind = field.Text("type");
            var prefill = field["default"] is JsonValue value && value.GetValueKind() is JsonValueKind.Number or JsonValueKind.String
                ? value.ToString() : null;
            return ProviderContent.Question(key, field.Text("description") ?? label, label,
                kind == "boolean" ? new JsonArray("true", "false") : field["options"], kind == "multiselect", !field.Flag("required"), prefill);
        }).Copies();
        Ask(id, questions, async (answers, cancel) =>
        {
            var path = SessionRoute(session) + "/form/" + Uri.EscapeDataString(id);
            if (answers.Count == 0) await server.SendAsync(HttpMethod.Delete, path, null, cancel);
            else await server.PostAsync(path + "/reply", new JsonObject { ["answer"] = FormAnswer(fields, answers) }, cancel);
            forms.Remove(id);
        }, children.GetValueOrDefault(session));
    }

    internal static JsonObject FormAnswer(IEnumerable<JsonObject> fields, JsonObject answers)
    {
        var result = new JsonObject();
        foreach (var field in fields)
        {
            if (field.Text("key") is not { } key || field.Flag("hidden")) continue;
            var selected = ProviderContent.Answers(answers[key]).ToArray();
            if (selected.All(string.IsNullOrEmpty)) continue;
            switch (field.Text("type"))
            {
                case "multiselect": result[key] = StringArray(selected); break;
                case "boolean": result[key] = selected[0] == "true"; break;
                case "number":
                case "integer":
                    if (decimal.TryParse(selected[0], NumberStyles.Float, CultureInfo.InvariantCulture, out var number))
                        result[key] = number;
                    break;
                default: result[key] = string.Join(", ", selected); break;
            }
        }
        return result;
    }
}
