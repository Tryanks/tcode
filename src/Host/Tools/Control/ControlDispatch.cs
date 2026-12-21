using System.Text.Json.Nodes;
using static Tcode.Host.ToolValues;

namespace Tcode.Host;

internal sealed partial class ControlTools
{
    public Task<JsonObject> InvokeAsync(SessionState caller, string tool, JsonObject args, CancellationToken cancel)
    {
        var origin = new Origin(caller, host.CallerPeer(caller));
        var peer = Peer(origin);
        CheckSpace(peer, tool, args);
        cancel.ThrowIfCancellationRequested();
        if (args["machine"] is not null || tool is "list_machines" or "start_thread_on_machine")
            return Forward(origin, tool, args, cancel);
        var input = Copy(args);
        ResolveSelf(input, caller.Id);
        return Invoke(origin, tool, input, cancel);
    }

    public Task<JsonObject> IncomingAsync(HostPeer peer, string callerId, string tool, JsonObject args, CancellationToken cancel)
    {
        if (string.IsNullOrWhiteSpace(callerId) || string.IsNullOrWhiteSpace(peer.MachineId) ||
            peer.SpaceId != null || peer.ViewOnly || args["machine"] != null || args["attachments"] != null)
            throw Refused("This call is not available across machines.");
        var actor = new SessionState(callerId);
        actor.Meta["title"] = peer.Name;
        var origin = new Origin(actor, peer);
        Peer(origin);
        var definition = McpControl.Tools.FirstOrDefault(t => t.Name == tool);
        if (definition == null || !definition.OnMachine && tool is not ("start_thread" or "update_threads"))
            throw Refused("This tool only runs on the calling machine.");
        definition.Validate(args);
        var input = Copy(args);
        switch (tool)
        {
            case "list_threads":
                input["scope"] ??= "host";
                break;
            case "start_thread":
                _ = input.Required("project_id");
                break;
            case "control_thread":
                if (Objects(input["changes"]).Any(item =>
                    Variant(item["op"]).Name is not ("interrupt" or "cancel" or "steer_queued" or "drop_queued")))
                    throw Refused("Remote control is limited to interrupts, cancellations and editing queued messages.");
                break;
            case "update_threads":
                if (Objects(input["changes"]).Any(item => Text(item["op"]) != "settle" ||
                    !origin.Owns(Target(origin, item.Required("thread_id")))))
                    throw Refused("Only a lead can settle its own subagents.");
                break;
        }
        cancel.ThrowIfCancellationRequested();
        return Invoke(origin, tool, input, cancel);
    }

    private Task<JsonObject> Invoke(Origin origin, string tool, JsonObject args, CancellationToken cancel)
    {
        Task<JsonObject> Execute() => Dispatch(origin, tool, args, cancel);
        return tool is "send_message" or "control_thread" or "move_thread" &&
            Text(args["request_id"]) is { Length: > 0 } key
            ? Idempotent(origin, tool, key, Execute, cancel)
            : Execute();
    }

    private async Task<JsonObject> Dispatch(Origin origin, string tool, JsonObject args, CancellationToken cancel)
        => tool switch
        {
            "list_projects" => ListProjects(origin),
            "list_threads" => await ListThreads(origin, args, cancel),
            "get_thread" => Detail(origin, args.Required("thread_id")),
            "search" => await Search(origin, args, cancel),
            "outline" => await Outline(origin, args, cancel),
            "read" => await Read(origin, args, cancel),
            "search_in_item" => await SearchInItem(origin, args, cancel),
            "file_history" => await FileHistory(origin, args, cancel),
            "get_git" => await GetGit(origin, args, cancel),
            "get_pull_request" => GetPull(origin, args),
            "list_providers" => ListProviders(origin),
            "get_settings" => GetSettings(args),
            "read_terminal" => ReadTerminal(origin, Number(args["terminal_id"])),
            "review_candidates" => await Review(origin, args, cancel),
            "update_threads" => await UpdateThreads(origin, args, cancel),
            "settle_self" => SettleSelf(origin, args),
            "start_thread" => await StartThread(origin, args, cancel),
            "send_message" => await SendMessage(origin, args, cancel),
            "control_thread" => await ControlThread(origin, args, cancel),
            "pull_request" => await SourceAction(origin, args, true, cancel),
            "git" => await SourceAction(origin, args, false, cancel),
            "create_project" => await CreateProject(origin, args, cancel),
            "move_thread" => await MoveThread(origin, args, cancel),
            "notify_when" => NotifyWhen(origin, args),
            "cancel_notify" => await CancelNotify(origin, args, cancel),
            "respond_input" => await RespondInput(origin, args, cancel),
            "respond_approval" => await RespondApproval(origin, args, cancel),
            "report_result" => Report(origin, args),
            "terminal" => await Terminal(origin, args, cancel),
            "delete_threads" => await DeleteThreads(origin, args, cancel),
            "rewind" => await Rewind(origin, args, cancel),
            "patch_settings" => await PatchSettings(origin, args, cancel),
            "set_model_guide" => await SetGuide(origin, args, cancel),
            _ => throw Invalid("Unknown Control tool.")
        };

    private async Task<JsonObject> Forward(Origin origin, string tool, JsonObject args, CancellationToken cancel)
    {
        if (!Flag(host.Settings["control"]?["machines"], true) || host.Remote?.HasMachineLink != true ||
            args["attachments"] != null || tool is not ("list_machines" or "start_thread_on_machine") &&
            !McpControl.Tools.Any(t => t.Name == tool && t.OnMachine))
            throw Refused("This tool is not available across machines.");
        var result = await host.Remote.InvokeControlAsync(origin.Actor, tool, args, cancel);
        if (tool == "list_machines") return result;
        Peer(origin);
        string machine = args.Required("machine");
        string title = Text(result["machine"]?["name"]) ?? machine;
        var caller = origin.Actor;
        void Record(string id, string action, string? detail = null)
        {
            string? child = Text(Objects(caller.Meta["remote_children"]).FirstOrDefault(c =>
                Text(c["machine"]) == machine && Text(c["thread_id"]) == id)?["title"]);
            string label = id == "" ? title : $"{child ?? id} — {title}";
            host.Append(caller, new(AgentKind.ControlAction, new()
            {
                ["actor_thread_id"] = origin.Id, ["actor_title"] = Title(caller), ["action"] = action,
                ["detail"] = detail == null ? label : $"{label} — {detail}"
            }));
        }
        switch (tool)
        {
            case "start_thread_on_machine" when Flag(result["created"]):
                Record(result.Required("thread_id"), "start_thread");
                break;
            case "notify_when" when Text(result["id"]) is string id:
                var watches = ArrayAt(caller.Meta, "control_watches");
                if (Objects(watches).Any(w => Text(w["id"]) == id && Text(w["machine"]) == machine)) break;
                var watch = Watch(id, Strings(result["thread_ids"]), Strings(result["events"]));
                watch["machine"] = machine;
                watches.Add(watch);
                foreach (string thread in Strings(watch["thread_ids"])) Record(thread, "notify_when", id);
                Driver.Refresh(caller);
                break;
            case "cancel_notify":
                var removed = Strings(result["removed"]).ToHashSet();
                foreach (var row in Objects(caller.Meta["control_watches"]).Where(w => Text(w["machine"]) == machine &&
                    Text(w["id"]) is string key && removed.Contains(key)).ToArray())
                    row.Parent!.AsArray().Remove(row);
                if (removed.Count > 0) Record("", "cancel_notify", string.Join(", ", removed));
                Driver.Refresh(caller);
                break;
            case "respond_input" or "respond_approval" when Flag(result["answered"]):
                Record(args.Required("thread_id"), tool, Text(result["approval_id"] ?? result["request_id"]));
                break;
            case "send_message":
                foreach (var row in Objects(result["results"]).Where(r => Text(r["outcome"]) == "applied"))
                    Record(row.Required("target"), "send_" + Text(row["reason"]));
                break;
            case "control_thread":
                foreach (var (change, row) in Objects(args["changes"]).Zip(Objects(result["results"])))
                    if (Text(row["outcome"]) == "applied") Record(change.Required("thread_id"), Variant(change["op"]).Name);
                break;
        }
        return result;
    }
}
