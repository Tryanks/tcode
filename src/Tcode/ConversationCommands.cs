using System.Globalization;
using System.Text.Json.Nodes;

namespace Tcode;

public sealed partial class Workspace
{
    private bool IdleForCommands => SessionStatus?["running_turn"] is null && !Flag(SessionStatus, "stopping");
    private bool CompactOffered => ComposerEditable && IdleForCommands &&
        Flag(SessionStatus, "manual_compaction");
    private JsonNode? GoalControl => ComposerEditable &&
        SessionStatus?["goal_control"] is { } control && (IdleForCommands || Flag(control, "live")) ? control : null;

    // The editor can mount before the first status snapshot. Until then we
    // cannot tell a local slash command from an ordinary harness prompt.
    private Action? waitingForCapabilities;

    private void DeferComposerCommand(string host, string id, MessageDraft draft, bool steer)
    {
        if (!Online || connection is not { } current) { Error = L("mobile.offline_message"); return; }
        int version = draft.TextVersion;
        int attachments = draft.Changes.Value;
        waitingForCapabilities = () =>
        {
            if (Current(current) && Online && SessionId == id && Page == "chat" &&
                draft.TextVersion == version && draft.Changes.Value == attachments &&
                draft.Editor?.IsComposing != true && BlockingQuestion == null)
                _ = SubmitMessage(host, id, draft, steer);
        };
    }

    private void ResumeComposerCommand()
    {
        if (SessionStatus == null || waitingForCapabilities is not { } resume) return;
        waitingForCapabilities = null;
        resume();
    }

    private async Task<bool> TryLocalComposerCommand(string id, MessageDraft draft, string text)
    {
        if (!text.StartsWith('/') || Elements(SessionStatus?["terminal_contexts"]).Any()) return false;
        var words = text.Split((char[]?)null, 2, StringSplitOptions.RemoveEmptyEntries);
        string tail = words.Length > 1 ? words[1].Trim() : "";
        if (words[0] == "/btw" && SideQuestionsOffered)
        {
            AskSideQuestion(id, draft, tail);
            return true;
        }
        if (words[0] == "/later")
        {
            var now = DateTimeOffset.Now;
            var (due, body, skipped) = ParseScheduledTurn(tail, now, TimeZoneInfo.Local);
            if (due == 0)
            {
                Error = skipped == null ? L("composer.later_usage") : L("composer.later_skipped_time").Replace("%{time}", skipped);
                return true;
            }
            var files = draft.Files.ToArray();
            var message = MessageDraft.Payload(id, body, files);
            message["due"] = new JsonObject { ["after_secs"] = due - now.ToUnixTimeSeconds() };
            await DeliverMessage(id, draft, "schedule_turn", message, files);
            return true;
        }
        if (words[0] == "/model" && tail.Length == 0)
        {
            UpdateMessageText(id, draft, "");
            await ChooseConversationModel();
            return true;
        }
        if (words[0] == "/compact" && tail.Length == 0 && CompactOffered)
        {
            await DeliverMessage(id, draft, "compact_context", SessionFields(id), []);
            return true;
        }
        if (words[0] != "/goal" || GoalControl is not { } control) return false;
        var args = new JsonObject { ["session_id"] = id };
        string action = "set_goal";
        if (tail is "" or "edit")
        {
            if (SessionStatus?["goal"] is { } goal) EditGoal(id, Field(goal, "objective"));
            else Error = L("composer.goal_usage");
            return true;
        }
        if (tail == "clear") action = "clear_goal";
        else if (tail is "pause" or "resume" && Flag(control, "pause"))
            args["status"] = tail == "pause" ? "paused" : "active";
        else
        {
            args["objective"] = tail;
            args["status"] = "active";
        }
        await DeliverMessage(id, draft, action, args, []);
        return true;
    }

    internal static (long Due, string Body, string? Skipped) ParseScheduledTurn(string text, DateTimeOffset now, TimeZoneInfo zone)
    {
        var pieces = text.Trim().Split((char[]?)null, 2, StringSplitOptions.RemoveEmptyEntries);
        if (pieces.Length != 2) return default;
        string spec = pieces[0], body = pieces[1].Trim();
        if (spec.Contains('\0')) return default;
        if (TimeOnly.TryParseExact(spec, ["H:mm", "HH:mm"], CultureInfo.InvariantCulture, DateTimeStyles.None, out var at))
        {
            var localNow = TimeZoneInfo.ConvertTime(now, zone).DateTime;
            var wall = localNow.Date + at.ToTimeSpan();
            for (int day = 0; day <= 1; day++)
            {
                if (day == 1)
                {
                    if (wall.Date == DateTime.MaxValue.Date) break;
                    wall = wall.AddDays(1);
                }
                if (zone.IsInvalidTime(wall))
                {
                    if (wall > localNow) return (0, body, spec);
                    continue;
                }
                TimeSpan[] offsets = zone.IsAmbiguousTime(wall) ? zone.GetAmbiguousTimeOffsets(wall) : [zone.GetUtcOffset(wall)];
                foreach (var offset in offsets.OrderDescending())
                {
                    long ticks = wall.Ticks - offset.Ticks;
                    if (ticks > now.UtcTicks && ticks <= DateTime.MaxValue.Ticks)
                        return (new DateTimeOffset(ticks, TimeSpan.Zero).ToUnixTimeSeconds(), body, null);
                }
            }
            return default;
        }
        int unit = spec.EndsWith("min", StringComparison.Ordinal) ? 60 : spec.EndsWith('h') ? 3600 : spec.EndsWith('s') ? 1 : 0;
        if (unit == 0) return default;
        var digits = spec.AsSpan(0, spec.Length - (unit == 60 ? 3 : 1));
        if (!long.TryParse(digits, NumberStyles.None, CultureInfo.InvariantCulture, out long count) || count <= 0) return default;
        long nowSeconds = now.ToUnixTimeSeconds();
        if (count > (DateTimeOffset.MaxValue.ToUnixTimeSeconds() - nowSeconds) / unit) return default;
        return (nowSeconds + count * unit, body, null);
    }
}
