using System.Text.Json.Nodes;
using Fuju;
using static Fuju.UI;
using static Fuju.Fluent.FluentUI;

namespace Tcode;

internal sealed record Recovery(string? Turn, long? At, ulong? Queued)
{
    internal JsonObject Schedule(string session)
    {
        var args = MessageDraft.Payload(session, "Continue from where you left off.", []);
        args["due"] = new JsonObject { ["at_unix_secs"] = At };
        return args;
    }
}

internal sealed partial class ConversationLog
{
    internal Recovery? RecoveryFor(ConversationEntry entry, JsonNode? status)
    {
        if (status == null || entry.Kind is not ("error" or "provider_start_failed" or "session_closed") ||
            !entries.Any(row => row.Key == entry.Key && ReferenceEquals(row.Data, entry.Data))) return null;
        var retry = status["turn_retry"];
        bool idle = status["running_turn"] == null && !timeline.Running;
        if (idle && Get(retry, "turn_id") is { Length: > 0 } id && timeline.Turns[entry.Turn].ProviderId == id &&
            entries.LastOrDefault(row => row.Kind is "error" or "provider_start_failed" or "session_closed")?.Key == entry.Key)
            return new(id, UnixSeconds(retry?["retry_at"]), null);
        if (UnixSeconds(entry.Data["limit_resets_at"]) is not { } reset) return null;
        var queue = status["queued_messages"] as JsonArray;
        if (queue?.FirstOrDefault(q => UnixSeconds(q?["fire_at_unix_secs"]) == reset) is { } scheduled)
            return (bool?)scheduled["editable"] == true && ulong.TryParse(Get(scheduled, "id"), out var key)
                ? new(null, reset, key) : null;
        return idle && entry.Turn == timeline.Turns.Count - 1 && queue is not { Count: > 0 }
            ? new(null, reset, null) : null;
    }

    private static long? UnixSeconds(JsonNode? node) =>
        long.TryParse(node?.ToString(), out var t) && t is >= 0 and < 253402300800L ? t : null;
}

public sealed partial class Workspace
{
    private Node ErrorNotice(ConversationEntry entry)
    {
        string host = HostId, session = SessionId;
        string message = Field(entry.Data, entry.Kind switch
        {
            "provider_start_failed" => "error", "session_closed" => "reason", _ => "message"
        });
        if (entry.Kind == "warning")
            return ChatPanel(Row(Design.Icon("triangle-alert", 14), Text(message).Wrap().Selectable().Grow(),
                    CopyMessage(() => message, entry.Key, label: "chat.copy_error")).AlignItems(Align.Center).Gap(8).Foreground(Design.Warning));
        var busy = new Signal<Recovery?>(null);
        Recovery? Available() => ComposerEditable ? LiveTurn(host, session)?.RecoveryFor(entry, SessionStatus) : null;
        async Task Act(Recovery option, bool cancel)
        {
            if (busy.Value == option || Available() != option) return;
            busy.Value = option;
            if (option.Turn is { } id)
            {
                if (cancel) await InterruptTurn(host, session, CurrentMessageDraft()).ConfigureAwait(false);
                else await SendCommand("retry_turn", new() { ["session_id"] = session, ["turn_id"] = id }).ConfigureAwait(false);
            }
            else if (option.Queued is { } key) await ChangeQueue(host, session, key, "drop_queued").ConfigureAwait(false);
            else await SendCommand("schedule_turn", option.Schedule(session)).ConfigureAwait(false);
            window.Post(() => { if (busy.Value == option) busy.Value = null; });
        }
        Node? Actions()
        {
            _ = ConversationControlsRevision;
            if (Available() is not { } option) return null;
            var actions = Wrap().Gap(8).Enabled(() => busy.Value != option);
            if (option.Turn != null)
                actions.Add(Button(L("chat.capacity_retry.retry"), () => Act(option, false)));
            else if (option.Queued == null)
            {
                actions.Add(Button(L("chat.limit_resume.schedule"), () => Act(option, false)));
                return actions;
            }
            if (option.At is { } at)
            {
                string key = option.Turn != null ? "chat.capacity_retry.countdown" : "chat.limit_resume.resumes_in";
                actions.Add(new QueueCountdown(HereSeconds(at), L(key)));
                actions.Add(SubtleButton(L("chat.limit_resume.cancel"), () => Act(option, true)));
            }
            return actions;
        }
        return ChatPanel(Column(
            Row(Design.Icon("triangle-alert", 14), Text(L("chat.error_label")).FontSize(12).Grow(),
                CopyMessage(() => message, entry.Key, label: "chat.copy_error")).Foreground(Design.Negative).AlignItems(Align.Center).Gap(6),
            Text(message).Wrap().Selectable(), Dynamic(Actions)).Gap(6)).ContextMenu(CopyMenu(message).ToArray());
    }
}
