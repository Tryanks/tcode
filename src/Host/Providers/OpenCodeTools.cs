using System.Text;
using System.Text.Json.Nodes;
using static Tcode.Host.Providers.ProviderJson;

namespace Tcode.Host.Providers;

internal sealed partial class OpenCodeSession
{
    private readonly Dictionary<string, ToolCall> tools = [];
    private JsonArray lastTasks = [];

    private sealed class ToolCall(string id, string name, string? parent)
    {
        internal string Id => id;
        internal string Name => name;
        internal string? Parent => parent;
        internal JsonObject Input { get; set; } = new();
        internal string? Model { get; set; }
        internal string? Shell { get; set; }
        internal string? Directory { get; set; }
        internal JsonObject? Exit { get; set; }
        internal bool Polling { get; set; }
        internal string? Child { get; set; }
        internal long? Started { get; set; }
        internal StringBuilder Output { get; } = new();
    }

    internal static string ToolName(string wire, IEnumerable<string> names)
    {
        foreach (var name in names.OrderByDescending(name => name.Length))
        {
            var prefix = new string(name.Select(c => char.IsAsciiLetterOrDigit(c) || c == '-' ? c : '_').ToArray()) + "_";
            if (wire.Length > prefix.Length && wire.StartsWith(prefix, StringComparison.Ordinal))
                return name + "/" + wire[prefix.Length..];
        }
        return wire;
    }

    private static string ToolId(JsonObject data) => $"{data.Text("assistantMessageID")}:{data.Text("id")}";

    private FollowUp? ToolEvent(string type, JsonObject data, string? parent, string? directory)
    {
        string id = ToolId(data);
        if (!tools.TryGetValue(id, out var tool))
        {
            if (type is not ("session.tool.input.started" or "session.tool.called")) return null;
            tools[id] = tool = new(id, ToolName(data.Text("name") ?? "tool", mcp), parent);
        }
        var meta = data.Object("metadata");
        switch (type)
        {
            case "session.tool.input.started":
            case "session.tool.called":
                if (data.Object("input") is { } input) tool.Input = input;
                if (tool.Name != "todowrite") Render(tool);
                return null;
            case "session.tool.progress":
                if (tool.Name == "shell" && tool.Shell is null && meta.Text("shellID") is { } shell)
                {
                    tool.Shell = shell;
                    tool.Directory = directory;
                    tool.Polling = true;
                    return FollowUp.Shell;
                }
                if (tool.Name == "subagent" && meta.Text("sessionID") is { } child)
                {
                    tool.Child = child;
                    children[child] = id;
                }
                return null;
        }
        var success = type == "session.tool.success";
        if (success && tool.Name is "subagent" or "shell" && meta.Text("status") == "running")
        {
            tool.Started = DateTimeOffset.UtcNow.ToUnixTimeMilliseconds();
            Render(tool);
            Background(id, parent);
            SettleShell(tool);
            BackgroundList();
            return null;
        }
        if (tool.Name == "todowrite")
        {
            var tasks = meta?["todos"] is JsonArray ? meta : tool.Input;
            if (success && tasks?["todos"] is JsonArray)
                Emit(AgentKind.PlanUpdated, new JsonObject { ["turn_id"] = TurnId, ["steps"] = ProviderContent.Steps(tasks, "todos") });
        }
        else
        {
            var status = success ? "completed" :
                data.Object("error").Text("type") == "aborted" || meta.Flag("interrupted") ? "interrupted" : "failed";
            Render(tool, status, data, success ? null : Problem(data["error"]));
        }
        tools.Remove(id);
        BackgroundList();
        return null;
    }

    private void Render(ToolCall tool, string status = "in_progress", JsonObject? response = null, string? failureText = null,
        string? summary = null)
    {
        var input = tool.Input;
        var meta = response.Object("metadata");
        var item = ToolItem(tool.Name, input, response?["content"], status);
        var output = item.Text("output") is { Length: > 0 } text ? text : null;
        switch (tool.Name)
        {
            case "shell":
                var body = output ?? (tool.Output.Length > 0 ? tool.Output.ToString() : status == "failed" ? failureText : null);
                item = CommandItem(input.Text("command") ?? "", body ?? "", status, meta.Number("exit") ?? tool.Exit.Number("exit"));
                break;
            case "edit":
            case "write":
            case "patch":
                item = new JsonObject
                {
                    ["kind"] = "file_change", ["changes"] = Changes(tool.Name, input, output, meta),
                    ["status"] = status, ["output"] = failureText ?? output
                };
                break;
            case "subagent":
                item = new JsonObject
                {
                    ["kind"] = "subagent", ["status"] = status, ["agent_type"] = input.Text("agent") ?? "",
                    ["description"] = input.Text("description") ?? "", ["model"] = input.Text("model") ?? tool.Model,
                    ["summary"] = AgentOutput(summary ?? failureText ?? output)
                };
                break;
            default:
                if (status == "completed") NormalizeResult(item, tool.Name, input, meta);
                if (failureText is not null) item["output"] = failureText;
                break;
        }
        Item(tool.Id, item, status != "in_progress", tool.Parent);
    }

    private static string? AgentOutput(string? text)
    {
        if (text is null || !text.StartsWith("<subagent ", StringComparison.Ordinal) || text.IndexOf('\n') is not > 0) return text;
        var body = text[(text.IndexOf('\n') + 1)..].TrimEnd();
        return body.EndsWith("</subagent>", StringComparison.Ordinal) ? body[..^11].TrimEnd() : text;
    }

    private void AgentEnded(JsonObject payload)
    {
        var meta = payload.Object("metadata");
        if (meta.Text("source") != "subagent" || meta.Text("childID") is not { } child) return;
        var state = meta.Text("state") switch
        {
            "completed" => "completed", "error" => "failed", "cancelled" => "interrupted", _ => null
        };
        if (state is null) return;
        foreach (var tool in tools.Values.Where(tool => tool.Started is not null && tool.Child == child).ToArray())
        {
            Render(tool, state, summary: payload.Text("text"));
            tools.Remove(tool.Id);
        }
        BackgroundList();
    }

    private void ShellExited(JsonObject data)
    {
        if (data.Text("id") is not { } id || tools.Values.FirstOrDefault(tool => tool.Shell == id) is not { } call) return;
        call.Exit = data;
        SettleShell(call);
        BackgroundList();
    }

    private void SettleShell(ToolCall tool)
    {
        if (tool.Started is null || tool.Exit is null || tool.Polling || !tools.Remove(tool.Id)) return;
        Render(tool, tool.Exit.Text("status") == "killed" ? "interrupted" : "completed");
    }

    private async Task PollShellAsync(ToolCall tool, string id)
    {
        long cursor = 0;
        try
        {
            while (!Stopping.IsCancellationRequested && tools.ContainsKey(tool.Id))
            {
                var ended = tool.Exit is not null;
                var path = $"/api/shell/{Uri.EscapeDataString(id)}/output?cursor={cursor}";
                var page = (await server.SendAsync(HttpMethod.Get, path, null, Stopping, tool.Directory)).Object("data");
                if (!tools.ContainsKey(tool.Id)) break;
                if (page.Text("output") is { Length: > 0 } delta) ShellOutput(tool.Id, delta);
                long next = page.Number("cursor") ?? cursor;
                if (ended && (next <= cursor || next >= (page.Number("size") ?? next))) break;
                cursor = next;
                if (!ended) await Task.Delay(250, Stopping);
            }
        }
        catch (HttpRequestException e) when (e.StatusCode == System.Net.HttpStatusCode.NotFound) { }
        finally { ShellPollEnded(tool.Id); }
    }

    internal void ShellOutput(string id, string text)
    {
        if (!tools.TryGetValue(id, out var tool)) return;
        tool.Output.Append(text);
        Emit(AgentKind.Delta, new JsonObject { ["item_id"] = id, ["kind"] = "command_output", ["text"] = text });
    }

    internal void ShellPollEnded(string id)
    {
        if (!tools.TryGetValue(id, out var tool)) return;
        tool.Polling = false;
        SettleShell(tool);
        BackgroundList();
    }

    private IEnumerable<ToolCall> BackgroundWork()
        => tools.Values.Where(tool => tool.Started is not null && tool.Exit is null && (tool.Child ?? tool.Shell) is not null)
            .OrderBy(tool => tool.Id).DistinctBy(tool => tool.Child ?? tool.Shell);

    private void BackgroundList()
    {
        var work = BackgroundWork().Select(tool => new JsonObject
        {
            ["id"] = tool.Child ?? tool.Shell, ["item_id"] = tool.Id, ["kind"] = tool.Child is null ? "command" : "agent",
            ["name"] = tool.Child is null ? tool.Input.Text("command") ?? "" :
                tool.Input.Trimmed("description") ?? tool.Input.Text("agent") ?? "",
            ["started_at"] = tool.Started, ["started_reported"] = false
        }).Copies();
        if (JsonNode.DeepEquals(lastTasks, work)) return;
        lastTasks = work;
        Emit(AgentKind.BackgroundTaskList, new JsonObject { ["tasks"] = work });
    }

    private async Task StopTasksAsync(string? target, CancellationToken cancel)
    {
        foreach (var tool in BackgroundWork().Where(tool => target is null || (tool.Child ?? tool.Shell) == target).ToArray())
        {
            if (tool.Child is { } child)
            {
                var reply = await server.PostAsync(SessionRoute(child) + "/interrupt", new JsonObject(), cancel);
                if (!reply.Flag("interrupted", true)) Warn($"No running OpenCode subagent was found for {child}.");
            }
            else if (tool.Shell is { } shell)
                await server.SendAsync(HttpMethod.Delete, "/api/shell/" + Uri.EscapeDataString(shell), null, cancel, tool.Directory);
        }
    }
}
