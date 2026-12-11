using System.Text.Json.Nodes;
using Fuju;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private readonly Dictionary<string, string> visibleEntryKeys = [];
    private Dictionary<string, ConversationEntry> activityRows = [];
    private readonly HashSet<string> openActivity = [];

    private IReadOnlyList<ConversationEntry> ConversationRows()
    {
        var source = conversationLog.Read(HostId, SessionId, Records, replica.SnapshotTurns, replica.SnapshotLength);
        var rows = new List<ConversationEntry>(source.Count);
        var groups = new Dictionary<string, ConversationEntry>();
        visibleEntryKeys.Clear();
        latestUserKey = source.LastOrDefault(e => e.Kind is "user_message" or "steer_accepted" or "steer_requested")?.Key;
        for (int i = 0; i < source.Count;)
        {
            var entry = source[i++];
            if (!IsActivity(entry))
            {
                if (entry.Kind == "assistant_message" && i < source.Count && source[i].Kind == "turn_time")
                {
                    rows.Add(entry with { ActionsInFooter = true });
                    rows.Add(source[i++] with { FooterMessage = entry });
                }
                else rows.Add(entry);
                continue;
            }
            int start = i - 1;
            while (i < source.Count && IsActivity(source[i])) i++;
            string key = "work/" + entry.Key;
            var activities = new List<ConversationEntry>(i - start);
            for (int at = start; at < i; at++)
            {
                activities.Add(source[at]);
                visibleEntryKeys[source[at].Key] = key;
            }
            if (!activityRows.TryGetValue(key, out var group) || !group.Activities!.SequenceEqual(activities))
                group = entry with { Key = key, Kind = "work_log", Activities = activities };
            rows.Add(group);
            groups.Add(key, group);
        }
        activityRows = groups;
        return rows;
    }

    private static bool IsActivity(ConversationEntry entry) => entry.Kind switch
    {
        "tool_call" => Field(entry.Data,"name") is not ("tcode_visualize/visualize" or "mcp__tcode_visualize__visualize"),
        "command_execution" or "image_read" or "reasoning" or "web_search" or "other" or "file_change" => true,
        _ => false
    };

    private Node WorkLog(ConversationEntry group)
    {
        var items = group.Activities!;
        var parts = new List<string>();
        void Count(int count, string one, string many)
        {
            if (count != 0) parts.Add(L("chat.work_log_" + (count == 1 ? one : many)).Replace("%{count}", count.ToString()));
        }
        Count(items.Count(e => e.Kind == "tool_call"), "tool_one", "tools");
        Count(items.Where(e => e.Kind == "file_change").SelectMany(e => Elements(e.Data["changes"]))
            .Select(e => Field(e, "path")).Distinct().Count(), "edit_one", "edits");
        Count(items.Count(e => e.Kind == "command_execution"), "command_one", "commands");
        Count(items.Count(e => e.Kind == "image_read"), "read_one", "reads");
        Count(items.Count(e => e.Kind == "web_search"), "search_one", "searches");
        if (parts.Count == 0) Count(items.Count, "activity_one", "activities");
        string key = HostId + "/" + SessionId + "/" + group.Key;
        var open = new Signal<bool>(openActivity.Contains(key));
        return Column(Dynamic(() => ChatAction(open.Value ? "chevron-down" : "chevron-right", string.Join(" · ", parts),
                () => { if (open.Value) openActivity.Remove(key); else openActivity.Add(key); open.Value = !open.Value; },
                secondary: true).AlignSelf(Align.Start)),
            Show(() => open.Value, () => Column(items.Select(RenderConversationEntry).ToArray()).Gap(4).Padding(12, 0, 0, 0)))
            .AlignItems(Align.Stretch).Gap(4);
    }

    private sealed class WorkingIndicator(Workspace owner) : Component
    {
        private readonly Signal<long> now = new(DateTimeOffset.UtcNow.ToUnixTimeMilliseconds());

        protected override Node Build()
        {
            var timer = new PeriodicTimer(TimeSpan.FromMilliseconds(150));
            Unmounted.Register(timer.Dispose);
            _ = Tick();
            async Task Tick()
            {
                while (await timer.WaitForNextTickAsync().ConfigureAwait(false))
                    owner.window.Post(() => { if (!Unmounted.IsCancellationRequested) now.Value = DateTimeOffset.UtcNow.ToUnixTimeMilliseconds(); });
            }
            var dots = Column().Gap(1.5f);
            int[] offsets = [90, 180, 270, 0, 90, 180, 90, 180, 270];
            for (int y = 0; y < 3; ++y)
            {
                var row = Row().Gap(1.5f);
                for (int x = 0; x < 3; ++x)
                {
                    int delay = offsets[3 * y + x];
                    row.Add(Stack().Width(4).Height(4).CornerRadius(1).Background(Design.Ink).Opacity(() =>
                    {
                        float phase = ((now.Value + 650 - delay) % 650) / 650f;
                        float wave = 1 - Math.Abs(phase * 2 - 1);
                        return .15f + .85f * wave * wave * (3 - 2 * wave);
                    }));
                }
                dots.Add(row);
            }
            return Row(dots, Text(() => { _ = owner.ConversationControlsRevision;
                    return owner.L(Flag(owner.SessionStatus, "stopping") ? "background.stopping" : "chat.working"); }).FontSize(14),
                    Text(() => owner.SessionStatus?["running_turn"]?["started_at"] is JsonValue ts && ts.TryGetValue<long>(out long start)
                        ? owner.TurnDuration(Math.Max(0, now.Value - start)) : "").Font(CodeFont).FontSize(12))
                .Padding(0, 8, 0, 8).AlignItems(Align.Center).Gap(10).Foreground(Design.Muted);
        }
    }

    private string TurnDuration(long millis)
    {
        var span = TimeSpan.FromMilliseconds(millis);
        if (span.TotalSeconds < 60)
            return L("time.duration_seconds").Replace("%{seconds}", (millis / 1000) + "." + (millis / 100 % 10));
        string unit = span.Days > 0 ? "days" : span.Hours > 0 ? "hours" : "minutes";
        return L("time.duration_" + unit).Replace("%{days}", span.Days.ToString())
            .Replace("%{hours}", span.Hours.ToString(span.Days > 0 ? "00" : "0"))
            .Replace("%{minutes}", span.Minutes.ToString(unit == "minutes" ? "0" : "00"))
            .Replace("%{seconds}", span.Seconds.ToString("00"));
    }

    private Node TurnTime(ConversationEntry entry)
    {
        if (!long.TryParse(entry.Text, out long end) || end < 0 || end > 253402300799999L) return Stack();
        // StoredEvent.ts is milliseconds since Unix epoch; use the original local clock and turn duration.
        string text = DateTimeOffset.FromUnixTimeMilliseconds(end).ToLocalTime().ToString("h:mm tt", System.Globalization.CultureInfo.InvariantCulture);
        if (int.TryParse(entry.ItemId, out int index) && index >= 0 && index < Records.Count &&
            Records[index]["ts"] is JsonValue ts && ts.TryGetValue<long>(out long start) && end >= start)
            text += " · " + TurnDuration(end - start);
        var footer = Row().AlignItems(Align.Center);
        if (entry.FooterMessage is { } message)
        {
            var actions = MessageActions(message, AnswerActions(message, HostId, SessionId, LiveTurn(HostId, SessionId)?.ForkFor(message.Key, SessionStatus)), false);
            actions.Opacity(() => Design.Compact || hoveredEntry.Value == message.Key || focusedMessageAction.Value == message.Key || hoveredEntry.Value == entry.Key ? 1 : 0);
            footer.Add(actions);
        }
        footer.Add(Spacer().Grow());
        footer.Add(Text(text).Font(Design.Mono).FontSize(12).Color(Design.Muted));
        return footer.MinHeight(24);
    }
}
