using System.Globalization;
using System.Text.Json.Nodes;
using Fuju;
using Fuju.Fluent;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private async Task<bool> TryLocalComposerCommand(string id, MessageDraft draft, string text)
    {
        if (!text.StartsWith('/') || Elements(SessionStatus?["terminal_contexts"]).Any()) return false;
        var words = text.Split((char[]?)null, 2, StringSplitOptions.RemoveEmptyEntries);
        string tail = words.Length > 1 ? words[1].Trim() : "";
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
        if (words[0] == "/compact" && tail.Length == 0 && Flag(SessionStatus, "manual_compaction") &&
            SessionStatus?["running_turn"] is null && !Flag(SessionStatus, "stopping"))
        {
            Command("compact_context", new() { ["session_id"] = id });
            UpdateMessageText(id, draft, "");
            return true;
        }
        if (words[0] != "/goal" || SessionStatus?["goal_control"] is not { } control ||
            !Flag(control, "live") && (SessionStatus?["running_turn"] is not null || Flag(SessionStatus, "stopping"))) return false;
        var args = new JsonObject { ["session_id"] = id };
        string action = "set_goal";
        if (tail is "" or "edit")
        {
            var input = TextArea(Field(SessionStatus?["goal"], "objective")).Header(L("chat.rail_goal")).Height(96);
            if (!await Form(L("composer.goal_edit"), input) || id != SessionId) return true;
            tail = input.Text.Trim();
            if (tail.Length == 0) return true;
        }
        if (tail == "clear") action = "clear_goal";
        else if (tail is "pause" or "resume" && Flag(control, "pause"))
            args["status"] = tail == "pause" ? "paused" : "active";
        else
        {
            args["objective"] = tail;
            args["status"] = "active";
        }
        Command(action, args);
        UpdateMessageText(id, draft, "");
        return true;
    }

    internal static (long Due, string Body, string? Skipped) ParseScheduledTurn(string text, DateTimeOffset now, TimeZoneInfo zone)
    {
        var pieces = text.Trim().Split((char[]?)null, 2, StringSplitOptions.RemoveEmptyEntries);
        if (pieces.Length != 2) return default;
        string spec = pieces[0], body = pieces[1].Trim();
        if (TimeOnly.TryParseExact(spec, ["H:mm", "HH:mm"], CultureInfo.InvariantCulture, DateTimeStyles.None, out var at))
        {
            var localNow = TimeZoneInfo.ConvertTime(now, zone).DateTime;
            var wall = localNow.Date + at.ToTimeSpan();
            for (int day = 0; day <= 1; day++, wall = wall.AddDays(1))
            {
                if (zone.IsInvalidTime(wall))
                {
                    if (wall > localNow) return (0, body, spec);
                    continue;
                }
                TimeSpan[] offsets = zone.IsAmbiguousTime(wall) ? zone.GetAmbiguousTimeOffsets(wall) : [zone.GetUtcOffset(wall)];
                var due = offsets.Select(offset => new DateTimeOffset(wall, offset)).Where(time => time > now).Order().FirstOrDefault();
                if (due != default) return (due.ToUnixTimeSeconds(), body, null);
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
