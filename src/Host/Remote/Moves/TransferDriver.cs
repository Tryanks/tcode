using System.Text.Json.Nodes;
using Tcode.Remote;

namespace Tcode.Host;

public sealed partial class RemoteModule
{
    private async Task DriveAsync(Transfer move)
    {
        var cancel = move.Stop.Token;
        await Task.Yield();
        int retries = 0;
        try
        {
            while (!cancel.IsCancellationRequested)
            {
                try
                {
                    await native.ReadyAsync(cancel);
                    await host.FlushAsync(cancel);
                    if (move.Stage != "committed")
                    {
                        if (move.Stage == "commit_sent") await RecoverCommitAsync(move, cancel);
                        if (move.Stage == "sending") await SendProjectAsync(move, cancel);
                    }
                    if (move.Stage != "committed") throw new InvalidDataException("Unexpected project transfer state.");
                    await FinishTransferAsync(move, cancel);
                    return;
                }
                catch (OperationCanceledException) when (cancel.IsCancellationRequested) { return; }
                catch (Exception error)
                {
                    if (cancel.IsCancellationRequested) return;
                    var code = (error as ProtocolException)?.Code;
                    var reason = code switch
                    {
                        "machine_unreachable" => "unreachable", "machine_refuses" => "refused",
                        "no_group" => "no_group", "not_member" => "not_member",
                        "protocol_mismatch" => "version", _ => "failed"
                    };
                    move.Status["paused"] = reason == "failed" ?
                        Wire.Tag(reason, new JsonObject { ["message"] = error.Message }) : Wire.Tag(reason);
                    Progress(move, "paused");
                    var wait = reason is "unreachable" or "refused" or "no_group"
                        ? TimeSpan.FromSeconds(Math.Min(120, 5 << Math.Min(5, retries++))) : Timeout.InfiniteTimeSpan;
                    await move.Resume.WaitAsync(wait, cancel);
                    Progress(move, move.Stage == "sending" ? "preparing" : "committing");
                }
            }
        }
        catch (OperationCanceledException) when (cancel.IsCancellationRequested) { }
    }

    private async Task<JsonObject> MoveCallAsync(Transfer move, string kind, string expected,
        JsonObject args, CancellationToken cancel)
    {
        args["move_id"] = move.Id;
        var (response, _) = await native.SendAsync(move.Target, Wire.Tag(kind, args), cancel);
        if ((string?)response["type"] != expected || response["content"] is not JsonObject body)
            throw new ProtocolException("unexpected_reply", $"The destination did not confirm {kind}.");
        return body;
    }

    private async Task<JsonArray> PartsAsync(Transfer move, CancellationToken cancel)
    {
        var directory = MoveArchives.Location(host.DataDirectory, move.Id, false);
        var previous = await Task.Run(() => MoveArchives.BuiltAsync(directory, cancel), cancel);
        if (previous != null) return previous;
        var threads = move.Threads.Select(host.Session).ToArray();
        if (!host.Projects.TryGetValue(move.Project, out var project) || project.Required("root") != move.Journal.Required("project_root"))
            throw new ProtocolException("move_failed", "The source project changed before it was prepared.");
        RequireReady(Blockers(project, threads), threads);
        if (host.SessionsDriver != null)
            foreach (var session in threads) await host.SessionsDriver.StopAsync(session, cancel);
        await host.FlushAsync(cancel);
        RequireReady(Blockers(project, threads), threads);
        var snapshot = threads.Select(session => new MoveThread(session.Meta.DeepClone().AsObject(),
            session.Records.Select(r => r.DeepClone().AsObject()).ToArray())).ToArray();
        var journal = move.Journal.DeepClone().AsObject();
        return await Task.Run(() => MoveArchives.PrepareAsync(host.DataDirectory, journal, snapshot, cancel), cancel);
    }

    private async Task SendProjectAsync(Transfer move, CancellationToken cancel)
    {
        var parts = await PartsAsync(move, cancel);
        var hello = new JsonObject
        {
            ["project_name"] = move.Journal.Required("project_name"), ["root"] = move.Journal.Required("root"),
            ["git"] = parts.Any(p => (string?)p?["name"] == MoveArchives.Bundle), ["parts"] = parts.DeepClone(),
            ["thread_ids"] = move.Journal["thread_ids"]!.DeepClone()
        };
        var reply = await MoveCallAsync(move, "move_begin", "move_begun", hello, cancel);
        var offsets = reply["received"]!.AsArray().OfType<JsonArray>()
            .ToDictionary(pair => (string)pair[0]!, pair => (long)pair[1]!, StringComparer.Ordinal);
        long total = parts.Sum(p => (long)p!["size"]!);
        long done = Rows(parts).Sum(p => Math.Clamp(offsets.GetValueOrDefault(p.Required("name")), 0, (long)p["size"]!));
        Progress(move, "sending_code", done, total);
        var directory = MoveArchives.Location(host.DataDirectory, move.Id, false);
        var buffer = new byte[MoveArchives.ChunkSize];
        foreach (var part in Rows(parts))
        {
            var name = part.Required("name");
            var size = (long)part["size"]!;
            var offset = Math.Clamp(offsets.GetValueOrDefault(name), 0, size);
            var phase = name == MoveArchives.Threads ? "sending_threads" : "sending_code";
            Progress(move, phase, done);
            var path = Path.Combine(directory, name);
            WorkspaceAccess.RequireUnder(directory, path);
            await using var source = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.Read, 65536, true);
            int stalled = 0;
            while (offset < size)
            {
                source.Position = offset;
                int count = (int)Math.Min(buffer.Length, size - offset);
                await source.ReadExactlyAsync(buffer.AsMemory(0, count), cancel);
                var args = new JsonObject
                {
                    ["part"] = name, ["offset"] = offset, ["bytes"] = Convert.ToBase64String(buffer, 0, count)
                };
                var progress = await MoveCallAsync(move, "move_chunk", "move_progress", args, cancel);
                var next = (long)progress["received"]!;
                if (next < 0 || next > size || next <= offset && ++stalled > 3)
                    throw new InvalidDataException("The destination is not accepting the remaining bytes.");
                done += next - offset;
                offset = next;
                Progress(move, phase, done);
            }
        }
        cancel.ThrowIfCancellationRequested();
        move.Journal["stage"] = Wire.Tag("commit_sent");
        Progress(move, "committing", total, total);
        host.Changed();
        await host.FlushAsync(cancel);
        await CommitAsync(move, cancel);
    }

    private async Task CommitAsync(Transfer move, CancellationToken cancel)
    {
        try
        {
            var reply = await MoveCallAsync(move, "move_commit", "move_committed", new(), cancel);
            await MarkCommittedAsync(move, reply.Required("project_id"), cancel);
        }
        catch (ProtocolException error) when (error.Code is "move_not_staged" or "invalid_move_root" or "thread_exists" or "invalid_move" or "move_failed")
        {
            move.Journal["stage"] = Wire.Tag("sending");
            host.Changed();
            await host.FlushAsync(cancel);
            throw;
        }
    }

    private async Task RecoverCommitAsync(Transfer move, CancellationToken cancel)
    {
        var status = await MoveCallAsync(move, "move_status", "move_state", new(), cancel);
        switch (status.Required("type"))
        {
            case "committed":
                await MarkCommittedAsync(move, status["content"]!.AsObject().Required("project_id"), cancel);
                break;
            case "staging":
                await CommitAsync(move, cancel);
                break;
            case "unknown":
                move.Journal["stage"] = Wire.Tag("sending");
                host.Changed();
                await host.FlushAsync(cancel);
                break;
            default: throw new ProtocolException("unexpected_reply", "The destination returned an unknown project state.");
        }
    }

    private async Task MarkCommittedAsync(Transfer move, string project, CancellationToken cancel)
    {
        cancel.ThrowIfCancellationRequested();
        move.Journal["stage"] = new JsonObject { ["type"] = "committed", ["project_id"] = project };
        host.Changed();
        await host.FlushAsync(cancel);
    }

    private async Task FinishTransferAsync(Transfer move, CancellationToken cancel)
    {
        foreach (var id in move.Threads) Redirects[id] = move.Target;
        host.Changed();
        await host.FlushAsync(cancel);
        var all = move.Threads.ToHashSet(StringComparer.Ordinal);
        if (ThreadsFor(move.Project).Any(s => !all.Contains(s.Id)))
            throw new ProtocolException("move_failed", "New threads appeared after the transfer began. The source was kept.");
        foreach (var id in all)
        {
            if (!host.Sessions.TryGetValue(id, out var session)) continue;
            if (host.SessionsDriver != null) await host.SessionsDriver.StopAsync(session, cancel);
            host.Tools?.CloseSessionTerminals(session, true);
            host.Tools?.CancelOperations(session.Id);
            var paths = Rows(session.Meta["other_worktrees"]).Select(w => w.Required("path")).ToList();
            if (session.Meta["worktree"] != null) paths.Add(session.Cwd);
            if (paths.Count > 0)
            {
                var kept = (host.Extras["kept_worktrees"] ??= new JsonArray()).AsArray();
                foreach (var path in paths.Where(path => !kept.Any(k => (string?)k == path))) kept.Add(path);
            }
            host.Sessions.Remove(session.Id);
            host.SessionsDriver?.Forget(session);
            (host.Settings["last_visited"] as JsonObject)?.Remove(session.Id);
        }
        host.Projects.Remove(move.Project);
        ProjectChanged();
        await host.FlushAsync(cancel);
        try
        {
            await Task.Run(() =>
            {
                var output = MoveArchives.Location(host.DataDirectory, move.Id, false);
                if (!Directory.Exists(output)) return;
                foreach (string type in new[] { "attachments", "write-journals" })
                    foreach (var id in all)
                    {
                        string source = Path.Combine(host.DataDirectory, type, MoveArchives.Safe(id));
                        WorkspaceAccess.RequireUnder(host.DataDirectory, source);
                        if (Directory.Exists(source))
                            Directory.Move(source, Path.Combine(output, type + "-" + id));
                    }
                MoveArchives.RemoveStaging(output);
            }, cancel);
        }
        catch (Exception error) when (error is IOException or UnauthorizedAccessException or ProtocolException)
        { ReportCleanup(error); }
        Journals.Remove(move.Id);
        host.Changed();
        await host.FlushAsync(cancel);
        End(move, Wire.Tag("moved"));
    }

    private async Task<JsonObject> CancelTransferAsync(HostCall call)
    {
        var transfer = Find(call);
        var force = (bool?)call.Args["force"] == true;
        if (transfer.Stage == "committed")
            throw new ProtocolException("move_committed", "The destination has already accepted the project.");
        bool uncertain = transfer.Stage == "commit_sent";
        if (uncertain && !force)
            throw new ProtocolException("move_commit_unknown", "The destination may have committed this project. Confirm before cancelling.");
        Progress(transfer, "cancelling");
        transfer.Stop.Cancel();
        await transfer.Driver;
        var record = transfer.Journal;
        record["stage"] = Wire.Tag("aborting");
        host.Changed();
        await host.FlushAsync();
        bool aborted = await DiscardAsync(record, host.Stopping);
        if (aborted || force)
        {
            Journals.Remove(transfer.Id);
            host.Changed();
            await host.FlushAsync();
        }
        else RetryDiscard(record);
        try
        {
            await Task.Run(() =>
            {
                var folder = MoveArchives.Location(host.DataDirectory, transfer.Id, false);
                if (Directory.Exists(folder)) MoveArchives.RemoveStaging(folder);
            });
        }
        catch (Exception error) when (error is IOException or UnauthorizedAccessException)
        { ReportCleanup(error); }
        End(transfer, Wire.Tag("cancelled", new JsonObject { ["forced"] = uncertain }));
        return Wire.Unit();
    }

    private async Task<bool> DiscardAsync(JsonObject record, CancellationToken cancel)
    {
        using var timeout = RemoteProtocol.Timeout(cancel, 5);
        try
        {
            var request = Wire.Tag("move_abort", new JsonObject { ["move_id"] = record.Required("move_id") });
            var (reply, _) = await native.SendAsync(record.Required("machine"), request, timeout.Token);
            return (string?)reply["type"] == "done";
        }
        catch (ProtocolException) { return false; }
        catch (OperationCanceledException) when (!cancel.IsCancellationRequested) { return false; }
    }

    private void RetryDiscard(JsonObject record)
    {
        var id = record.Required("move_id");
        if (cleanup.ContainsKey(id)) return;
        async Task RetryAsync()
        {
            using var stop = CancellationTokenSource.CreateLinkedTokenSource(host.Stopping, stopping.Token);
            try
            {
                for (int attempt = 0; ; attempt++)
                {
                    await Task.Delay(TimeSpan.FromSeconds(Math.Min(120, 5 << Math.Min(5, attempt))), stop.Token);
                    if (!await DiscardAsync(record, stop.Token)) continue;
                    Journals.Remove(id);
                    host.Changed();
                    await host.FlushAsync(stop.Token);
                    break;
                }
            }
            finally { cleanup.Remove(id); }
        }
        cleanup[id] = ObserveAsync(RetryAsync());
    }

    private async Task StopTransfersAsync()
    {
        native.GroupChanged -= WakeTransfers;
        await Task.WhenAll(moving.Values.Select(m => m.Driver).Concat(cleanup.Values).ToArray());
        foreach (var transfer in moving.Values) transfer.Dispose();
    }
}
