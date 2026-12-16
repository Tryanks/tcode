using System.Text.Json.Nodes;
using Fuju.Fluent;

namespace Tcode;

public sealed partial class Workspace
{
    private const string ThreadUndoKey = "thread-undo";
    private sealed record ThreadChange(string Id, string Harness, bool Pinned, string? Order, int? Pane);
    private sealed record ThreadUndo(string Operation, int Access, List<ThreadChange> Changes);

    private Task ChangeThread(string command, JsonNode meta)
    {
        var host = paneOwner ?? this;
        return host.conversationScope is { IsDisposed: false } scope
            ? scope.Run(() => host.ApplyThreadChange(command, meta)) : Task.CompletedTask;
    }

    private async Task ApplyThreadChange(string command, JsonNode meta)
    {
        string id = (string)meta["id"]!;
        int access = threadAccessRevision;
        int? pane = command is "delete_session" or "archive_session"
            ? PaneList.FirstOrDefault(p => p.Thread.SessionId == id)?.Id : null;
        var change = new ThreadChange(id, HarnessName(meta), meta["pinned_at"] != null, (string?)meta["pin_order"], pane);
        var fields = SessionFields(id);
        if (command == "delete_session") fields["remove_worktree"] = false;
        if (await SendCommand(command, fields) == null || !IsMounted || !Online || ViewOnly || access != threadAccessRevision) return;
        OfferThreadUndo(command, change);
    }

    private void OfferThreadUndo(string command, ThreadChange change)
    {
        var batch = runtimeCards.GetValueOrDefault(ThreadUndoKey)?.Undo;
        if (batch == null || batch.Operation != command || batch.Access != threadAccessRevision)
            batch = new(command, threadAccessRevision, []);
        batch.Changes.Add(change);
        if (command == "delete_session" && batch.Changes.Count > 8) batch.Changes.RemoveAt(0);
        ShowThreadUndo(batch);
    }

    private void ReconcileThreadUndo(JsonNode row)
    {
        if (runtimeCards.GetValueOrDefault(ThreadUndoKey)?.Undo is not { } batch ||
            (string?)row["id"] is not { } id) return;
        if (batch.Operation == "settle_session" && IsRowSettled(row) ||
            batch.Operation == "unpin_session" && row["pinned_at"] == null && !IsRowSettled(row) ||
            batch.Operation == "archive_session" && row["archived_at"] != null) return;
        if (batch.Changes.RemoveAll(change => change.Id == id) == 0) return;
        if (batch.Changes.Count == 0) RemoveCard(ThreadUndoKey);
        else ShowThreadUndo(batch);
    }

    private void ShowThreadUndo(ThreadUndo batch)
    {
        var key = batch.Operation switch
        {
            "delete_session" => "sidebar.undo_draft_deleted",
            "unpin_session" => "sidebar.undo_unpinned",
            "settle_session" => "sidebar.undo_settled",
            "archive_session" => "sidebar.undo_archived",
            _ => throw new ArgumentOutOfRangeException(nameof(batch.Operation))
        };
        int count = batch.Changes.Count;
        var names = string.Join(", ", batch.Changes.Select(item => item.Harness).Distinct());
        var message = L(count == 1 ? key + "_one" : key).Replace("%{count}", count.ToString())
            .Replace("%{harness}", names).Replace("%{harnesses}", names);
        Card(ThreadUndoKey, message, InfoBarSeverity.Informational, label: "sidebar.undo",
            action: () => RunInConversation(() => UndoThreads(batch)), undo: batch);
    }

    private async Task UndoThreads(ThreadUndo batch)
    {
        bool Active() => IsMounted && Online && !ViewOnly && threadAccessRevision == batch.Access;
        string restore = batch.Operation switch
        {
            "archive_session" => "unarchive_session",
            "delete_session" => "restore_draft",
            "settle_session" => "unsettle_session",
            "unpin_session" => "pin_session",
            _ => throw new InvalidOperationException()
        };
        foreach (var change in batch.Changes.AsEnumerable().Reverse())
        {
            if (!Active()) return;
            var fields = SessionFields(change.Id);
            if (restore == "pin_session") fields["order_key"] = change.Order;
            if (await SendCommand(restore, fields) == null || !Active()) return;
            if (restore == "unsettle_session" && change.Pinned &&
                await SendCommand("pin_session", new() { ["session_id"] = change.Id, ["order_key"] = change.Order }) == null) return;
            if (change.Pane is { } id && PaneList.FirstOrDefault(pane => pane.Id == id) is { } pane)
                SelectPaneSession(change.Id, pane);
        }
    }

    private bool UndoLastThreadAction()
    {
        var host = PaletteHosts().Where(h => h.IsMounted && h.Online && !h.ViewOnly && h.runtimeCards.ContainsKey(ThreadUndoKey))
            .MaxBy(h => h.runtimeCards[ThreadUndoKey].Order);
        if (host == null) return false;
        var card = host.runtimeCards[ThreadUndoKey];
        host.RemoveCard(ThreadUndoKey);
        card.Action?.Invoke();
        return true;
    }
}
