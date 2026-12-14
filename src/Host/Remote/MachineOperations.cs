using System.Text.Json.Nodes;
using Tcode.Remote;

namespace Tcode.Host;

public sealed partial class RemoteModule
{
    private void UpdateChild(SessionState lead, JsonObject child, string state)
    {
        if ((string?)child["state"] == "machine_left") return;
        child["state"] = state;
        child["updated_at"] = RemoteProtocol.Now;
        Changed(lead);
    }

    private void CompleteChild(SessionState lead, JsonObject child, string op)
    {
        if ((string?)child["pending"] == op) child.Remove("pending");
        if (op == "cancel") UpdateChild(lead, child, "cancelled");
        else if (op == "settle") UpdateChild(lead, child, "settled");
        else Changed(lead);
    }

    public void SettleRemoteChildren(SessionState lead)
    {
        var changed = false;
        foreach (var child in Rows(lead.Meta["remote_children"]))
        {
            if ((bool?)child["subagent"] != true || (string?)child["state"] is not ("reported" or "failed")
                || child["pending"] != null) continue;
            child["pending"] = "settle";
            changed = true;
        }
        if (changed) host.Changed();
        RemoteChildChanged(lead);
    }

    private async Task<JsonObject> ControlChildAsync(HostCall call)
    {
        var lead = host.Session(call.SessionId);
        var machine = call.Args.Required("machine");
        var id = call.Args.Required("thread_id");
        var op = call.Args.Required("op");
        var child = Child(lead, machine, id)
            ?? throw new ProtocolException("remote_child_state", "The lead did not start that thread on that machine.");
        var state = child.String("state");
        var open = state is "reported" or "failed";
        if ((string?)child["pending"] == "cancel")
        {
            if (op is "cancel" or "interrupt") return Wire.Unit();
            throw new ProtocolException("remote_child_state", "A cancellation is still pending.");
        }
        bool valid = op switch
        {
            "cancel" => state == "running" || open,
            "interrupt" => state == "running",
            "settle" => open && (bool?)child["subagent"] == true,
            _ => false
        };
        if (!valid) throw new ProtocolException("remote_child_state", "The remote thread cannot accept that operation now.");
        child["pending"] = op;
        Changed(lead);
        await host.FlushAsync(call.Cancel);
        await SendOperationAsync(lead, child, op).WaitAsync(call.Cancel);
        return Wire.Unit();
    }

    private Task SendOperationAsync(SessionState lead, JsonObject child, string op)
    {
        var machine = child.String("machine");
        var id = child.String("thread_id");
        return DispatchAsync(new("op", machine, id, lead.Id, op), async cancel =>
        {
            if ((string?)child["pending"] != op || Child(lead, machine, id) != child) return;
            if (op is not ("settle" or "interrupt" or "cancel"))
                throw new ProtocolException("decode_error", "Unknown remote child operation.");
            var args = new JsonObject
            {
                ["changes"] = new JsonArray(new JsonObject { ["thread_id"] = id, ["op"] = op })
            };
            var request = Control(lead, op == "settle" ? "update_threads" : "control_thread", args);
            try
            {
                var (result, _) = await native.SendAsync(machine, request, cancel);
                if ((string?)result["type"] != "control" || result["content"]?["results"] is not JsonArray { Count: > 0 } rows)
                    throw new ProtocolException("unexpected_reply", "The remote operation returned no result.");
                if ((string?)rows[0]?["outcome"] != "applied") throw Refused((string?)rows[0]?["reason"] ?? "Operation refused.");
                CompleteChild(lead, child, op);
            }
            catch (ProtocolException error) when (error.Code == "machine_unreachable") { }
            catch (ProtocolException)
            {
                if ((string?)child["pending"] == op)
                {
                    child.Remove("pending");
                    Changed(lead);
                }
                throw;
            }
        });
    }
}
