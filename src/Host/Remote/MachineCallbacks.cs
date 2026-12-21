using System.Diagnostics;
using System.Text.Json.Nodes;
using Tcode.Remote;

namespace Tcode.Host;

public sealed partial class RemoteModule
{
    private readonly record struct Dispatch(string Kind, string Machine, string Thread, string Lead, string Id);
    private readonly Dictionary<Dispatch, Task> background = [];
    private readonly HashSet<Dispatch> queued = [];
    private readonly Dictionary<string, string> sentReports = [];
    private readonly SemaphoreSlim dispatchSlots = new(8);
    private readonly CancellationTokenSource stopping = new();
    private Task? checking;

    private void CheckMembers()
    {
        if (!native.IsListening || stopping.IsCancellationRequested || host.Stopping.IsCancellationRequested) return;
        foreach (var session in host.Sessions.Values.ToArray())
        {
            bool Departed(JsonObject item) => native.Registry!.Machine(item.String("machine")) == null;
            bool changed = false;
            foreach (var child in Rows(session.Meta["remote_children"]).Where(Departed))
            {
                if ((string?)child["state"] == "machine_left") continue;
                child["state"] = "machine_left";
                child["updated_at"] = RemoteProtocol.Now;
                child.Remove("pending");
                child.Remove("report_taken_unsent");
                changed = true;
            }
            if (session.Meta["remote_parent"] is JsonObject parent && Departed(parent))
            {
                session.Meta.Remove("remote_parent");
                session.Meta.Remove("expectation");
                changed = true;
            }
            foreach (var key in new[] { "remote_watches", "control_watches" })
            {
                if (session.Meta[key] is not JsonArray watches) continue;
                foreach (var watch in Rows(watches).Where(w => w["machine"] != null && Departed(w)).ToArray())
                    changed |= watches.Remove(watch);
            }
            if (changed) Changed(session);
            RemoteChildChanged(session);
        }
        if (HasMachineLink) checking ??= CheckAsync();
    }

    private async Task CheckAsync()
    {
        using var stop = CancellationTokenSource.CreateLinkedTokenSource(stopping.Token, host.Stopping);
        using var timer = new PeriodicTimer(TimeSpan.FromSeconds(30));
        try
        {
            while (await timer.WaitForNextTickAsync(stop.Token))
            {
                queued.RemoveWhere(key => key.Kind == "report" || !host.Sessions.ContainsKey(key.Thread));
                if (!HasMachineLink) continue;
                foreach (var session in host.Sessions.Values.ToArray()) RemoteChildChanged(session);
            }
        }
        catch (OperationCanceledException) when (stop.IsCancellationRequested) { }
    }

    private Task DispatchAsync(Dispatch key, Func<CancellationToken, Task> work)
    {
        if (background.TryGetValue(key, out var current)) return current;
        async Task RunAsync()
        {
            await Task.Yield();
            using var stop = CancellationTokenSource.CreateLinkedTokenSource(stopping.Token, host.Stopping);
            try
            {
                await dispatchSlots.WaitAsync(stop.Token);
                try { await work(stop.Token); }
                finally { dispatchSlots.Release(); }
            }
            finally { background.Remove(key); }
        }
        var pending = RunAsync();
        background.Add(key, pending);
        return pending;
    }

    private static async Task ObserveAsync(Task task)
    {
        try { await task; }
        catch (OperationCanceledException) { }
        catch (Exception error) { Trace.TraceWarning("Machine delivery deferred: {0}", error.Message); }
    }

    private void Send(Dispatch key, JsonObject request, Action<bool> complete)
    {
        if (background.ContainsKey(key) || queued.Contains(key)) return;
        _ = ObserveAsync(DispatchAsync(key, async cancel =>
        {
            bool accepted;
            try
            {
                var (result, _) = await native.SendAsync(key.Machine, request, cancel);
                if (result.String("type") != "done") throw new ProtocolException("unexpected_reply", "Expected a receipt.");
                accepted = true;
            }
            catch (ProtocolException error) when (error.Code == "out_of_scope")
            {
                accepted = false;
            }
            complete(accepted);
        }));
    }

    public void RemoteChildChanged(SessionState session)
    {
        if (!HasMachineLink || host.Stopping.IsCancellationRequested || stopping.IsCancellationRequested) return;
        foreach (var child in Rows(session.Meta["remote_children"]))
        {
            if ((string?)child["state"] == "machine_left") continue;
            var machine = child.String("machine");
            var id = child.String("thread_id");
            if ((bool?)child["report_taken_unsent"] == true && (string?)child["report_taken"] is string report)
            {
                Send(new("taken", machine, id, session.Id, report),
                    Wire.Tag("report_taken", new JsonObject { ["child_thread_id"] = id }), _ =>
                    {
                        if ((string?)child["report_taken"] != report) return;
                        child.Remove("report_taken_unsent");
                        Changed(session);
                    });
            }
            if ((string?)child["pending"] is string op) _ = ObserveAsync(SendOperationAsync(session, child, op));
        }
        if (session.Meta["remote_parent"] is JsonObject parent)
            SendToLead(session, parent.Required("machine"), parent.Required("thread_id"));
        if (session.Meta["remote_watches"] is not JsonArray watches) return;
        foreach (var watch in Rows(watches))
        {
            if ((string?)watch["fired"] is not string text) continue;
            var key = new Dispatch("watch", watch.String("machine"), session.Id, watch.String("thread_id"), watch.String("id"));
            Send(key, Callback(session, key.Lead, text, watch: key.Id), _ =>
            {
                if (watches.Remove(watch)) Changed(session);
            });
        }
    }

    private static JsonObject Callback(SessionState session, string lead, string text,
        string? report = null, string? state = null, string? watch = null)
    {
        var body = new JsonObject
        {
            ["thread_id"] = lead, ["from_thread_id"] = session.Id, ["from_title"] = Title(session), ["text"] = text
        };
        if (report != null) body["report"] = report;
        if (state != null) body["state"] = state;
        if (watch != null) body["watch"] = watch;
        return Wire.Tag("callback", body);
    }

    private void SendToLead(SessionState child, string machine, string lead)
    {
        if (child.Meta["cancelled_at"] != null || host.Sessions.GetValueOrDefault(child.Id) != child)
        {
            var key = new Dispatch("gone", machine, child.Id, lead, "");
            Send(key, Callback(child, lead, "", state: "cancelled"), _ => queued.Add(key));
            return;
        }
        if (child.Meta["expectation"] is JsonObject expected && (string?)expected["undelivered"] is string text
            && (string?)expected["undelivered_id"] is string report)
        {
            var key = new Dispatch("report", machine, child.Id, lead, report);
            string state = (string?)expected["state"] == "failed" ? "failed" : "reported";
            sentReports[child.Id] = report;
            Send(key, Callback(child, lead, text, report, state), accepted =>
            {
                if (accepted) queued.Add(key);
                else ClearReport(child, report);
            });
        }
        if (child.Extras["callback_questions"] is not JsonObject questions) return;
        foreach (var (id, question) in questions)
        {
            if ((string?)question is not string message) continue;
            var key = new Dispatch("question", machine, child.Id, lead, id);
            // The first approval can outrun the start_thread reply. Until the lead
            // records its child it rejects callbacks as out of scope. Only a receipt
            // suppresses the next delivery of a still-pending question.
            Send(key, Callback(child, lead, message), accepted =>
            {
                if (accepted) queued.Add(key);
            });
        }
    }

    private JsonObject TakeReport(string machine, string id)
    {
        if (!host.Sessions.TryGetValue(id, out var child) || (string?)child.Meta["remote_parent"]?["machine"] != machine)
            throw RemoteAccess.Outside("remote report");
        if ((string?)child.Meta["expectation"]?["undelivered_id"] is string report &&
            sentReports.GetValueOrDefault(id) == report) ClearReport(child, report);
        return Wire.Tag("done");
    }

    private void ClearReport(SessionState child, string report)
    {
        if (sentReports.GetValueOrDefault(child.Id) != report) return;
        sentReports.Remove(child.Id);
        queued.RemoveWhere(key => key.Kind == "report" && key.Thread == child.Id && key.Id == report);
        host.SessionsDriver?.RemoteReportTaken(child, report);
    }

    private static string OnMachine(string text, string thread, string machine)
    {
        foreach (var prefix in new[] { "[control] thread ", "[orchestrate] thread " })
        {
            var id = prefix + thread;
            if (text.StartsWith(id + " (\"", StringComparison.Ordinal)) return text.Insert(id.Length, "@" + machine);
        }
        return text;
    }

    private async Task<JsonObject> ReceiveCallbackAsync(string machine, JsonObject args, CancellationToken cancel)
    {
        var id = args.Required("thread_id");
        if (!host.Sessions.TryGetValue(id, out var lead) || lead.Meta["archived_at"] != null)
            throw RemoteAccess.Outside("remote lead");
        var thread = args.Required("from_thread_id");
        var text = OnMachine(args.String("text"), thread, machine);
        var done = Wire.Tag("done");
        ISessionDriver Driver() => host.SessionsDriver ?? throw Refused("Session delivery is unavailable.");
        if ((string?)args["watch"] is string watchId)
        {
            var watch = Rows(lead.Meta["control_watches"]).FirstOrDefault(w => (string?)w["id"] == watchId &&
                (string?)w["machine"] == machine && RemoteProtocol.Strings(w["thread_ids"]).Contains(thread));
            if (watch == null) throw RemoteAccess.Outside("remote watch");
            var targets = watch["thread_ids"]!.AsArray();
            var target = targets.First(t => (string?)t == thread);
            targets.Remove(target);
            try { await Driver().SendAgentAsync(lead, text, (string?)watch["space"], cancel); }
            catch
            {
                targets.Add(target);
                throw;
            }
            if (targets.Count == 0) lead.Meta["control_watches"]?.AsArray().Remove(watch);
            Changed(lead);
            return done;
        }
        var child = Child(lead, machine, thread) ?? throw RemoteAccess.Outside("remote child");
        var report = (string?)args["report"];
        if (report != null && (string?)child["report_taken"] == report)
        {
            child["report_taken_unsent"] = true;
            Changed(lead);
            RemoteChildChanged(lead);
            return done;
        }
        if ((string?)args["state"] is string state)
        {
            if (state is not ("reported" or "failed" or "cancelled" or "running" or "settled"))
                throw new ProtocolException("decode_error", "Unknown remote child state.");
            if (report != null) child["title"] = args.String("from_title");
            UpdateChild(lead, child, state);
        }
        if (report != null) await Driver().ReceiveRemoteReportAsync(lead, machine, thread, report, text, cancel);
        else if (!string.IsNullOrEmpty(text)) await Driver().SendAgentAsync(lead, text, null, cancel);
        return done;
    }
}
