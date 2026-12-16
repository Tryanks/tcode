using System.Text;
using System.Text.Json.Nodes;
using static Tcode.Host.ToolValues;

namespace Tcode.Host;

internal sealed partial class ControlTools
{
    private async Task<JsonObject> RespondInput(Origin origin, JsonObject args, CancellationToken cancel)
    {
        var target = Writable(origin, args.Required("thread_id"));
        if (target.Status["pending_user_input"] is not JsonObject pending ||
            Text(pending["request_id"]) is not string request ||
            Text(args["question_id"]) is string asked && request != asked)
            throw Refused("The requested question is no longer pending.");
        if (args["answers"] is not JsonObject answers) throw Invalid("Supply the answers keyed by question id.");
        var ids = Objects(pending["questions"]).Select(q => q.Required("id")).ToHashSet();
        if (!ids.SetEquals(answers.Select(answer => answer.Key)))
            throw Invalid("Provide an answer for every pending question and no other ids.");
        await InvokeCommand(origin, "respond_user_input", new()
        {
            ["session_id"] = target.Id, ["request_id"] = request, ["answers"] = answers.DeepClone()
        }, cancel);
        Audit(origin, target, "respond_input", request);
        return new() { ["thread_id"] = target.Id, ["request_id"] = request, ["answered"] = true };
    }

    private async Task<JsonObject> RespondApproval(Origin origin, JsonObject args, CancellationToken cancel)
    {
        var target = Writable(origin, args.Required("thread_id"));
        if (!origin.Owns(target)) throw Refused("Only the lead of a subagent can answer its approvals.");
        if (Text(host.Settings["orchestrate"]?["child_approval"]) == "manual")
            throw Refused("Subagent approvals are reserved for the user.");
        var pending = Objects(target.Status["pending_approvals"]).ToArray();
        string? specific = Text(args["approval_id"]);
        if (specific is null && pending.Length > 1) throw Invalid("Specify one pending approval_id.");
        var request = pending.FirstOrDefault(item => specific is null || specific == Text(item["id"]))
            ?? throw Refused("The requested approval is no longer pending.");
        if (Text(origin.Source.Policy?["approval"]) == "reviewed_only" && (specific is null || Text(request["kind"]?["kind"]) != "plan"))
            throw Refused("This space does not allow answering this approval.");
        string id = request.Required("id");
        bool dismiss = Flag(args["cancel"]);
        string? choice = Text(args["option"]);
        if (dismiss == (choice is not null)) throw Invalid("Provide either option or cancel: true.");
        if (!dismiss && !Objects(request["options"]).Any(option => Text(option["id"]) == choice))
            throw Invalid("Supply an option id offered by this approval.");
        JsonNode decision = dismiss ? (JsonNode)"cancel" : new JsonObject { ["option"] = choice };
        await InvokeCommand(origin, "respond_approval", new()
        {
            ["session_id"] = target.Id, ["request_id"] = id, ["decision"] = decision
        }, cancel);
        Audit(origin, target, "respond_approval", id);
        return new() { ["thread_id"] = target.Id, ["approval_id"] = id, ["answered"] = true };
    }

    private JsonObject Report(Origin origin, JsonObject args)
    {
        if (!HasLead(origin.Actor.Meta)) throw Refused("Only a dispatched subagent can report to a lead.");
        string text = args.Required("text");
        origin.Actor.Extras["report_result"] = text;
        host.Changed();
        return new() { ["ok"] = true, ["chars"] = text.EnumerateRunes().Count(), ["delivered_when"] = "turn_ends" };
    }

    private async Task<JsonObject> Rewind(Origin origin, JsonObject args, CancellationToken cancel)
    {
        var target = Writable(origin, args.Required("thread_id"));
        var turns = Driver.Timeline(target).Turns;
        int turn = Integer(args, "turn", 0, turns.Count - 1);
        var outcome = new TaskCompletionSource<AgentEvent?>(TaskCreationOptions.RunContinuationsAsynchronously);
        void Receive(SessionState session, AgentEvent message)
        {
            if (session == target && message.Kind is AgentKind.RewindCompleted or AgentKind.RewindFailed or AgentKind.RelayUndone)
                outcome.TrySetResult(message);
        }
        void CheckTarget()
        {
            if (host.Sessions.GetValueOrDefault(target.Id) != target) outcome.TrySetResult(null);
        }
        host.Appended += Receive;
        host.StateChanged += CheckTarget;
        try
        {
            await InvokeCommand(origin, "rewind_turn", new()
            {
                ["session_id"] = target.Id, ["mode"] = args.Required("mode"), ["turn"] = turn
            }, cancel);
            Audit(origin, target, "rewind", turn.ToString());
            var message = await outcome.Task.WaitAsync(cancel)
                ?? throw Refused("The target thread was removed before the rewind completed.");
            Target(origin, target.Id);
            var fields = message.Fields;
            var result = new JsonObject { ["thread_id"] = target.Id, ["turn"] = turn };
            switch (message.Kind)
            {
                case AgentKind.RewindCompleted:
                    result["status"] = fields["incomplete"] is not null ? "partial" : "completed";
                    result["restored"] = fields["mode"]?.DeepClone();
                    result["later_history"] = fields["later_history"]?.DeepClone();
                    result["files"] = fields["files"]?.DeepClone();
                    result["incomplete"] = fields["incomplete"]?.DeepClone();
                    result["undoable"] = fields["undo_token"] is not null;
                    result["restored_prompt"] = fields["prefill"]?.DeepClone();
                    break;
                case AgentKind.RewindFailed:
                    result["status"] = "failed";
                    result["reason"] = fields["failure"]?["reason"]?.DeepClone();
                    result["detail"] = fields["failure"]?["detail"]?.DeepClone();
                    break;
                case AgentKind.RelayUndone:
                    result["status"] = "completed";
                    result["restored"] = "conversation";
                    result["later_history"] = "truncated";
                    result["undoable"] = false;
                    break;
            }
            ControlText.Scrub(result);
            return result;
        }
        finally
        {
            host.StateChanged -= CheckTarget;
            host.Appended -= Receive;
        }
    }
}
