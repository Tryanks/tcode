using System.Text.Json.Nodes;

namespace Tcode.Host;

public sealed partial class SessionModule
{
    private JsonObject? RewindStatus(Resident r)
    {
        if (r.Mirror) return null;
        var result = r.History.RewindUnavailable == null ? Caps(r.Provider)["rewind"]?.DeepClone() as JsonObject : null;
        if (result == null)
        {
            if (!r.History.Turns.Any(LeftSession)) return null;
            result = new JsonObject
            {
                ["modes"] = new JsonArray(), ["first_turn_conversation"] = false, ["steer_targets"] = false,
                ["later_history"] = "truncated", ["preview"] = "none", ["restores_command_edits"] = false
            };
        }
        if (r.PendingRewind is { } pending)
        {
            result["blocked"] = "in_progress";
            result["pending"] = new JsonObject
            {
                ["checkpoint_id"] = pending["checkpoint_id"]?.DeepClone(), ["mode"] = pending["mode"]?.DeepClone(),
                ["undo"] = pending["undo_token"] != null
            };
        }
        else if (r.Delivery != null) result["blocked"] = "delivering";
        return result;
    }

    private JsonObject RewindRequest(Resident r, HostCall call)
    {
        var status = RewindStatus(r) ?? throw CannotRewind();
        if (status["blocked"] != null) throw CannotRewind();
        var args = call.Args;
        if (call.Type == "undo_rewind")
        {
            var checkpoint = args.Required("checkpoint_id");
            var last = r.History.Entries.LastOrDefault(e => e.Kind is "rewind_completed" or "relay_undone");
            if (last?.UndoToken == null || (string?)last.Content["checkpoint_id"] != checkpoint) throw CannotRewind();
            return new JsonObject { ["checkpoint_id"] = checkpoint, ["mode"] = last.Content.Required("mode"), ["undo_token"] = last.UndoToken };
        }
        var number = RequiredInt(args, "turn");
        if (number < 0 || number >= r.History.Turns.Count) throw CannotRewind();
        var selected = r.History.Turns[(int)number];
        string? steer = (string?)args["steer"];
        var mode = args.Required("mode");
        var checkpointId = steer == null ? selected.Checkpoint : selected.SteerCheckpoints.GetValueOrDefault(steer);
        var relay = r.History.Turns.Skip((int)number + (steer != null ? 1 : 0)).FirstOrDefault(LeftSession)?.Relay;
        var request = new JsonObject { ["mode"] = mode, ["turn"] = number };
        if (args["last_seen_checkpoint"] != null)
        {
            var seen = args.Required("last_seen_checkpoint");
            if (seen != r.History.LastPromptCheckpoint) throw CannotRewind();
            if (relay == null) request["last_seen_checkpoint"] = seen;
        }
        if (relay != null)
        {
            if (steer != null || mode != "conversation" || relay["left"] is not JsonObject left) throw CannotRewind();
            if (relay == selected.Relay)
            {
                checkpointId = left.Required("id");
                request["undo_relay"] = true;
            }
            else if (!Has(Caps(relay.Required("from_provider"))["rewind"]?["modes"], mode)) throw CannotRewind();
            request["return"] = relay.DeepClone();
        }
        else if (!Has(status["modes"], mode) || steer != null && (!Flag(status["steer_targets"]) || mode != "conversation") ||
            number == 0 && steer == null && !Flag(status["first_turn_conversation"]) && mode != "files")
            throw CannotRewind();
        if (checkpointId == null || args["checkpoint_id"] != null && args.Required("checkpoint_id") != checkpointId)
            throw CannotRewind();
        request["checkpoint_id"] = checkpointId;
        request["peer_id"] = call.Peer.Id;
        Put(request, "client_id", args["client_id"]);
        Put(request, "steer", steer);
        return request;
    }

    private static JsonObject Failure(string reason, string? detail = null)
    {
        var result = new JsonObject { ["reason"] = reason };
        Put(result, "detail", detail);
        return result;
    }

    private JsonObject RewindCommand(Resident r, JsonObject request)
    {
        var fields = new JsonObject { ["checkpoint_id"] = request.Required("checkpoint_id") };
        if (request["undo_token"] is { } undo) fields["undo_token"] = undo.DeepClone();
        else
        {
            fields["mode"] = request.Required("mode");
            Put(fields, "last_seen_checkpoint", request["last_seen_checkpoint"]);
            if (Flag(Caps(r.Provider)["relayed_history"]))
                fields["checkpoints"] = Strings(r.History.Turns.Skip((int)RequiredInt(request, "turn"))
                    .Select(turn => turn.Checkpoint).OfType<string>());
        }
        return fields;
    }

    private async Task<JsonObject> PreviewRewind(HostCall call)
    {
        var r = Writable(call);
        var request = RewindRequest(r, call);
        var key = (request.Required("checkpoint_id"), request.Required("mode"));
        if (request["return"] != null || (string?)Caps(r.Provider)["rewind"]?["preview"] is null or "none")
            return Wire.Tag("rewind_preview", Wire.Tag("refused", Failure("unsupported")));
        if (!r.Previews.TryGetValue(key, out var preview))
        {
            preview = new(TaskCreationOptions.RunContinuationsAsynchronously);
            r.Previews[key] = preview;
            try
            {
                await SendRewind(r, request, SessionVerb.PreviewRewind);
            }
            catch (Exception error)
            {
                r.Previews.Remove(key);
                preview.TrySetResult(Wire.Tag("refused", Failure("process_gone", error.Message)));
            }
        }
        return Wire.Tag("rewind_preview", await preview.Task.WaitAsync(call.Cancel));
    }

    private JsonObject StartRewind(HostCall call)
    {
        var r = Writable(call);
        var request = RewindRequest(r, call);
        r.PendingRewind = request;
        if (request["undo_token"] == null && r.Queue.Count > 0 && !r.Held)
        {
            request["held_queue"] = true;
            r.Held = true;
        }
        Signal(r);
        ResumeRewind(r);
        return Wire.Unit();
    }

    private void ResumeRewind(Resident r)
    {
        if (r.PendingRewind is not { } request || Flag(request["sent"])) return;
        request["sent"] = true;
        Track(r, DispatchRewind(r, request));
    }

    private async Task DispatchRewind(Resident r, JsonObject request)
    {
        try
        {
            if (request["return"] is JsonObject relay)
            {
                r.SwitchingForRewind = true;
                try { await StopAsync(r.State, host.Stopping); }
                finally { r.SwitchingForRewind = false; }
                if (!Alive(r) || r.PendingRewind != request) return;
                request["was"] = r.Meta.DeepClone();
                UsePriorBackend(r.Meta, relay);
                r.Options = null;
                SeedCommands(r.State);
                ValidateSelection(r);
                if (!Allowed(r, (string?)r.Extras["turn_space"])) throw Refused("The earlier model is not available in this space.");
                if (Flag(request["undo_relay"]))
                {
                    RewindOutcome(r, new(AgentKind.RelayUndone, new() { ["relay"] = request.Required("checkpoint_id") }));
                    return;
                }
            }
            if (Flag(Caps(r.Provider)["relayed_history"]))
            {
                if (r.Turn || r.History.Running)
                {
                    FailRewind(r, request, Failure("turn_running"));
                    return;
                }
                if ((string?)request["mode"] == "conversation")
                {
                    RewindOutcome(r, new(AgentKind.RewindCompleted, new()
                    {
                        ["checkpoint_id"] = request.Required("checkpoint_id"), ["mode"] = "conversation",
                        ["prefill"] = null, ["later_history"] = "truncated"
                    }));
                    return;
                }
            }
            var verb = request["undo_token"] == null ? SessionVerb.Rewind : SessionVerb.UndoRewind;
            await SendRewind(r, request, verb);
        }
        catch (Exception error)
        {
            if (Alive(r) && r.PendingRewind == request) FailRewind(r, request, Failure("process_gone", error.Message));
        }
    }

    private async Task SendRewind(Resident r, JsonObject request, SessionVerb verb)
    {
        var command = new SessionCommand(verb, RewindCommand(r, request));
        if (r.Process == null && r.Provider == "antigravity" && verb != SessionVerb.UndoRewind)
        {
            var reply = await Providers.AntigravityJournal.RewindAsync(host.DataDirectory, r.Id, command, host.Stopping);
            if (Alive(r)) RewindOutcome(r, reply);
            return;
        }
        await EnsureStarted(r);
        if (!Alive(r) || verb != SessionVerb.PreviewRewind && r.PendingRewind != request) return;
        await Live(r).SendAsync(command, host.Stopping);
    }

    private static void ClosePreviews(Resident r)
    {
        foreach (var preview in r.Previews.Values) preview.TrySetResult(Wire.Tag("refused", Failure("process_gone")));
        r.Previews.Clear();
    }

    private void FailRewind(Resident r, JsonObject request, JsonObject failure)
    {
        var fields = new JsonObject { ["checkpoint_id"] = request.Required("checkpoint_id"), ["failure"] = failure };
        if (request["undo_token"] == null) fields["mode"] = request.Required("mode");
        RewindOutcome(r, new(request["undo_token"] == null ? AgentKind.RewindFailed : AgentKind.RewindUndoFailed, fields));
    }

    private void RewindOutcome(Resident r, AgentEvent message)
    {
        var fields = message.Fields;
        if (message.Kind == AgentKind.RewindPreviewed)
        {
            var key = (fields.Required("checkpoint_id"), fields.Required("mode"));
            if (r.Previews.Remove(key, out var preview))
                preview.TrySetResult(fields["result"]!.AsObject());
            return;
        }
        var request = r.PendingRewind;
        if (request == null || request.Required("checkpoint_id") != (string?)(fields["checkpoint_id"] ?? fields["relay"])) return;
        r.PendingRewind = null;
        if (request["was"] is JsonObject original)
        {
            if (message.Kind == AgentKind.RewindCompleted) fields.Remove("undo_token");
            else if (message.Kind != AgentKind.RelayUndone)
            {
                if (r.Process != null) Track(r, StopAsync(r.State, host.Stopping));
                foreach (var field in new[] { "provider", "model", "acp_agent_id", "profile_id", "option_selections", "resume_cursor",
                    "pending_fork", "session_transfer_from", "pending_relay" }) Put(r.Meta, field, original[field]);
                r.Options = null;
                SeedCommands(r.State);
            }
        }
        string? text = null;
        JsonArray? paths = null;
        if (message.Kind == AgentKind.RelayUndone || message.Kind == AgentKind.RewindCompleted && (string?)fields["mode"] != "files")
        {
            var steer = (string?)request["steer"];
            var entry = r.History.Entries.FirstOrDefault(e => e.Turn == Int(request["turn"]) && (steer == null || e.Id == steer) &&
                e.Kind is "user_message" or "steer_requested");
            text = (string?)(fields["prefill"] ?? entry?.Content["text"]);
            paths = fields["prefill_attachments"] as JsonArray;
            if (paths == null || paths.Count == 0) paths = entry?.Content["attachments"] as JsonArray;
            if (message.Kind == AgentKind.RewindCompleted)
            {
                fields["prefill"] = text;
                Put(fields, "prefill_attachments", paths);
                if (Flag(Caps(r.Provider)["relayed_history"]))
                {
                    if (r.Process != null) Track(r, StopAsync(r.State, host.Stopping));
                    r.Meta["resume_cursor"] = null;
                    r.Meta.Remove("pending_fork");
                    r.Meta["handoff_due"] = true;
                }
            }
        }
        if (message.Kind == AgentKind.RewindFailed && Flag(request["held_queue"])) r.Held = false;
        r.Meta["updated_at"] = Seconds;
        host.Append(r.State, message);
        ProjectPlan(r);
        host.Invalidate("session_plan", r.Id);
        if (text != null && (string?)request["client_id"] is { } client)
            host.Publish("session_status", Wire.Tag("rewind_prefill", new JsonObject
            {
                ["session_id"] = r.Id, ["client_id"] = client, ["text"] = text, ["attachments"] = paths?.DeepClone() ?? new JsonArray()
            }), call => call.SessionId == r.Id && call.Peer.Id == (string?)request["peer_id"]);
        Signal(r);
        Wake(r);
    }
}
