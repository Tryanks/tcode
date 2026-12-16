using System.Text;
using System.Text.Json.Nodes;
using static Tcode.Host.ToolValues;

namespace Tcode.Host;

internal sealed partial class ControlTools
{
    private void AllowAgent(Origin origin, string kind, string? profile, string? model, string? agent)
    {
        string account = string.IsNullOrWhiteSpace(profile) ? ProviderCapabilities.Builtin(kind) : profile.Trim();
        if (!Access(origin, account).Permits(model?.Trim(), agent?.Trim()))
            throw Refused("This profile, model or ACP agent is outside the permitted selection.");
    }

    private readonly HashSet<(string? Machine, string Actor, string Request)> starting = [];

    private async Task<JsonObject> StartThread(Origin origin, JsonObject args, CancellationToken cancel)
    {
        if (host.Remote?.MovingProject(Text(args["project_id"]) ?? origin.Actor.ProjectId) == true)
            throw Refused("This project is moving to another machine.");
        var kind = args.Required("provider").Trim() switch
        {
            "claude" => "claude_code", "opencode" => "open_code", var name => name
        };
        if (kind != "acp" && !ProviderCapabilities.Native.Contains(kind)) throw Invalid("Unknown provider.");
        AllowAgent(origin, kind, Text(args["profile"]), Text(args["model"]), Text(args["acp_agent"]));
        string key = args.Required("request_id");
        var request = (origin.Machine, origin.Id, key);
        bool created = !host.Sessions.Values.Any(t => Text(t.Meta["started_by"]?["thread_id"]) == origin.Id &&
            Text(t.Meta["started_by"]?["machine"]) == origin.Machine && Text(t.Meta["started_by"]?["request_id"]) == key)
            && starting.Add(request);
        SessionState target;
        try { target = await Driver.StartAgentThreadAsync(origin.Actor, origin.Source, args, cancel); }
        finally { if (created) starting.Remove(request); }
        Target(origin, target.Id);
        if (created) Audit(origin, target, "start_thread");
        var result = new JsonObject
        {
            ["thread_id"] = target.Id, ["created"] = created, ["title"] = Title(target), ["cwd"] = target.Cwd
        };
        if (HasLead(target.Meta)) result["subagent"] = true;
        Optional(result, "worktree_branch", target.Meta["worktree"]?["branch"]);
        return result;
    }

    private async Task<JsonObject> CreateProject(Origin origin, JsonObject args, CancellationToken cancel)
    {
        string path = args.Required("root");
        if (!Path.IsPathFullyQualified(path)) throw Invalid("Use the absolute path of an existing directory.");
        var prior = host.Projects.Keys.ToHashSet();
        var command = await InvokeCommand(origin, "create_project", new() { ["root"] = path }, cancel);
        string id = command.Required("content");
        if (!host.Projects.TryGetValue(id, out var project)) throw Refused("The project was closed.");
        bool created = !prior.Contains(id);
        if (created) Audit(origin, origin.Actor, "create_project", project.Required("name"));
        return new()
        {
            ["project_id"] = id, ["name"] = project.Required("name"), ["root"] = project.Required("root"),
            ["created"] = created
        };
    }

    private async Task<JsonObject> MoveThread(Origin origin, JsonObject args, CancellationToken cancel)
    {
        var target = Writable(origin, args.Required("thread_id"));
        string id = args.Required("project_id");
        if (host.Remote?.MovingProject(id) == true) throw Refused("This project is moving to another machine.");
        if (!host.Projects.TryGetValue(id, out var project) || !origin.Source.AllowsProject(id))
            throw Refused("Unknown project.");
        string root = project.Required("root");
        string relative = Text(args["cwd"])?.Trim() ?? "";
        if (Path.IsPathRooted(relative)) throw Invalid("Choose a relative path inside the project.");
        string cwd = relative.Length == 0 ? root : Path.GetFullPath(relative, root);
        if (!WorkspaceAccess.Within(root, cwd)) throw Refused("Choose a directory inside the project.");
        var before = (target.ProjectId, target.Cwd);
        await Driver.MoveAgentThreadAsync(target, origin.Source, id, cwd, origin.Actor == target, cancel);
        var name = project.Required("name");
        if ((target.ProjectId, target.Cwd) != before) Audit(origin, target, "move", name);
        return new() { ["thread_id"] = target.Id, ["project_id"] = id, ["project_name"] = name, ["cwd"] = target.Cwd };
    }

    private async Task<JsonObject> SendMessage(Origin origin, JsonObject args, CancellationToken cancel)
    {
        var mode = args["mode"] ?? throw Invalid("Specify a message delivery mode.");
        var delivery = Variant(mode).Name;
        string message = Text(args["text"]) ?? "";
        var attachments = args["attachments"] is JsonArray { Count: > 0 } paths
            ? await Driver.ReadAgentAttachmentsAsync(origin.Source, paths, cancel) : new JsonArray();
        if (string.IsNullOrWhiteSpace(message) && attachments.Count == 0)
            throw Invalid("A message or attachment is required.");
        var results = new JsonArray();
        foreach (string id in Strings(args["thread_ids"]))
        {
            try
            {
                var target = Writable(origin, id);
                if (delivery == "steer") host.CheckAccess(new(Peer(origin), "steer", new()
                    { ["session_id"] = target.Id }, cancel), "command");
                var effects = new JsonArray();
                if (IsSettled(target.Meta)) effects.Add("unsettled: a message reopens a settled thread");
                bool running = Flag(target.Status["activity"]?["turn_running"]);
                bool steer = delivery == "steer" && running &&
                    Flag(ProviderCapabilities.For(target.Meta.Required("provider"))["supports_steering"]);
                if (delivery == "steer" && !steer)
                    effects.Add(running ? "the provider cannot steer this running turn; queued instead"
                        : "no turn was running; queued instead");
                var previous = target.Meta["expectation"];
                bool expects = delivery != "schedule" && origin.Owns(target);
                if (expects)
                {
                    effects.Add(Text(previous?["state"]) == "expected"
                        ? "the report it owed for your previous message is replaced by one for this"
                        : "it owes you a report for this message");
                    target.Meta["expectation"] = new JsonObject { ["state"] = "expected", ["opened_at"] = Wire.Now / 1000 };
                }
                try
                {
                    await Driver.SendAutomatedAsync(target, origin.Source, message, "agent", mode,
                        (JsonArray)attachments.DeepClone(), cancel);
                }
                catch
                {
                    if (expects)
                    {
                        target.Meta.Remove("expectation");
                        Optional(target.Meta, "expectation", previous);
                    }
                    throw;
                }
                string action = delivery == "schedule" ? "scheduled" : steer ? "steered" : "queued";
                Audit(origin, target, "send_" + action);
                results.Add(Batch(id, "applied", action, effects.Count > 0 ? effects : null));
            }
            catch (ProtocolException error) { results.Add(Skipped(id, error)); }
        }
        return Results(results);
    }

    private async Task<JsonObject> ControlThread(Origin origin, JsonObject args, CancellationToken cancel)
    {
        var results = new JsonArray();
        foreach (var change in Objects(args["changes"]))
        {
            var id = change.Required("thread_id");
            try
            {
                var target = Writable(origin, id);
                var (op, values) = Variant(change["op"]);
                results.Add(await OperateThread(origin, target, op, values, cancel));
            }
            catch (ProtocolException error) { results.Add(Skipped(id, error)); }
        }
        return Results(results);
    }

    private async Task<JsonObject> OperateThread(Origin origin, SessionState target, string op, JsonObject values,
        CancellationToken cancel)
    {
        string provider = target.Meta.Required("provider");
        var args = new JsonObject { ["session_id"] = target.Id };
        string command = op, reason, action = op;
        string? detail = null;
        switch (op)
        {
            case "cancel":
                if (!origin.Owns(target)) throw Refused("Cancel stops only your own subagents.");
                command = "cancel_agent";
                reason = "cancelled";
                break;
            case "interrupt":
                reason = Flag(target.Status["activity"]?["turn_running"]) ? "interrupted" : "nothing was running";
                break;
            case "retry":
                command = "retry_turn";
                reason = "retrying";
                args["turn_id"] = detail = values.Required("turn");
                break;
            case "compact":
                if (!Flag(ProviderCapabilities.For(provider)["manual_compaction"]))
                    throw Refused("The provider has no manual compaction.");
                command = "compact_context";
                reason = "compacting";
                break;
            case "set_model":
                detail = values.Required("model");
                AllowAgent(origin, provider, Text(target.Meta["profile_id"]), detail, Text(target.Meta["acp_agent_id"]));
                args["model"] = detail;
                args["provider"] = provider;
                Optional(args, "profile_id", target.Meta["profile_id"]);
                command = "set_active_model";
                reason = "model set; it takes effect from the next turn";
                break;
            case "set_option":
                detail = values.Required("id");
                if (detail == Text(ProviderCapabilities.Permission(provider)?["id"]) ||
                    detail is "permissionMode" or "permissions" or "approvalMode" or "permission_mode" or "acp:mode")
                    throw Refused("An agent cannot change the approval mode.");
                args["id"] = detail;
                args["value"] = values["value"]?.DeepClone();
                command = "set_active_option";
                reason = "option set";
                break;
            case "fork" or "fork_at":
                command = "fork_thread";
                action = "fork";
                reason = "forked";
                args = new() { ["id"] = target.Id };
                if (op == "fork_at")
                {
                    var turns = Driver.Timeline(target).Turns;
                    var turn = Integer(values, "turn", 0, turns.Count - 1);
                    args["at"] = new JsonObject { ["turn"] = turn, ["checkpoint_id"] = turns[turn].Checkpoint };
                    detail = turn.ToString();
                }
                break;
            case "steer_queued" or "drop_queued":
                args["id"] = Number(values["id"], -1);
                detail = args["id"]!.ToString();
                reason = op == "drop_queued" ? "dropped" : "steered";
                break;
            default:
                throw Invalid("Unknown thread operation.");
        }
        var answer = await InvokeCommand(origin, command, args, cancel);
        Audit(origin, target, action, detail);
        var result = Batch(target.Id, "applied", reason);
        if (action == "fork") result["new_thread_id"] = answer.Required("content");
        return result;
    }

    private async Task<JsonObject> Terminal(Origin origin, JsonObject args, CancellationToken cancel)
    {
        var target = Writable(origin, args.Required("thread_id"));
        var (op, values) = Variant(args["op"]);
        var result = new JsonObject { ["thread_id"] = target.Id };
        var input = new JsonObject { ["session_id"] = target.Id };
        if (op == "open")
        {
            await InvokeCommand(origin, "new_terminal", input, cancel);
            Audit(origin, target, "terminal_open");
            result["status"] = "opening";
            result["note"] = "the shell starts in the background; get_thread lists its terminal id";
            return result;
        }
        if (op is not ("input" or "close")) throw Invalid("Unknown terminal operation.");
        long id = Number(values["terminal_id"], -1);
        if (terminals.Owner(id) != target.Id) throw Refused("This terminal does not belong to the requested thread.");
        input["terminal_id"] = id;
        if (op == "input") input["bytes"] = Convert.ToBase64String(Encoding.UTF8.GetBytes(Text(values["text"]) ?? ""));
        await InvokeCommand(origin, op == "input" ? "terminal_input" : "close_terminal", input, cancel);
        Audit(origin, target, "terminal_" + op, id.ToString());
        result["terminal_id"] = id;
        result["status"] = op == "input" ? "written" : "closed";
        return result;
    }
}
