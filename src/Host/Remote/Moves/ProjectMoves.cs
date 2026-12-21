using System.Text.Json.Nodes;
using Tcode.Remote;

namespace Tcode.Host;

public sealed partial class RemoteModule
{
    private sealed class Transfer(JsonObject journal, CancellationTokenSource stop) : IDisposable
    {
        internal readonly JsonObject Journal = journal;
        internal string Id => Journal.Required("move_id");
        internal string Project => Journal.Required("project_id");
        internal string Target => Journal.Required("machine");
        internal string[] Threads => RemoteProtocol.Strings(Journal["thread_ids"]);
        internal string Stage => Journal["stage"]!["type"]!.GetValue<string>();
        internal readonly CancellationTokenSource Stop = stop;
        internal readonly SemaphoreSlim Resume = new(0, 1);
        internal Task Driver = Task.CompletedTask;
        internal readonly JsonObject Status = new()
        {
            ["move_id"] = journal.Required("move_id"), ["project_id"] = journal.Required("project_id"),
            ["machine"] = journal.Required("machine"), ["phase"] = "preparing", ["done"] = 0L, ["total"] = 0L
        };

        internal void Wake()
        {
            if (Resume.CurrentCount == 0) Resume.Release();
        }

        public void Dispose() { Stop.Dispose(); Resume.Dispose(); }
    }

    private readonly Dictionary<string, Transfer> moving = [];
    private readonly Dictionary<string, Task> cleanup = [];
    private readonly JsonArray ended = [];
    private string? brokenJournal;

    private void RegisterMoves()
    {
        host.Query("project_move_preview", PreviewAsync);
        host.Query("moved_thread", call =>
        {
            var id = call.Args.Required("thread_id");
            return Wire.Tag("moved_thread", host.Sessions.ContainsKey(id) ? null : host.Extras["moved_threads"]?[id]);
        });
        host.Topic("project_moves", _ => Status());
        host.Command("move_project", StartTransferAsync);
        host.Command("resume_project_move", call =>
        {
            var transfer = Find(call);
            if ((string?)transfer.Status["phase"] == "paused") transfer.Wake();
            return Wire.Unit();
        });
        host.Command("cancel_project_move", CancelTransferAsync);
        host.Authorizing += ProtectTransfers;
        host.Started += RecoverTransfers;
        native.GroupChanged += WakeTransfers;
    }

    private Transfer Find(HostCall call)
    {
        if (!moving.TryGetValue(call.Args.Required("project_id"), out var transfer))
            throw new ProtocolException("no_project_move", "This project is not moving.");
        if ((string?)transfer.Status["phase"] == "cancelling")
            throw new ProtocolException("move_cancelling", "The move is being cancelled.");
        return transfer;
    }

    private void ProtectTransfers(HostCall call, string kind)
    {
        if (kind != "command" || call.Type is "move_project" or "resume_project_move" or "cancel_project_move"
            or "mark_session_read" or "mark_session_unread" or "load_branches" or "set_terminal_height"
            or "toggle_terminal_panel" or "close_terminal_panel") return;
        var thread = (string?)call.Args["session_id"];
        var project = (string?)call.Args["project_id"];
        if (MovingProject(project) || thread != null && (MovingThread(thread) || arrivingThreads.Contains(thread)))
            throw new ProtocolException("project_moving", "Wait for the project move to finish or cancel it.");
        if (thread != null && !host.Sessions.ContainsKey(thread) && (string?)host.Extras["moved_threads"]?[thread] is string machine)
            throw new ProtocolException("thread_moved", $"Thread {thread} moved to machine {machine} of the group.");
    }

    private JsonObject Status() => Wire.Tag("project_moves_replaced", new JsonObject
    {
        ["moving"] = new JsonArray(moving.Values.Select(m => m.Status.DeepClone()).ToArray()),
        ["ended"] = ended.DeepClone()
    });

    private void PublishMoves() => host.Invalidate("project_moves");

    private void Progress(Transfer transfer, string phase, long? done = null, long? total = null)
    {
        var status = transfer.Status;
        status["phase"] = phase;
        if (done.HasValue) status["done"] = done.Value;
        if (total.HasValue) status["total"] = total.Value;
        if (phase != "paused") status.Remove("paused");
        status["commit_unknown"] = transfer.Stage == "commit_sent";
        PublishMoves();
    }

    private void ProtectJournal()
    {
        if (brokenJournal != null) throw new ProtocolException("move_records_unreadable", brokenJournal);
    }

    private void RecoverTransfers()
    {
        if (host.Extras["project_moves"] == null) return;
        try
        {
            foreach (var (id, entry) in Journals.ToArray())
            {
                var item = entry!.AsObject();
                if (item.Required("move_id") != MoveArchives.Safe(id) || item["thread_ids"] is not JsonArray
                    || item["stage"] is not JsonObject stage || stage.Required("type") is not ("committed" or "commit_sent" or "sending" or "aborting")
                    || !RemoteProtocol.ValidId(item.Required("machine")))
                    throw new InvalidDataException("Unreadable project transfer journal.");
                if (stage.String("type") == "aborting") RetryDiscard(item);
                else LaunchTransfer(item);
            }
        }
        catch (Exception error) when (error is InvalidDataException or InvalidOperationException or ProtocolException or ArgumentException)
        {
            brokenJournal = error.Message;
            host.Notify("error", Wire.Tag("external", error.Message));
        }
    }

    private void WakeTransfers()
    {
        foreach (var transfer in moving.Values)
            if ((string?)transfer.Status["paused"]?["type"] is "no_group" or "unreachable" or "refused") transfer.Wake();
    }

    private SessionState[] ThreadsFor(string project)
    {
        var ids = host.Sessions.Values.Where(s => s.ProjectId == project).Select(s => s.Id).ToHashSet(StringComparer.Ordinal);
        var children = host.Sessions.Values.Where(s => s.Meta["parent_session_id"] != null)
            .ToLookup(s => s.Meta.Required("parent_session_id"));
        var queue = new Queue<string>(ids);
        while (queue.TryDequeue(out var id))
            foreach (var child in children[id]) if (ids.Add(child.Id)) queue.Enqueue(child.Id);
        return ids.Select(host.Session).ToArray();
    }

    private JsonObject Project(string id)
    {
        if (!HasMachineLink) throw new ProtocolException("no_group", "Join a machine group to move a project.");
        return host.Projects.GetValueOrDefault(id) ?? throw new ProtocolException("unknown_project", "The project is unavailable.");
    }

    private JsonArray Blockers(JsonObject project, SessionState[] threads)
    {
        var issues = new JsonArray();
        if ((bool?)project["quick_chat"] == true) issues.Add(Wire.Tag("quick_chat"));
        int running = 0, pending = 0, queuedMessages = 0;
        foreach (var thread in threads)
        {
            var status = thread.Status;
            var activity = status["activity"];
            if ((bool?)activity?["working"] == true || (bool?)activity?["turn_running"] == true ||
                (bool?)activity?["settle_blocked"] == true || status["delivery_in_flight"] != null ||
                (bool?)status["preparing_turn"] == true || (int?)status["background_task_count"] > 0) running++;
            var requests = (status["pending_approvals"] as JsonArray)?.Count ?? 0;
            pending += requests == 0 && (bool?)activity?["waiting_for_approval"] == true ? 1 : requests;
            if (status["pending_user_input"] != null || (bool?)activity?["waiting_for_input"] == true) pending++;
            if (status["queued_messages"] is JsonArray { Count: > 0 } || thread.Extras["queue"] is JsonArray { Count: > 0 })
                queuedMessages++;
        }
        var terminals = host.Tools?.OpenTerminalCount(project.Required("id"), threads.Select(s => s.Id).ToHashSet()) ?? 0;
        if (running > 0) issues.Add(Wire.Tag("threads_running", running));
        if (pending > 0) issues.Add(Wire.Tag("pending_approvals", pending));
        if (queuedMessages > 0) issues.Add(Wire.Tag("queued_messages", queuedMessages));
        if (terminals > 0) issues.Add(Wire.Tag("terminals_open", terminals));
        return issues;
    }

    private static void RequireReady(JsonArray blockers, SessionState[] threads)
    {
        if (blockers.Count > 0) throw new ProtocolException("move_blocked", blockers.ToJsonString());
        if (threads.Any(t => t.Records.Any(r => r["missing_blobs"] is JsonArray)))
            throw new ProtocolException("move_failed", "Restore the missing history images before moving this project.");
    }

    private async Task<MoveInspection> InspectAsync(JsonObject project, SessionState[] threads, CancellationToken cancel)
    {
        var root = project.Required("root");
        var headers = threads.Select(s => s.Meta.DeepClone().AsObject()).ToArray();
        try { return await Task.Run(() => MoveGit.InspectAsync(root, headers, cancel), cancel); }
        catch (Exception error) when (error is ProtocolException or IOException or UnauthorizedAccessException or InvalidDataException)
        { throw new ProtocolException("move_preview_failed", error.Message); }
    }

    private async Task<(string Suggested, bool Relayed)> PreflightAsync(string machine, string name, string? root,
        SessionState[] threads, CancellationToken cancel)
    {
        var request = new JsonObject
        {
            ["project_name"] = name, ["thread_ids"] = RemoteProtocol.Array(threads.Select(s => MoveArchives.Safe(s.Id)))
        };
        if (root != null) request["root"] = root;
        using var timeout = RemoteProtocol.Timeout(cancel, 15);
        try
        {
            var (reply, path) = await native.SendAsync(machine, Wire.Tag("move_preflight", request), timeout.Token);
            if ((string?)reply["type"] != "move_preflight" || reply["content"] is not JsonObject answer)
                throw new ProtocolException("unexpected_reply", "The destination returned an invalid transfer preview.");
            return (answer.Required("default_root"), !path.Direct && path.Relay != null);
        }
        catch (OperationCanceledException) when (!cancel.IsCancellationRequested)
        { throw new ProtocolException("machine_unreachable", "The target machine did not respond."); }
    }

    private async Task<JsonObject> PreviewAsync(HostCall call)
    {
        var id = call.Args.Required("project_id");
        var project = Project(id);
        var threads = ThreadsFor(id);
        var blockers = Blockers(project, threads);
        var code = await InspectAsync(project, threads, call.Cancel);
        foreach (var issue in code.Blockers) blockers.Add(issue!.DeepClone());
        string suggestion = "";
        bool relay = false;
        try
        {
            (suggestion, relay) = await PreflightAsync(call.Args.Required("machine"), project.Required("name"), null, threads, call.Cancel);
        }
        catch (ProtocolException error) when (error.Code is "not_member" or "machine_unreachable" or "machine_refuses" or "protocol_mismatch")
        {
            blockers.Add(Wire.Tag(error.Code switch
            {
                "machine_refuses" => "target_refuses", "protocol_mismatch" => "target_version", _ => "target_unreachable"
            }));
        }
        var archived = threads.Count(s => s.Meta["archived_at"] != null);
        return Wire.Tag("project_move_preview", new JsonObject
        {
            ["default_root"] = suggestion, ["git"] = code.Git, ["branches"] = code.Branches, ["bytes"] = code.Bytes,
            ["dirty_checkouts"] = code.Dirty, ["threads"] = threads.Length - archived, ["archived_threads"] = archived,
            ["ignored_files"] = RemoteProtocol.Array(code.Ignored), ["blockers"] = blockers, ["relayed"] = relay
        });
    }

    private async Task<JsonObject> StartTransferAsync(HostCall call)
    {
        ProtectJournal();
        var id = call.Args.Required("project_id");
        var machine = call.Args.Required("machine");
        var root = call.Args.Required("root");
        var project = Project(id);
        var name = project.Required("name");
        var projectRoot = project.Required("root");
        if (MovingProject(id)) throw new ProtocolException("move_in_progress", "This project is already moving.");
        var threads = ThreadsFor(id);
        RequireReady(Blockers(project, threads), threads);
        var inspection = await InspectAsync(project, threads, call.Cancel);
        RequireReady(inspection.Blockers, threads);
        await PreflightAsync(machine, name, root, threads, call.Cancel);
        if (MovingProject(id)) throw new ProtocolException("move_in_progress", "This project is already moving.");
        if (Project(id) != project || project.String("root") != projectRoot || !ThreadsFor(id).SequenceEqual(threads))
            throw new ProtocolException("move_failed", "The project changed during preflight. Preview the transfer again.");
        RequireReady(Blockers(project, threads), threads);
        var moveId = Guid.NewGuid().ToString();
        var record = new JsonObject
        {
            ["move_id"] = moveId, ["project_id"] = id, ["machine"] = machine, ["root"] = root,
            ["include_ignored"] = (bool?)call.Args["include_ignored"] == true, ["project_name"] = name,
            ["project_root"] = projectRoot, ["thread_ids"] = RemoteProtocol.Array(threads.Select(s => s.Id)),
            ["stage"] = Wire.Tag("sending")
        };
        Journals.Add(moveId, record);
        LaunchTransfer(record);
        host.Changed();
        await host.FlushAsync(call.Cancel);
        return Wire.Unit();
    }

    private void LaunchTransfer(JsonObject record)
    {
        var stop = CancellationTokenSource.CreateLinkedTokenSource(stopping.Token, host.Stopping);
        var transfer = new Transfer(record, stop);
        moving.Add(transfer.Project, transfer);
        Progress(transfer, transfer.Stage == "sending" ? "preparing" : "committing");
        transfer.Driver = DriveAsync(transfer);
    }

    private void End(Transfer transfer, JsonObject outcome)
    {
        var summary = new JsonObject { ["outcome"] = outcome };
        foreach (var field in new[] { "move_id", "project_id", "machine", "project_name", "thread_ids" })
            summary[field] = transfer.Journal[field]!.DeepClone();
        ended.Add(summary);
        moving.Remove(transfer.Project);
        transfer.Dispose();
        host.SessionsDriver?.RefreshPolicy();
        PublishMoves();
    }
}
