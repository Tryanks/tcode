using System.Text.Json.Nodes;

namespace Tcode.Host;

public sealed partial class SessionModule
{
    private static string Header(Resident child) => $"[orchestrate] thread {child.Id} (\"{child.Meta["title"]}\")";

    private static string ReportText(Resident child, string state, string contents)
    {
        var usage = child.History.Usage;
        var tokens = new List<string>();
        if (Int(usage?["input_tokens"]) is { } input)
        {
            var cached = Int(usage?["cached_input_tokens"]);
            tokens.Add($"input {input}" + (cached > 0 ? $" (+{cached} cached)" : ""));
        }
        if (Int(usage?["output_tokens"]) is { } output) tokens.Add($"output {output}");
        if (Int(usage?["total_processed_tokens"] ?? usage?["used_tokens"]) is { } total) tokens.Add($"total {total}");
        string segment = tokens.Count == 0 ? "" : $" tokens: {string.Join(", ", tokens)}.";
        return $"{Header(child)} {state}.{segment}\n{contents}";
    }

    private static string FinalMessage(SessionTimeline history)
    {
        var entries = history.Entries.Reverse().SkipWhile(e => e.Kind != "assistant_message")
            .TakeWhile(e => e.Kind == "assistant_message").ToList();
        if (entries.Count == 0) return "(no assistant output)";
        return string.Concat(entries.TakeWhile(e => e.Turn == entries[0].Turn).Reverse().Select(e => (string?)e.Content["text"]));
    }

    private void SettleReport(Resident child, string status)
    {
        if (child.Turn || child.Meta["cancelled_at"] != null || Archived(child) ||
            child.Meta["expectation"] is not JsonObject expectation) return;
        long opened = (Int(expectation["opened_at"]) ?? 0) * 1000;
        var call = child.History.Entries.LastOrDefault(e => e.Kind == "tool_call" &&
            (e.EndedAt ?? e.StartedAt ?? opened) >= opened && (string?)e.Content["status"] is not (null or "in_progress") &&
            (string?)e.Content["name"] is "mcp__tcode_control__report_result" or "tcode_control.report_result"
                or "tcode_control__report_result" or "tcode_control/report_result");
        var delivered = (string?)expectation["delivered_item"];
        string? report = (string?)child.Extras["report_result"];
        if (report == null && call?.Content["input"] is JsonObject arguments) report = (string?)arguments["text"];
        if (report != null && (call != null && call.Id != delivered || child.Extras["report_result"] != null))
        {
            child.Extras.Remove("report_result");
            expectation["delivered_item"] = call?.Id ?? Id();
            expectation["state"] = "reported";
            DeliverReport(child, ReportText(child, delivered == null ? "reported" : "updated", "Result (reported via report_result):\n" + report));
            return;
        }
        if ((string?)expectation["state"] != "expected" || status == "interrupted") return;
        if (status == "failed")
        {
            var last = child.History.Entries.LastOrDefault()?.Content;
            FailReport(child, (string?)(last?["error"] ?? last?["message"]) ?? "the turn failed");
            return;
        }
        if (child.SettleBlocked || HoldsParent(child)) return;
        if (!Flag(expectation["reminded"]) && Flag(Caps(child.Provider)["mcp_servers"]) && ControlEnabled() &&
            child.Extras["mcp_servers_attached"]?.GetValue<bool>() != false)
        {
            expectation["reminded"] = true;
            Enqueue(child, NewMessage(child, reminder, "agent", [], (string?)child.Extras["turn_space"]));
            return;
        }
        expectation["state"] = "unreported";
        DeliverReport(child, ReportText(child, "unreported",
            "Final message (the child ended without report_result; this is a fallback, not its report):\n" + FinalMessage(child.History)));
    }

    private void FailReport(Resident child, string reason)
    {
        if (child.Meta["expectation"] is not JsonObject expectation || (string?)expectation["state"] != "expected") return;
        expectation["state"] = "failed";
        DeliverReport(child, ReportText(child, "failed", reason));
    }

    private void DeliverReport(Resident child, string text)
    {
        var expected = ObjectAt(child.Meta, "expectation");
        expected["undelivered"] = text;
        if (child.Meta["remote_parent"] != null) expected["undelivered_id"] = Id();
        else RecoverReport(child);
        Signal(child);
    }

    private void RecoverReport(Resident child)
    {
        if (Parent(child) is not { } lead || Archived(lead) || InTransit(lead) ||
            child.Meta["expectation"]?["undelivered"] is not { } pending) return;
        var text = pending.GetValue<string>();
        if (Rows(lead.Queue).Concat(lead.Steers.Select(p => p.Value).OfType<JsonObject>()).SelectMany(q => Rows(q["reports"]))
            .Any(delivery => (string?)delivery["child"] == child.Id && (string?)delivery["text"] == text)) return;
        Callback(lead, text, new() { ["child"] = child.Id, ["text"] = text }, (string?)child.Extras["turn_space"]);
    }

    private static bool ControlWake(string text) => text.StartsWith("[control] thread ", StringComparison.Ordinal);

    private void Callback(Resident lead, string text, JsonObject? report, string? space)
    {
        space ??= (string?)lead.Extras["turn_space"];
        bool steer = lead.Turn && Flag(Caps(lead.Provider)["supports_steering"]);
        var saved = steer ? null : Rows(lead.Queue).FirstOrDefault(q =>
            q != lead.Delivery && Flag(q["callback"]) && (string?)q["space"] == space &&
            ControlWake((string?)q["text"] ?? "") == ControlWake(text));
        if (saved != null)
        {
            saved["text"] = saved["text"] + "\n\n" + text;
            if (report != null) ArrayAt(saved, "reports").Add(report);
            Signal(lead);
            return;
        }
        var message = NewMessage(lead, text, "agent", [], space);
        message["callback"] = true;
        if (report != null) ArrayAt(message, "reports").Add(report);
        Track(lead, Submit(lead, message, steer));
    }

    public Task ReceiveRemoteReportAsync(SessionState lead, string machine, string thread, string report,
        string text, CancellationToken cancel)
    {
        cancel.ThrowIfCancellationRequested();
        var r = Thread(lead.Id);
        if (InTransit(r)) throw Moving();
        if (r.State != lead || Archived(r) || RemoteChild(r, machine, thread) is not { } remote)
            throw new ProtocolException("out_of_scope", "This thread is not the remote child's lead.");
        if ((string?)remote["report_taken"] == report)
        {
            remote["report_taken_unsent"] = true;
            host.Changed();
            host.Remote?.RemoteChildChanged(lead);
            return Task.CompletedTask;
        }
        if (!Rows(r.Queue).Concat(r.Steers.Select(p => p.Value).OfType<JsonObject>())
            .SelectMany(q => Rows(q["reports"])).Any(item => (string?)item["machine"] == machine &&
                (string?)item["child"] == thread && (string?)item["report"] == report))
            Callback(r, text, new()
            {
                ["machine"] = machine, ["child"] = thread, ["report"] = report, ["text"] = text
            }, null);
        return Task.CompletedTask;
    }

    private static JsonObject? RemoteChild(Resident lead, string machine, string thread)
        => Rows(lead.Meta["remote_children"]).FirstOrDefault(c => (string?)c["machine"] == machine &&
            (string?)c["thread_id"] == thread);

    private void AcknowledgeReports(Resident owner, JsonObject message)
    {
        foreach (var item in Rows(message["reports"]))
        {
            if ((string?)item["machine"] is { } machine)
            {
                var remote = RemoteChild(owner, machine, item.Required("child"));
                if (remote == null) continue;
                remote["report_taken"] = item.Required("report");
                remote["report_taken_unsent"] = true;
                remote["updated_at"] = Seconds;
                host.Changed();
                host.Remote?.RemoteChildChanged(owner.State);
                continue;
            }
            if (!sessions.TryGetValue(item.Required("child"), out var child) || child.Meta["expectation"] is not JsonObject pending ||
                (string?)pending["undelivered"] != (string?)item["text"]) continue;
            pending.Remove("undelivered");
            child.Meta["updated_at"] = Seconds;
            Signal(child);
        }
    }

    private static string Summary(JsonObject kind)
    {
        static string Quote(JsonNode? value) => $"\u0060{value}\u0060";
        return kind.Required("kind") switch
        {
            "exec_command" => "command " + Quote(kind["command"]),
            "file_read" => "file read " + Quote(kind["detail"]),
            "file_change" when kind["changes"] is JsonArray { Count: 1 } changes => "file change " + Quote(changes[0]?["path"]),
            "file_change" => $"{Rows(kind["changes"]).Count()} file changes",
            "tool_use" => "tool " + Quote(kind["name"]),
            "plan" => $"plan: {kind["markdown"]}",
            _ => kind.Required("kind")
        };
    }

    private async Task AutomaticApproval(Resident child, AgentEvent request, JsonObject args)
    {
        var process = child.Process;
        try
        {
            await Respond(child, new(HostPeer.Local, "respond_approval", args, host.Stopping), true);
        }
        catch when (Alive(child) && child.Process == process && !host.Stopping.IsCancellationRequested)
        {
            if (child.History.PendingApprovals.Any(p => JsonNode.DeepEquals(p["id"], request.Fields["id"])) &&
                !DeclineReviewed(child, request.Fields)) ChildQuestion(child, request, false);
            throw;
        }
    }

    private void ChildQuestion(Resident child, AgentEvent message, bool automatic = true)
    {
        bool remote = child.Meta["remote_parent"] != null;
        var lead = Parent(child);
        if (!child.Child || !remote && (lead == null || Archived(lead))) return;
        var data = message.Fields;
        var mode = ChildApproval;
        bool approval = message.Kind == AgentKind.ApprovalRequested;
        string id = data.Required(approval ? "id" : "request_id");
        var active = ObjectAt(child.Extras, "callback_questions");
        if (active.ContainsKey(id) || child.Resolving.Contains(id)) return;
        var scope = (string?)child.Extras["turn_space"];
        bool unrestricted = scope == null || (string?)host.Remote?.Policy(scope)?["approval"] == "any";
        if (automatic && approval && mode == "always_allow" && unrestricted && child.Process != null)
        {
            var option = Rows(data["options"]).Where(o => (string?)o["kind"] is "allow_always" or "allow_once")
                .OrderBy(o => (string?)o["kind"] == "allow_always" ? 0 : 1).FirstOrDefault();
            if (option != null)
            {
                var args = new JsonObject
                {
                    ["session_id"] = child.Id, ["request_id"] = id,
                    ["decision"] = new JsonObject { ["option"] = option["id"]?.DeepClone() }
                };
                Track(child, AutomaticApproval(child, message, args));
                return;
            }
        }
        var machine = remote ? "the machine after its @ as machine, and " : "and ";
        bool manual = mode == "manual";
        string text;
        if (approval)
        {
            var instruction = manual ? "The user answers it." :
                $"You are the approver: answer with tcode_control respond_approval, passing this thread_id {machine}approval_id with option: <exact id> or cancel: true; reject anything outside the brief's scope.";
            text = $"{Header(child)} is waiting for approval: {Summary(data["kind"]!.AsObject())} (approval_id: {id}). Native options: {data["options"]?.ToJsonString()}. {instruction}";
        }
        else
        {
            string delivery = (string?)data["delivery"] == "async"
                ? "the child keeps working and reads the answer when it arrives; the question lapses when its turn ends"
                : "the child is blocked until it is answered";
            var instruction = manual ? "The user answers it." :
                $"You are the decider: answer with tcode_control respond_input, passing this thread_id {machine}question_id with answers keyed by question id, a string (an option label or free text) for a single-choice question and an array of strings for a multi_select one, deciding from the brief and the user's instructions.";
            text = $"{Header(child)} is asking (question_id: {id}; {delivery}). Questions: {data["questions"]?.ToJsonString()}. {instruction}";
        }
        active[id] = text;
        if (lead != null) Callback(lead, text, null, scope);
        Signal(child);
    }

    private void RecordChildDecision(Resident r, AgentEvent message, JsonObject? author)
    {
        string id = message.Fields.Required("request_id");
        if (r.Extras["callback_questions"] is not JsonObject active || !active.Remove(id) ||
            Parent(r) is not { } parent) return;
        var answer = new JsonObject();
        if (message.Kind == AgentKind.ApprovalResolved)
        {
            answer["kind"] = "approval";
            Put(answer, "decision", message.Fields["decision"]);
            if (answer["decision"] is JsonObject choice && choice["option"] != null)
            {
                var request = r.History.PendingApprovals.FirstOrDefault(a => (string?)a["id"] == id);
                Put(answer, "label", Choice(request?["options"], choice.Required("option"))?["label"]);
            }
        }
        else
        {
            answer["kind"] = "input";
            Put(answer, "answers", message.Fields["answers"]);
        }
        host.Append(parent.State, new(AgentKind.ChildRequestSettled, new()
        {
            ["request_id"] = id, ["child_id"] = r.Id, ["answer"] = answer
        }), author: author);
    }

    public void RemoteReportTaken(SessionState child, string? reportId)
    {
        if (host.Sessions.GetValueOrDefault(child.Id) != child || child.Meta["remote_parent"] == null ||
            child.Meta["expectation"] is not JsonObject expectation ||
            (string?)expectation["undelivered_id"] != reportId || expectation["undelivered"] == null) return;
        expectation.Remove("undelivered_id");
        expectation.Remove("undelivered");
        child.Meta["updated_at"] = Seconds;
        Signal(ResidentFor(child));
    }
}
