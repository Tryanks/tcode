using System.Text.Json.Nodes;

namespace Tcode.Host;

public sealed partial class SessionModule
{
    private static ProtocolException Unavailable(string text)
        => new("provider_unavailable", text);

    private static IProviderSession Live(Resident r) => r.Process ?? throw Unavailable("The provider is no longer running.");

    private void RegisterTurns()
    {
        foreach (var type in new[] { "send_turn", "schedule_turn", "confirm_relay_and_send", "steer" })
            host.Command(type, SendInput);
        foreach (var type in new[] { "steer_queued", "drop_queued", "move_queued" })
            host.Command(type, EditQueue);
        host.Command("respond_approval", call => Respond(Writable(call), call, true));
        host.Command("respond_user_input", call => Respond(Writable(call), call, false));
        host.Command("interrupt", call => InterruptAsync(Writable(call), true));
        host.Command("force_terminate", async call =>
        {
            var r = Writable(call);
            r.Process?.ForceStop();
            await StopAsync(r.State, call.Cancel);
            Signal(r);
            return Wire.Unit();
        });
        host.Command("retry_turn", async call =>
        {
            var r = Writable(call);
            string id = call.Args.Required("turn_id");
            if (r.History.Running || (string?)r.History.Retry?["turn_id"] != id)
                throw Unavailable("This turn can no longer be retried.");
            ValidateTarget(r, false);
            ValidateSelection(r);
            var process = Live(r);
            string? space = call.Peer.SpaceId ?? (string?)r.Extras["turn_space"];
            if (r.BoundSpace != space || !Allowed(r, space))
                throw new ProtocolException("out_of_scope", "Retry from the space where the turn started.");
            if (r.Delivery != null || r.PendingRewind != null) throw Busy();
            process.RequireInputAllowed();
            Put(r.Extras, "turn_space", space);
            r.Turn = true;
            try { await process.SendAsync(new(SessionVerb.RetryTurn, new() { ["turn_id"] = id }), call.Cancel); }
            catch
            {
                if (r.Process == process) r.Turn = r.History.Running;
                throw;
            }
            Signal(r);
            return Wire.Unit();
        });
        host.Command("move_to_background", async call =>
        {
            await MoveToBackground(Writable(call), call.Args.Required("item_id"), call.Cancel);
            return Wire.Unit();
        });
        host.Command("stop_background_task", async call =>
        {
            var r = Writable(call);
            string? task = (string?)call.Args["task_id"];
            string? stop = (string?)Caps(r.Provider)["background"]?["stop"];
            if (stop is null or "none" || task == null && stop != "each_and_all")
                throw Unavailable("This provider cannot stop the requested background work.");
            await Live(r).SendAsync(new(SessionVerb.StopBackgroundTask, new() { ["task_id"] = task }), call.Cancel);
            foreach (var item in Rows(r.TaskList))
            {
                string id = item.Required("id");
                if (task == null || id == task) r.TaskStops.TryAdd(id, Wire.Now);
            }
            Signal(r);
            return Wire.Unit();
        });
        host.Command("ask_side_question", AskSideQuestion);
        host.Command("compact_context", call => ProviderOperation(call, SessionVerb.Compact));
        host.Command("set_goal", call => ProviderOperation(call, SessionVerb.SetGoal));
        host.Command("clear_goal", call => ProviderOperation(call, SessionVerb.ClearGoal));
    }

    private async Task<JsonObject> ProviderOperation(HostCall call, SessionVerb verb)
    {
        var r = Writable(call);
        var caps = Caps(r.Provider);
        var goal = caps["goals"];
        bool compact = verb == SessionVerb.Compact;
        if (compact && !Flag(caps["manual_compaction"])) throw Unavailable("This provider cannot compact context on request.");
        if (!compact && goal == null) throw Unavailable("This provider has no goal.");
        bool turn = compact || !Flag(goal?["live"]);
        if (turn && (r.Turn || r.History.Running || r.Delivery != null)) throw Busy();
        if (r.PendingRewind != null || r.Applying != null || r.DispatchBlocked) throw Busy();
        ValidateTarget(r, false);
        ValidateSelection(r);
        var fields = new JsonObject();
        if (verb == SessionVerb.SetGoal)
        {
            fields["objective"] = call.Args["objective"]?.DeepClone();
            fields["status"] = call.Args["status"]?.DeepClone();
            if (fields["objective"] == null && fields["status"] == null)
                throw new ProtocolException("decode_error", "Set an objective or a goal status.");
        }
        string? space = call.Peer.SpaceId ?? (string?)r.Extras["turn_space"];
        if (!Allowed(r, space)) throw new ProtocolException("out_of_scope", "This operation is unavailable in this space.");
        bool usesModel = compact || fields["objective"] != null || (string?)fields["status"] == "active";
        r.DispatchBlocked = true;
        try
        {
            if (r.Process != null && (r.BoundSpace != space || usesModel && r.Process.ConfigurationChanged ||
                r.Binding?.ProfileId != (string?)r.Meta["profile_id"] || r.Binding?.Provider != r.Provider ||
                r.Binding?.Cwd != r.State.Cwd))
            {
                if (RestartBlocked(r)) throw Busy();
                await StopAsync(r.State, call.Cancel);
                ValidateTarget(r, false);
                ValidateSelection(r);
            }
            Put(r.Extras, "turn_space", space);
            await EnsureStarted(r);
            if (!Alive(r)) throw Busy();
            ValidateTarget(r, false);
            ValidateSelection(r);
            var process = Live(r);
            if (r.BoundSpace != space || !Allowed(r, space) || r.Binding?.Provider != r.Provider ||
                r.Binding?.ProfileId != (string?)r.Meta["profile_id"] || r.Binding?.Cwd != r.State.Cwd)
                throw Unavailable("The selected provider or workspace changed while the operation was starting.");
            if (usesModel) process.RequireInputAllowed();
            await process.SendAsync(new(verb, fields), call.Cancel);
            return Wire.Unit();
        }
        finally
        {
            r.DispatchBlocked = false;
            Signal(r);
            Wake(r);
        }
    }

    private Task MoveToBackground(Resident r, string id, CancellationToken cancel)
    {
        if (!Flag(Caps(r.Provider)["background"]?["move_running"]))
            throw Unavailable("This provider cannot move a running call to the background.");
        return Live(r).SendAsync(new(SessionVerb.MoveToBackground, new() { ["item_id"] = id }), cancel);
    }

    private void BackgroundAwaited(Resident r, string? id = null)
    {
        if (r.Process == null || !Flag(host.Settings["background_commands_on_steer"]) ||
            !Flag(Caps(r.Provider)["background"]?["move_running"])) return;
        foreach (var item in r.History.Entries.Where(e => e.Turn == r.History.Turns.Count - 1 && !e.Background &&
            e.Kind == "command_execution" && (string?)e.Content["status"] == "in_progress" && (id == null || e.Id == id)).ToArray())
            Track(r, MoveToBackground(r, item.Id, host.Stopping));
    }

    private async Task<JsonObject> InterruptAsync(Resident r, bool handBack)
    {
        if (!r.HasWork && r.TaskCount == 0)
            throw new ProtocolException("no_running_turn", "There is no running turn to interrupt.");
        if (Rows(r.Meta["pull_requests"]).Any(link => link["watch"] != null)) r.Meta["pull_request_watches_paused"] = true;
        DiscardWakes(r.State, null);
        host.Tools?.CancelOperations(r.Id);
        if (!r.Turn && !r.History.Running && r.Delivery == null && (r.Launch != null || r.Applying != null || r.Preparing))
        {
            var returned = new JsonArray();
            if (handBack)
            {
                foreach (var item in Rows(r.Queue).Where(q => (string?)q["origin"] == "human" && q["due"] == null && q["watch_key"] == null).ToArray())
                {
                    r.Queue.Remove(item);
                    returned.Add(new JsonObject { ["text"] = item["text"]?.DeepClone(), ["attachments"] = item["attachments"]?.DeepClone() ?? new JsonArray() });
                }
            }
            await StopAsync(r.State, host.Stopping);
            Signal(r);
            return returned.Count == 0 ? Wire.Unit() : Wire.Tag("unsent", returned);
        }
        var process = Live(r);
        r.StoppingSince ??= Wire.Now;
        try { await process.SendAsync(new(SessionVerb.Interrupt, new()), host.Stopping); }
        catch
        {
            if (r.Process == process) r.StoppingSince = null;
            throw;
        }
        Signal(r);
        return Wire.Unit();
    }

    private async Task<JsonObject> Respond(Resident r, HostCall call, bool approval)
    {
        string id = call.Args.Required("request_id");
        var fields = new JsonObject { ["request_id"] = id };
        var request = approval ? r.History.PendingApprovals.FirstOrDefault(q => (string?)q["id"] == id) : r.History.PendingInput;
        if (approval)
        {
            if (request == null || r.Resolving.Contains(id))
                throw new ProtocolException("unknown_approval", "This approval is no longer pending.");
            var decision = call.Args["decision"];
            if (decision is JsonObject option && option["option"] is { } choice)
            {
                if (Choice(request["options"], choice.GetValue<string>()) == null)
                    throw new ProtocolException("unknown_approval_option", "This approval does not offer that choice.");
            }
            else if (decision is JsonObject feedback && feedback["feedback"] != null)
                _ = feedback.Required("feedback");
            else if (decision is not JsonValue || (string?)decision != "cancel")
                throw new ProtocolException("decode_error", "Invalid approval decision.");
            fields["decision"] = decision.DeepClone();
        }
        else
        {
            if ((string?)request?["request_id"] != id || r.Resolving.Contains(id))
                throw new ProtocolException("unknown_user_input", "This question is no longer pending.");
            fields["answers"] = (call.Args["answers"] as JsonObject)?.DeepClone()
                ?? throw new ProtocolException("decode_error", "Missing answers.");
        }
        var process = Live(r);
        r.Resolving.Add(id);
        if (Author(call.Peer) is { } author) r.DecisionAuthors[id] = author;
        try
        {
            var verb = approval ? SessionVerb.RespondApproval : SessionVerb.RespondUserInput;
            await process.SendAsync(new(verb, fields), call.Cancel);
        }
        catch
        {
            if (process == r.Process)
            {
                r.Resolving.Remove(id);
                r.DecisionAuthors.Remove(id);
            }
            throw;
        }
        Signal(r);
        return Wire.Unit();
    }
}
