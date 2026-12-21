using System.Text.Json.Nodes;
using Fuju;
using Fuju.Accessibility;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private Dictionary<string, string> visibleEntryKeys = [];
    private Dictionary<string, ConversationEntry> activityRows = [];
    private readonly Dictionary<(string Session, string Key), Signal<bool?>> expandedActivities = [];

    private Signal<bool?> Expansion(string key)
    {
        var address = (SessionId, key);
        if (!expandedActivities.TryGetValue(address, out var signal)) expandedActivities[address] = signal = new(null);
        return signal;
    }

    private IReadOnlyList<ConversationEntry> ConversationRows()
    {
        var source = Transcript();
        var rows = new List<ConversationEntry>(source.Count);
        var groups = new Dictionary<string, ConversationEntry>();
        void AddGroup(ConversationEntry first, string key, string kind, IReadOnlyList<ConversationEntry> entries)
        {
            if (!activityRows.TryGetValue(key, out var group) || group.Kind != kind ||
                !group.Activities!.SequenceEqual(entries))
                group = first with { Key = key, Kind = kind, Activities = entries };
            rows.Add(group);
            groups.Add(key, group);
        }
        var commands = new Dictionary<string, CommandState>();
        var existing = visibleEntryKeys;
        visibleEntryKeys = [];
        var unreadable = source.Where(entry => entry.Kind == "unreadable_record").ToArray();
        latestUserKey = source.LastOrDefault(e => e.Kind is "user_message" or "steer_accepted" or "steer_requested")?.Key;
        for (int i = 0; i < source.Count;)
        {
            var entry = source[i++];
            if (entry.Kind == "unreadable_record")
            {
                visibleEntryKeys[entry.Key] = unreadable[0].Key;
                if (entry.Key == unreadable[0].Key) AddGroup(entry, entry.Key, entry.Kind, unreadable);
                continue;
            }
            if (entry.Kind == "control_action")
            {
                var run = new List<ConversationEntry> { entry };
                while (i < source.Count && SameActor(entry, source[i]))
                {
                    visibleEntryKeys[source[i].Key] = entry.Key;
                    run.Add(source[i++]);
                }
                AddGroup(entry, entry.Key, entry.Kind, run);
                continue;
            }
            if (!IsActivity(entry))
            {
                // The file summary is turn chrome. A final assistant message still puts
                // its copy and fork actions next to the timestamp below that summary.
                int footer = i;
                if (footer < source.Count && source[footer].Kind == "turn_changes_updated") footer++;
                if (entry.Kind == "assistant_message" && footer < source.Count && source[footer].Kind == "turn_time")
                {
                    rows.Add(entry with { ActionsInFooter = true });
                    if (i < footer) rows.Add(source[i++]);
                    rows.Add(source[i++] with { FooterMessage = entry });
                }
                else rows.Add(entry);
                continue;
            }
            int start = i - 1;
            while (i < source.Count && source[i].Turn == entry.Turn && IsActivity(source[i])) i++;
            string key = "work/" + entry.Key;
            for (int at = start; at < i; at++)
                if (existing.TryGetValue(source[at].Key, out var previous) && !groups.ContainsKey(previous))
                {
                    key = previous;
                    break;
                }
            var activities = new List<ConversationEntry>(i - start);
            for (int at = start; at < i; at++)
            {
                activities.Add(PresentCommand(source[at], commands));
                visibleEntryKeys[source[at].Key] = key;
            }
            AddGroup(entry, key, "work_log", activities);
        }
        for (int index = 0; index + 1 < rows.Count; index++)
            if (rows[index].Kind == "turn_time")
                rows[index] = rows[index] with { HasFollowingTurn = true };
        activityRows = groups;
        commandCards = commands;
        commandSession = SessionId;
        return rows;
    }

    private static bool VisualPage(ConversationEntry entry) => entry.Kind == "tool_call" &&
        ToolName(entry.Data) == ("tcode_visualize", "visualize") && entry.Data["input"] is JsonObject &&
        Field(entry.Data, "status") is "completed" or "in_progress";

    private static bool IsActivity(ConversationEntry entry) => entry.Kind switch
    {
        "tool_call" => !VisualPage(entry),
        "command_execution" or "image_read" or "reasoning" or "web_search" or "other" or "file_change" => true,
        _ => false
    };

    private static string WorkLogFamily(ConversationEntry entry) => entry.Kind switch
    {
        "web_search" or "other" => "tool",
        "tool_call" => DescribeTool(entry).Family,
        _ => entry.Kind
    };

    internal static IEnumerable<(int Start, int End, bool Actions)> ActivityWindows(IReadOnlyList<ConversationEntry> items)
    {
        int start = 0;
        while (start < items.Count)
        {
            int end = start + 1;
            string family = WorkLogFamily(items[start]);
            bool actions = family is "computer" or "preview";
            if (actions)
            {
                for (int next = end; next < items.Count; ++next)
                    if (WorkLogFamily(items[next]) == family) end = next + 1;
                    else if (items[next].Kind != "reasoning") break;
            }
            yield return (start, end, actions);
            start = end;
        }
    }

    private Node WorkLogRows(IReadOnlyList<ConversationEntry> items)
    {
        var rows = Column().Gap(4).Padding(22, 0, 0, 0).AlignItems(Align.Stretch);
        foreach (var (start, end, actions) in ActivityWindows(items))
            rows.Add(actions ? ActionRun(items.Skip(start).Take(end - start).ToArray()) :
                RenderConversationEntry(items[start], null));
        return rows;
    }

    private Node ActionRun(ConversationEntry[] run)
    {
        var calls = run.Where(item => item.Kind == "tool_call").ToArray();
        var last = calls[^1];
        int failures = calls.Count(call => Field(call.Data, "status") == "failed");
        int declined = calls.Count(call => Field(call.Data, "status") == "declined");
        string form = calls.Any(call => Field(call.Data, "status") == "in_progress") ? "running" : ToolForm(last);
        string family = WorkLogFamily(last);
        string verb = L($"tools.verb.use_{family}.{form}");
        string count = L(calls.Length == 1 ? "tools.actions_one" : "tools.actions").Replace("%{count}", calls.Length.ToString());
        var detail = DescribeTool(last);
        string subject = L($"tools.verb.{detail.Verb}.{ToolForm(last)}") + " " + detail.Argument;
        string key = family + "/" + run[0].Key;
        var open = Expansion(key);
        var heading = Row(Design.Icon(family == "preview" ? "globe" : "monitor", 14), Text(verb).FontSize(14).FontWeight(500),
            Text(count).FontSize(12).Color(Design.Muted), Text(subject.Trim()).FontSize(12).Color(Design.Muted)
                .MaxLines(1).MinWidth(0).Grow()).AlignItems(Align.Center).Gap(6).Padding(4, 0);
        if (failures != 0)
            heading.Add(Text(L("tools.actions_failed").Replace("%{count}", failures.ToString())).Color(Design.Negative));
        if (declined != 0)
            heading.Add(Text(L("tools.actions_declined").Replace("%{count}", declined.ToString())).Color(Design.Warning));
        heading.Add(Dynamic(() => Design.Icon(open.Value == true ? "chevron-down" : "chevron-right", 12)));
        heading.MinHeight(Design.Compact ? 44 : 28).CornerRadius(6).Hover(style => style.Background(Design.Hover))
            .Focusable().Role(SemanticRole.Button).AccessibleName($"{verb} {count} {subject}").TestId("activity-" + key)
            .Clickable(() => open.Value = open.Value != true);
        var body = Column(heading, Show(() => open.Value == true, () =>
            Column(run.Select(item => RenderConversationEntry(item, null)).ToArray()).Gap(4).AlignItems(Align.Stretch)))
            .Gap(4).AlignItems(Align.Stretch);
        var shot = calls.LastOrDefault(call => call.Data["image_reads"] is JsonArray { Count: > 0 });
        if (shot?.Data["image_reads"] is JsonArray images)
        {
            var title = L($"tools.verb.{DescribeTool(shot).Verb}.{ToolForm(shot)}");
            body.Add(ImageTile(title, OriginalItem(SessionId, shot.ItemId, images.Count - 1),
                144, 96, Field(images[^1], "data_base64")).AlignSelf(Align.Start)
                .TestId(family + "-latest-" + shot.ItemId));
        }
        return body;
    }

    private static string ToolForm(ConversationEntry entry) => Field(entry.Data, "status") switch
    {
        "in_progress" => "running",
        "declined" => "asked",
        _ => "done"
    };

    private Node WorkLog(ConversationEntry group)
    {
        var items = group.Activities!;
        var parts = new List<string>();
        void Count(int count, string one, string many)
        {
            if (count != 0) parts.Add(L("chat.work_log_" + (count == 1 ? one : many)).Replace("%{count}", count.ToString()));
        }
        var families = items.ToLookup(WorkLogFamily);
        Count(families["tool"].Count(), "tool_one", "tools");
        Count(families["preview"].Count(), "preview_one", "preview");
        Count(families["computer"].Count(), "computer_one", "computer");
        Count(families["file_change"].Where(e => Field(e.Data, "status") is not ("failed" or "declined"))
            .SelectMany(e => Elements(e.Data["changes"]))
            .Select(e => Field(e, "path")).Distinct().Count(), "edit_one", "edits");
        Count(families["command_execution"].Count(), "command_one", "commands");
        Count(families["read"].Count() + families["image_read"].Count(), "read_one", "reads");
        Count(families["search"].Count(), "search_one", "searches");
        if (parts.Count == 0) Count(items.Count, "activity_one", "activities");
        var open = Expansion(group.Key);
        bool Expanded() => open.Value ?? items.Any(LiveCommand);
        string label = string.Join(" · ", parts);
        long? Started(ConversationEntry entry) =>
            entry.Position >= 0 && entry.Position < Records.Count ? (long?)Records[entry.Position]["ts"] : null;
        long? start = items.Min(Started), end = items.Max(entry => entry.FinishedAt ?? Started(entry));
        string? duration = start is long first && end is long last && last > first ? TurnDuration(last - first) : null;
        var header = Row(Dynamic(() => Design.Icon(Expanded() ? "chevron-down" : "chevron-right", 12)),
            Text(label).FontSize(14)).Padding(6, 0).Gap(6).AlignItems(Align.Center)
            .MinHeight(Design.Compact ? 44 : 28).CornerRadius(6).AlignSelf(Align.Start).Foreground(Design.Muted);
        if (duration != null) header.Add(Text(duration).Font(Design.Mono).FontSize(12));
        header.Hover(style => style.Background(Design.Hover)).Pressed(style => style.Background(Design.Active))
            .Role(SemanticRole.Button).AccessibleName(label).Focusable().TestId("activity-group-" + group.Key)
            .Clickable(() => open.Value = !Expanded());
        return Column(header,
            Show(Expanded, () => WorkLogRows(items)))
            .AlignItems(Align.Stretch).Gap(4);
    }

    private Node ToolDisclosure(ConversationEntry entry, Func<Node> details)
    {
        bool command = entry.Kind == "command_execution";
        var description = DescribeTool(entry);
        string form = ToolForm(entry);
        string verb = L($"tools.verb.{description.Verb}.{form}");
        string name = description.Name;
        string argument = description.Argument.Replace('\n', ' ').Replace('\r', ' ');
        if (description.Verb == "wait" && long.TryParse(argument, out long ms) && ms >= 0 && ms <= 253402300799999L)
            argument = TurnDuration(ms);
        var expanded = Expansion(entry.Key);
        bool Expanded() => expanded.Value ?? LiveCommand(entry);
        var heading = Row(Design.Icon(description.Icon, 14).Foreground(Design.Muted),
            Text(verb).FontSize(14).LineHeight(20).FontWeight(500).Color(Design.Ink));
        if (name.Length > 0)
            heading.Add(Text(name).FontSize(14).LineHeight(20).FontWeight(500).Color(Design.Ink).MaxLines(1));
        if (argument.Length > 0)
            heading.Add(Text(argument).Font(command || description.Family is "read" or "search" ? Design.Mono : Design.Sans).FontSize(12).LineHeight(16).Color(Design.Muted).MaxLines(1).MinWidth(0));
        if (command && Field(entry.Data, "exit_code") is not ("" or "0") and var code)
            heading.Add(Text(L("tools.exit_code").Replace("%{code}", code)).Font(CodeFont).Color(Design.Negative));
        else if (Field(entry.Data, "status") == "failed")
            heading.Add(Design.Icon("circle-x", 14).Foreground(Design.Negative).AccessibleName(L("tools.error")));
        heading.Add(Dynamic(() => Design.Icon(Expanded() ? "chevron-down" : "chevron-right", 12).Foreground(Design.Muted)));
        heading.Padding(4, 0).Gap(8).Height(Design.Compact ? 44 : 28).MinWidth(0)
            .AlignItems(Align.Center).CornerRadius(6).Hover(style => style.Background(Design.Hover))
            .Focusable().Role(SemanticRole.Button).AccessibleName(string.Join(" ", new[] { verb, name, argument }.Where(s => s.Length > 0)))
            .TestId("activity-toggle-" + entry.Key).Clickable(() => expanded.Value = !Expanded());
        var session = SessionId;
        Node header = command && form == "running"
            ? Row(heading.Grow(), Dynamic(() => MoveToBackground(session, entry.ItemId))).AlignItems(Align.Center).Gap(4)
            : heading;
        return Column(header, Show(Expanded, details)).Gap(4).AlignItems(Align.Stretch);
    }

    private static string ToolArgument(JsonNode? input)
    {
        if (input is JsonObject fields)
        {
            var values = fields.OrderBy(pair => pair.Key, StringComparer.Ordinal).Select(pair => pair.Value).OfType<JsonValue>();
            input = values.FirstOrDefault(value => value.TryGetValue<string>(out string? text) && !string.IsNullOrWhiteSpace(text))
                ?? values.FirstOrDefault(value => value.GetValueKind() == System.Text.Json.JsonValueKind.Number);
        }
        else if (input?.GetValueKind() != System.Text.Json.JsonValueKind.String) return "";
        return input is JsonValue value ? string.Join(" ", value.ToString().Split((char[]?)null,
            StringSplitOptions.RemoveEmptyEntries)) : "";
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
                    owner.window.Post(() =>
                    {
                        if (Unmounted.IsCancellationRequested) return;
                        timer.Period = TimeSpan.FromMilliseconds(WindowHost?.Clock.ReducesMotion == true ? 1000 : 150);
                        now.Value = DateTimeOffset.UtcNow.ToUnixTimeMilliseconds();
                    });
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
                        long time = now.Value;
                        if (WindowHost?.Clock.ReducesMotion == true) return .7f;
                        float phase = ((time + 650 - delay) % 650) / 650f;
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

    private Node TurnTime(ConversationEntry entry, ForkChoice? fork)
    {
        if (!long.TryParse(entry.Text, out long end) || end < 0 || end > 253402300799999L) return Stack();
        // StoredEvent.ts is milliseconds since Unix epoch; use the original local clock and turn duration.
        string text = DateTimeOffset.FromUnixTimeMilliseconds(end).ToLocalTime().ToString("h:mm tt", System.Globalization.CultureInfo.InvariantCulture);
        if (entry.StartedAt is { } start && end >= start)
            text += " · " + TurnDuration(end - start);
        var footer = Row().AlignItems(Align.Center);
        if (entry.FooterMessage is { } message)
        {
            var actions = MessageActions(message, AnswerActions(message, HostId, SessionId, fork), false);
            actions.Opacity(() => Design.Compact || hoveredEntry.Value == message.Key || focusedMessageAction.Value == message.Key || hoveredEntry.Value == entry.Key ? 1 : 0);
            footer.Add(actions);
        }
        footer.Add(Spacer().Grow());
        footer.Add(Text(text).Font(Design.Mono).FontSize(12).Color(Design.Muted));
        return footer.MinHeight(24);
    }
}
