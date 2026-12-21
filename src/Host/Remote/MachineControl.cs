using System.Text.Json.Nodes;
using Tcode.Remote;

namespace Tcode.Host;

public sealed partial class RemoteModule
{
    private static ProtocolException Refused(string reason) => new("refused", reason);
    private static string MachineTitle(JsonObject machine) => (string?)machine["label"]?["text"] ?? machine.String("name");
    private static string Title(SessionState state) => (string?)state.Meta["title"] ?? string.Empty;

    private static JsonObject Control(SessionState lead, string tool, JsonObject args, string? requestId = null)
    {
        var caller = new JsonObject { ["thread_id"] = lead.Id, ["title"] = Title(lead) };
        if (requestId != null) caller["request_id"] = requestId;
        return Wire.Tag("control", new JsonObject { ["caller"] = caller, ["tool"] = tool, ["args"] = args });
    }

    private async Task<JsonObject> IncomingControlAsync(HostPeer peer, JsonObject request, CancellationToken cancel)
    {
        if (native.Registry?.AcceptThreads != true || host.Tools == null || (bool?)host.Settings["control"]?["enabled"] == false)
            throw new ProtocolException("machine_refuses", "This machine is not accepting control requests.");
        if (request["caller"] is not JsonObject caller || request["args"] is not JsonObject args || args["machine"] != null)
            throw Refused("A machine call needs a remote caller and cannot be forwarded.");
        var options = args.DeepClone().AsObject();
        if (caller["request_id"] != null) options["request_id"] = caller.Required("request_id");
        var result = await host.Tools.IncomingControlAsync(peer with { Name = (string?)caller["title"] ?? "" },
            caller.Required("thread_id"), request.Required("tool"), options, cancel);
        return Wire.Tag("control", result);
    }

    public Task<JsonObject> InvokeControlAsync(SessionState caller, string tool, JsonObject args, CancellationToken cancel)
        => host.OnHostAsync(() => ForwardAsync(caller, tool, args, cancel));

    private async Task<JsonObject> ForwardAsync(SessionState caller, string tool, JsonObject args, CancellationToken cancel)
    {
        if (!HasMachineLink || (bool?)host.Settings["control"]?["enabled"] == false ||
            (bool?)host.Settings["control"]?["machines"] == false)
            throw Refused("Enable group machines in Control settings and join a machine group first.");
        if (host.Sessions.GetValueOrDefault(caller.Id) != caller || caller.Meta["archived_at"] != null)
            throw Refused("The calling thread is unavailable.");
        if (caller.Extras["turn_space"] != null) throw Refused("A turn in a space cannot reach another machine.");
        if (tool == "list_machines") return await ListMachinesAsync(cancel);
        var machine = args.Required("machine");
        var registry = native.Registry!;
        var member = registry.Machine(machine);
        if (machine == registry.Id || member == null)
            throw Refused("Select another machine from list_machines.");
        var name = MachineTitle(member);
        var options = args.DeepClone().AsObject();
        options.Remove("machine");
        var start = tool == "start_thread_on_machine";
        if (start)
        {
            _ = options.Required("request_id");
            _ = options.Required("project_id");
            if ((bool?)options["subagent"] == true && caller.Meta["collaboration_id"] != null)
                throw Refused("Start subagents of a collaboration on this machine.");
            options.Remove("attachments");
        }
        else if (tool is not ("list_projects" or "list_threads" or "get_thread" or "outline" or "read" or "search_in_item"
            or "list_providers" or "send_message" or "control_thread" or "notify_when" or "cancel_notify"
            or "respond_input" or "respond_approval"))
            throw Refused($"{tool} runs on the calling machine only.");
        var requestId = start || tool is "control_thread" or "notify_when" or "send_message" ? (string?)options["request_id"] : null;
        var request = Control(caller, start ? "start_thread" : tool, options, requestId);
        JsonObject answer;
        try
        {
            var (result, _) = await native.SendAsync(machine, request, cancel);
            if (result.String("type") != "control" || result["content"] is not JsonObject value)
                throw new ProtocolException("unexpected_reply", "The peer did not reply to the control request.");
            answer = value.DeepClone().AsObject();
            if (host.Sessions.GetValueOrDefault(caller.Id) == caller)
            {
                if (start)
                {
                    var id = answer.Required("thread_id");
                    answer["link"] = $"tcode-thread://{id}@{machine}";
                    if ((bool?)options["subagent"] == true) RememberChild(caller, machine, requestId!, answer);
                }
                else if (tool is "send_message" or "control_thread")
                    ApplyResults(caller, machine, tool, options, answer);
            }
        }
        catch (ProtocolException error) when (error.Code == "machine_unreachable" && tool == "control_thread")
        {
            answer = QueueControl(caller, machine, name, options, error);
        }
        catch (ProtocolException error)
        {
            throw new ProtocolException(error.Code, $"Machine {name} ({machine}) reported {error.Message}");
        }
        answer["machine"] = new JsonObject { ["id"] = machine, ["name"] = name };
        await host.FlushAsync(cancel);
        return answer;
    }

    private async Task<JsonObject> ListMachinesAsync(CancellationToken cancel)
    {
        var registry = native.Registry!;
        var machines = new JsonArray();
        using var throttle = new SemaphoreSlim(8);
        async Task<JsonObject> DescribeAsync(string id)
        {
            var member = registry.Machine(id)!;
            bool here = registry.Id == id, reachable = here, sameVersion = here;
            if (!here)
            {
                await throttle.WaitAsync(cancel);
                try
                {
                    using var timeout = RemoteProtocol.Timeout(cancel, 5);
                    var (response, _) = await native.SendAsync(id, Wire.Tag("ping"), timeout.Token);
                    reachable = sameVersion = response.String("type") == "pong";
                }
                catch (ProtocolException error) { reachable = error.Code == "protocol_mismatch"; }
                catch (OperationCanceledException) when (!cancel.IsCancellationRequested) { }
                finally { throttle.Release(); }
            }
            return new JsonObject
            {
                ["id"] = id, ["name"] = MachineTitle(member), ["host_name"] = member.String("name"),
                ["this_machine"] = here, ["reachable"] = reachable, ["same_version"] = sameVersion,
                ["accepts_threads"] = member["accepts"]?["threads"]?.DeepClone(),
                ["accepts_projects"] = member["accepts"]?["projects"]?.DeepClone()
            };
        }
        foreach (var row in await Task.WhenAll(registry.Members().Select(DescribeAsync))) machines.Add(row);
        return new JsonObject { ["machines"] = machines };
    }

    private static JsonObject? Child(SessionState lead, string machine, string id)
        => Rows(lead.Meta["remote_children"]).FirstOrDefault(c => (string?)c["machine"] == machine && (string?)c["thread_id"] == id);

    private void RememberChild(SessionState lead, string machine, string request, JsonObject result)
    {
        var id = result.Required("thread_id");
        var children = (lead.Meta["remote_children"] ??= new JsonArray()).AsArray();
        if (Rows(children).Any(c => (string?)c["machine"] == machine &&
            ((string?)c["request_id"] == request || (string?)c["thread_id"] == id))) return;
        children.Add(new JsonObject
        {
            ["machine"] = machine, ["thread_id"] = id, ["title"] = (string?)result["title"] ?? "",
            ["request_id"] = request, ["subagent"] = true, ["state"] = "running", ["updated_at"] = RemoteProtocol.Now
        });
        Changed(lead);
    }

    private void ApplyResults(SessionState lead, string machine, string tool, JsonObject args, JsonObject answer)
    {
        var changes = Rows(args["changes"]).ToArray();
        var i = 0;
        foreach (var result in Rows(answer["results"]))
        {
            var change = i < changes.Length ? changes[i++] : null;
            if ((string?)result["outcome"] != "applied") continue;
            var target = (string?)result["target"] ?? (string?)change?["thread_id"];
            if (target == null || Child(lead, machine, target) is not { } child) continue;
            if (tool == "send_message" && args["mode"] is not JsonObject && (bool?)child["subagent"] == true)
                UpdateChild(lead, child, "running");
            else if (ToolValues.Text(change?["op"]) == "cancel") CompleteChild(lead, child, "cancel");
        }
    }

    private JsonObject QueueControl(SessionState lead, string machine, string name, JsonObject args, ProtocolException error)
    {
        var results = new JsonArray();
        foreach (var change in Rows(args["changes"]))
        {
            var id = change.Required("thread_id");
            var op = ToolValues.Text(change["op"]);
            var child = Child(lead, machine, id);
            var queued = child != null && op is "cancel" or "interrupt" && (string?)child["state"] != "machine_left";
            if (queued)
            {
                if ((string?)child!["pending"] != "cancel") child["pending"] = op;
                Changed(lead);
            }
            results.Add(new JsonObject
            {
                ["target"] = id, ["outcome"] = queued ? "applied" : "failed",
                ["reason"] = queued ? $"Queued for delivery when {name} is reachable." : error.Message
            });
        }
        return new JsonObject { ["results"] = results };
    }
}
